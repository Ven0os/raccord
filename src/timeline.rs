#![allow(deprecated)]
//! Timeline: pure clip logic (unit tested) + egui widget.
use crate::model::{Clip, Media, MediaType, Project, TrackKind};
use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontId, Id, Painter, Pos2, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2, pos2, vec2,
};
use crate::ui_types::DragPayload;
use std::collections::HashMap;

pub const EPS: f64 = 1e-6;
pub const HEADER_W: f32 = 150.0;
const RULER_H: f32 = 28.0;
const SCROLLBAR_H: f32 = 10.0;
const HANDLE_W: f32 = 7.0;

/* ---------------- pure logic ---------------- */

/// What a clip carries, for compatibility checks.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ClipKind { Title, Shape, Media(MediaType, bool), Missing }

pub fn clip_kind(c: &Clip, project: &Project) -> ClipKind {
    if c.title.is_some() { return ClipKind::Title; }
    if c.shape.is_some() { return ClipKind::Shape; }
    match c.media_id.and_then(|id| project.media(id)) {
        Some(m) => ClipKind::Media(m.kind, m.has_audio),
        None => ClipKind::Missing,
    }
}

pub fn media_kind(m: &Media) -> ClipKind { ClipKind::Media(m.kind, m.has_audio) }

/// May a clip of this kind live on a track of this kind?
pub fn compatible(track: TrackKind, kind: ClipKind) -> bool {
    match (track, kind) {
        (TrackKind::Video, ClipKind::Title | ClipKind::Shape) => true,
        (TrackKind::Video, ClipKind::Media(k, _)) => k == MediaType::Video || k == MediaType::Image,
        (TrackKind::Audio, ClipKind::Media(MediaType::Audio, _)) => true,
        (TrackKind::Audio, ClipKind::Media(MediaType::Video, has_audio)) => has_audio,
        (_, ClipKind::Missing) => true,
        _ => false,
    }
}

/// Nearest snap point within `threshold`, else `t`.
pub fn snap(t: f64, points: &[f64], threshold: f64) -> f64 {
    let mut best = t;
    let mut bd = threshold;
    for &p in points {
        let d = (p - t).abs();
        if d < bd { bd = d; best = p; }
    }
    best
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span { pub start: f64, pub input: f64, pub out: f64 }

/// Left trim. `still` = image/title (no source bound). `prev_end` = end of previous clip on the track.
pub fn trim_left(orig: Span, speed: f64, still: bool, prev_end: f64, want: f64, min_dur: f64) -> Span {
    let min_start = if still { prev_end } else { prev_end.max(orig.start - orig.input / speed) };
    let max_start = orig.start + (orig.out - orig.input) / speed - min_dur;
    let s = want.max(min_start).min(max_start).max(0.0);
    if still {
        Span { start: s, input: 0.0, out: orig.out - (s - orig.start) * speed }
    } else {
        Span { start: s, input: orig.input + (s - orig.start) * speed, out: orig.out }
    }
}

/// Right trim. `source_dur` = None for stills. `next_start` = start of next clip on the track.
pub fn trim_right(orig: Span, speed: f64, source_dur: Option<f64>, next_start: f64, want_end: f64, min_dur: f64) -> f64 {
    let mut max_end = next_start;
    if let Some(d) = source_dur { max_end = max_end.min(orig.start + (d - orig.input) / speed); }
    let end = want_end.min(max_end).max(orig.start + min_dur);
    orig.input + (end - orig.start) * speed
}

/// Major ruler step (seconds) for a zoom of `pps` pixels per second.
pub fn ruler_step(pps: f32) -> f64 {
    [0.1, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0]
        .into_iter().find(|s| s * pps as f64 >= 70.0).unwrap_or(600.0)
}

pub fn format_ruler(t: f64) -> String {
    let m = (t / 60.0).floor();
    let s = t - m * 60.0;
    if ((s * 10.0).round() / 10.0).fract().abs() < 1e-9 { format!("{}:{:02}", m as i64, s.round() as i64) } else { format!("{}:{:04.1}", m as i64, s) }
}

/// HH:MM:SS:FF
pub fn format_timecode(t: f64, fps: u32) -> String {
    let fps = fps.max(1) as i64;
    let frames = (t.max(0.0) * fps as f64 + 1e-6).floor() as i64;
    let (f, s) = (frames % fps, frames / fps);
    format!("{:02}:{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60, f)
}

pub fn find_clip(p: &Project, id: u64) -> Option<(usize, usize)> {
    p.tracks.iter().enumerate().find_map(|(ti, t)| t.clips.iter().position(|c| c.id == id).map(|ci| (ti, ci)))
}

pub fn sort_track(p: &mut Project, ti: usize) { p.tracks[ti].clips.sort_by(|a, b| a.start.total_cmp(&b.start)); }


/// A cut between two adjacent clips of a video track (where a transition can go).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cut { pub track: usize, pub left: u64, pub right: u64, pub time: f64 }

/// Every cut of every video track: the next clip starts at this clip's end (same rule as `Project::transitions`).
pub fn find_cuts(p: &Project) -> Vec<Cut> {
    let mut v = vec![];
    for (ti, tr) in p.tracks.iter().enumerate() {
        if tr.kind != TrackKind::Video { continue; }
        for a in &tr.clips {
            if let Some(b) = tr.clips.iter().find(|b| b.id != a.id && (b.start - a.end()).abs() < 1e-3) {
                v.push(Cut { track: ti, left: a.id, right: b.id, time: a.end() });
            }
        }
    }
    v
}

/// Cut of `track` nearest to `t`, within `tol` seconds.
pub fn nearest_cut(cuts: &[Cut], track: usize, t: f64, tol: f64) -> Option<Cut> {
    cuts.iter().filter(|c| c.track == track && (c.time - t).abs() <= tol)
        .min_by(|a, b| (a.time - t).abs().total_cmp(&(b.time - t).abs())).copied()
}

/// Index of the marker nearest to `t` within `tol` seconds.
pub fn marker_hit(markers: &[f64], t: f64, tol: f64) -> Option<usize> {
    markers.iter().enumerate().filter(|(_, m)| (*m - t).abs() <= tol)
        .min_by(|a, b| (a.1 - t).abs().total_cmp(&(b.1 - t).abs())).map(|(i, _)| i)
}

/// Zoom (pixels per second) that shows `dur` seconds in `lane_w` pixels with a small margin.
pub fn fit_pps(dur: f64, lane_w: f32) -> f32 {
    if dur <= 0.0 { return 60.0; }
    (lane_w * 0.95 / dur as f32).clamp(MIN_PPS, MAX_PPS)
}

/// Clip color by kind, tuned for the blue theme: video steel blue, image teal, audio sea green,
/// title indigo, annotation amber (the only warm one, it marks overlays).
pub fn kind_color(k: ClipKind) -> Color32 {
    match k {
        ClipKind::Title => Color32::from_rgb(112, 104, 226),
        ClipKind::Shape => Color32::from_rgb(222, 146, 64),
        ClipKind::Media(MediaType::Video, _) => Color32::from_rgb(52, 124, 214),
        ClipKind::Media(MediaType::Image, _) => Color32::from_rgb(34, 162, 172),
        ClipKind::Media(MediaType::Audio, _) => Color32::from_rgb(40, 168, 128),
        ClipKind::Missing => Color32::from_rgb(190, 70, 86),
    }
}

/* ---------------- widget ---------------- */

pub fn track_height(k: TrackKind) -> f32 { match k { TrackKind::Video => 58.0, TrackKind::Audio => 46.0 } }

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode { Move, Left, Right, FadeIn, FadeOut }

/// `fade0`: the fade length when a fade knob was grabbed.
struct Drag { clip: u64, mode: Mode, x0: f32, orig: Span, grab: f64, moved: bool, fade0: f64, /** Other selected clips moved along: (id, start at the press). */ group: Vec<(u64, f64)> }

/// Fade length after dragging a fade knob by `dx` seconds (to the right is positive): from `fade0`,
/// rounded to whole frames, at most what the other fade leaves of the clip.
pub fn fade_drag(fade0: f64, dx: f64, fade_in: bool, dur: f64, other: f64, fps: u32) -> f64 {
    let frame = 1.0 / fps.max(1) as f64;
    let v = if fade_in { fade0 + dx } else { fade0 - dx };
    ((v / frame).round() * frame).clamp(0.0, (dur - other).max(0.0))
}

/// Seconds as shown next to the pointer: "0,50 s".
fn secs_fr(v: f64) -> String { format!("{v:.2} s").replace('.', ",") }

/// Commands of a clip's right-click menu (the app runs them on that clip, selected first).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ClipCmd { Split, Duplicate, Copy, Reverse, Freeze, DetachAudio, RemoveTransition, Delete, RippleDelete }

/// One line of the clip menu: label on the left, shortcut on the right (dimmed).
fn menu_item(ui: &mut Ui, label: &str, keys: &str, enabled: bool) -> bool {
    let r = ui.add_enabled(enabled, egui::Button::new(label).shortcut_text(keys).min_size(vec2(230.0, 0.0)));
    r.clicked()
}

/// Right-click menu of clip `c` (`m`: its media). Commands go to the app as `Event::ClipCmd`.
fn clip_menu(ui: &mut Ui, c: &Clip, m: Option<&Media>, playhead: f64, locked: bool, ev: &mut Vec<Event>) {
    let mut cmd = None;
    let edit = !locked;
    let moving = m.is_some_and(|m| m.kind != MediaType::Image);
    let video = m.is_some_and(|m| m.kind == MediaType::Video);
    if locked { ui.label(egui::RichText::new(crate::i18n::t("Piste verrouillée", "Locked track")).small().color(TEXT_DIM)); }
    if menu_item(ui, crate::i18n::t("Scinder à la tête de lecture", "Split at the playhead"), "S", edit && c.contains(playhead)) { cmd = Some(ClipCmd::Split); }
    if menu_item(ui, crate::i18n::t("Dupliquer", "Duplicate"), "Ctrl+D", edit) { cmd = Some(ClipCmd::Duplicate); }
    if menu_item(ui, crate::i18n::t("Copier", "Copy"), "Ctrl+C", true) { cmd = Some(ClipCmd::Copy); }
    ui.separator();
    if moving && menu_item(ui, if c.reverse { crate::i18n::t("Lecture normale", "Normal playback") } else { crate::i18n::t("Lecture à l’envers", "Play backwards") }, "Ctrl+R", edit) { cmd = Some(ClipCmd::Reverse); }
    if video && menu_item(ui, crate::i18n::t("Figer l’image à la tête de lecture", "Freeze the picture at the playhead"), "F", edit && c.contains(playhead)) { cmd = Some(ClipCmd::Freeze); }
    if video && m.is_some_and(|m| m.has_audio) && menu_item(ui, crate::i18n::t("Détacher l’audio", "Detach the audio"), "Ctrl+L", edit && c.volume > 0.0) { cmd = Some(ClipCmd::DetachAudio); }
    if c.transition.is_some() && menu_item(ui, crate::i18n::t("Retirer la transition", "Remove the transition"), "", edit) { cmd = Some(ClipCmd::RemoveTransition); }
    ui.separator();
    if menu_item(ui, crate::i18n::t("Supprimer", "Delete"), crate::i18n::t("Suppr", "Del"), edit) { cmd = Some(ClipCmd::Delete); }
    if menu_item(ui, crate::i18n::t("Supprimer et resserrer", "Delete and close the gap"), crate::i18n::t("Maj+Suppr", "Shift+Del"), edit) { cmd = Some(ClipCmd::RippleDelete); }
    if let Some(cmd) = cmd {
        ev.push(Event::ClipCmd(c.id, cmd));
        ui.close();
    }
}

pub enum Event {
    Seek(f64), Select(Option<u64>), DropMedia { media: u64, track: usize, time: f64 }, ToggleMute(usize), Edited,
    /// Command from a clip's right-click menu.
    ClipCmd(u64, ClipCmd),
    /// Transition dropped near the cut after clip `clip` (the LEFT clip of the cut).
    DropTransition { clip: u64, kind: crate::model::TransitionKind },
    /// Effect preset dropped on a clip.
    DropPreset { clip: u64, preset: crate::model::EffectPreset },
    DropShape { kind: crate::model::ShapeKind, track: usize, time: f64 },
    DropTitle { track: usize, time: f64 },
    ToggleHidden(usize), ToggleLocked(usize),
    AddTrack(crate::model::TrackKind), RemoveTrack(usize),
    AddMarker(f64), RemoveMarker(usize),
    /// Sets the in point (false) or the out point (true) of the export at a time.
    SetInOut(bool, f64),
    ClearInOut,
    /// Ctrl+click: adds the clip to the selection, or takes it out.
    ToggleSelect(u64),
    /// Clips inside the selection rectangle.
    SelectMany(Vec<u64>),
    /// A dropped clip overlapped another one and was moved to the nearest free spot.
    Overlap,
}

pub struct Input<'a> {
    pub thumbs: &'a HashMap<u64, TextureHandle>,
    pub waves: &'a HashMap<u64, TextureHandle>,
    pub playhead: f64,
    pub selected: Option<u64>,
    /// Every selected clip when several are (empty otherwise).
    pub multi: &'a [u64],
    pub fps: u32,
    /// Library drag in progress (None = nothing). Media drags keep working as before.
    pub drag: Option<DragPayload>,
    pub follow: bool,
}

pub struct Timeline {
    pub pps: f32, pub snap: bool, pub scroll: f32,
    /// Vertical scroll of the track rows (pixels).
    pub vscroll: f32,
    drag: Option<Drag>,
    /// Time where the ruler context menu was opened.
    menu_t: Option<f64>,
    /// First time each transition badge was seen (drop-in animation).
    born: HashMap<(u64, u64), f64>,
    born_init: bool,
    /// Lane width of the last frame (keyboard zoom and "fit" from the app).
    last_lane_w: f32,
    /// Time the dragged clip snapped to on this frame (drawn as a guide).
    snap_hint: Option<f64>,
    /// Selection rectangle: where the drag started on an empty lane.
    marquee: Option<Pos2>,
}

impl Default for Timeline {
    fn default() -> Self { Self { pps: 60.0, snap: true, scroll: 0.0, vscroll: 0.0, drag: None, menu_t: None, born: HashMap::new(), born_init: false, last_lane_w: 800.0, snap_hint: None, marquee: None } }
}

/// Zoom limits (pixels per second).
pub const MIN_PPS: f32 = 2.0;
pub const MAX_PPS: f32 = 800.0;

/* palette */
const BG: Color32 = Color32::from_rgb(11, 16, 26);
const RULER_BG: Color32 = Color32::from_rgb(17, 24, 38);
const HEAD_BG: Color32 = Color32::from_rgb(19, 27, 42);
const LANE_V: Color32 = Color32::from_rgb(15, 22, 35);
const LANE_A: Color32 = Color32::from_rgb(13, 23, 32);
const GRID: Color32 = Color32::from_rgb(31, 43, 63);
const TEXT: Color32 = crate::theme::TEXT;
const TEXT_DIM: Color32 = crate::theme::TEXT_DIM;
const ACCENT: Color32 = crate::theme::ACCENT;
const PLAYHEAD: Color32 = Color32::from_rgb(128, 230, 255);
const MARKER: Color32 = Color32::from_rgb(80, 220, 170);
const SELECT: Color32 = Color32::from_rgb(226, 244, 255);
const DANGER: Color32 = Color32::from_rgb(228, 84, 106);
const SNAP: Color32 = Color32::from_rgb(255, 214, 110);
const BTN: Color32 = Color32::from_rgb(28, 38, 56);
const BTN_HOVER: Color32 = Color32::from_rgb(42, 58, 86);

fn mix(a: Color32, b: Color32, t: f32) -> Color32 { a.lerp_to_gamma(b, t.clamp(0.0, 1.0)) }

/* ---- painted icons (no font dependency) ---- */

fn icon_speaker(p: &Painter, c: Pos2, col: Color32, muted: bool) {
    let s = Stroke::new(1.5, col);
    p.add(egui::Shape::convex_polygon(vec![c + vec2(-6.0, -2.5), c + vec2(-3.0, -2.5), c + vec2(1.0, -6.0), c + vec2(1.0, 6.0), c + vec2(-3.0, 2.5), c + vec2(-6.0, 2.5)], col, Stroke::NONE));
    if muted {
        p.line_segment([c + vec2(3.5, -3.0), c + vec2(8.5, 3.0)], s);
        p.line_segment([c + vec2(3.5, 3.0), c + vec2(8.5, -3.0)], s);
    } else {
        for r in [4.5f32, 8.0] {
            let pts: Vec<Pos2> = (0..=8).map(|i| { let a = (-45.0 + i as f32 * 11.25f32).to_radians(); c + vec2(1.0 + r * a.cos(), r * a.sin()) }).collect();
            p.add(egui::Shape::line(pts, s));
        }
    }
}

fn icon_eye(p: &Painter, c: Pos2, col: Color32, open: bool) {
    let s = Stroke::new(1.5, col);
    let lid = |sign: f32| -> Vec<Pos2> { (0..=12).map(|i| { let u = i as f32 / 12.0 * 2.0 - 1.0; c + vec2(u * 8.0, sign * 4.5 * (1.0 - u * u)) }).collect() };
    p.add(egui::Shape::line(lid(-1.0), s));
    p.add(egui::Shape::line(lid(1.0), s));
    if open { p.circle_filled(c, 2.4, col); } else { p.line_segment([c + vec2(-7.0, 6.0), c + vec2(7.0, -6.0)], Stroke::new(1.8, col)); }
}

fn icon_lock(p: &Painter, c: Pos2, col: Color32, locked: bool) {
    let body = Rect::from_center_size(c + vec2(0.0, 2.5), vec2(11.0, 8.0));
    p.rect_filled(body, 2.0, col);
    let dx = if locked { 0.0 } else { 3.5 };
    let pts: Vec<Pos2> = (0..=10).map(|i| { let a = std::f32::consts::PI * (1.0 + i as f32 / 10.0); c + vec2(dx + 3.6 * a.cos(), -1.5 + 4.2 * a.sin()) }).collect();
    let mut pts = pts;
    pts.insert(0, c + vec2(dx - 3.6, body.top() - c.y));
    if locked { pts.push(c + vec2(3.6, body.top() - c.y)); }
    p.add(egui::Shape::line(pts, Stroke::new(1.6, col)));
}

fn icon_plus(p: &Painter, c: Pos2, col: Color32) {
    p.line_segment([c + vec2(-4.0, 0.0), c + vec2(4.0, 0.0)], Stroke::new(1.6, col));
    p.line_segment([c + vec2(0.0, -4.0), c + vec2(0.0, 4.0)], Stroke::new(1.6, col));
}

/// Bowtie (two triangles meeting at the center) used for transitions.
fn bowtie(p: &Painter, c: Pos2, half: Vec2, fill: Color32, stroke: Stroke) {
    p.add(egui::Shape::convex_polygon(vec![c, c + vec2(-half.x, -half.y), c + vec2(-half.x, half.y)], fill, stroke));
    p.add(egui::Shape::convex_polygon(vec![c, c + vec2(half.x, half.y), c + vec2(half.x, -half.y)], fill, stroke));
}

fn hatch(p: &Painter, r: Rect, col: Color32) {
    let hp = p.with_clip_rect(r.intersect(p.clip_rect()));
    let mut x = r.left() - r.height();
    while x < r.right() {
        hp.line_segment([pos2(x, r.bottom()), pos2(x + r.height(), r.top())], Stroke::new(1.0, col));
        x += 7.0;
    }
}

/// Small rounded icon button. Returns the response.
fn icon_button(ui: &Ui, p: &Painter, r: Rect, id: Id, on: bool, on_col: Color32, tip: &str, draw: impl FnOnce(&Painter, Pos2, Color32)) -> egui::Response {
    let resp = ui.interact(r, id, Sense::click()).on_hover_text(tip);
    let hov = ui.ctx().animate_bool_with_time(id.with("h"), resp.hovered(), 0.12);
    let bg = if on { on_col } else { mix(BTN, BTN_HOVER, hov) };
    p.rect_filled(r, 5.0, bg);
    let fg = if on { Color32::WHITE } else { mix(TEXT_DIM, TEXT, hov) };
    draw(p, r.center(), fg);
    resp
}

impl Timeline {
    pub fn is_dragging(&self) -> bool { self.drag.is_some() }

    fn set_zoom(&mut self, pps: f32, anchor_t: f64, anchor_x: f32) {
        self.pps = pps.clamp(MIN_PPS, MAX_PPS);
        self.scroll = (anchor_t as f32 * self.pps - anchor_x).max(0.0);
    }

    /// Zoom by `factor`, keeping time `t` (the playhead) where it is on screen, or centered if off screen.
    pub fn zoom_by(&mut self, factor: f32, t: f64) {
        let x = t as f32 * self.pps - self.scroll;
        let ax = if (0.0..=self.last_lane_w).contains(&x) { x } else { self.last_lane_w / 2.0 };
        self.set_zoom(self.pps * factor, t, ax);
    }

    /// Zoom so the whole project fits in a lane of `lane_w` pixels.
    pub fn zoom_to_fit(&mut self, project: &Project, lane_w: f32) {
        self.pps = fit_pps(project.duration(), lane_w);
        self.scroll = 0.0;
    }
    /// Same, with the lane width of the last frame.
    pub fn fit(&mut self, project: &Project) { let w = self.last_lane_w; self.zoom_to_fit(project, w); }

    pub fn show(&mut self, ui: &mut Ui, project: &mut Project, inp: Input) -> Vec<Event> {
        let mut ev = vec![];
        let lane_w_guess = (ui.available_width() - HEADER_W).max(50.0);
        self.last_lane_w = lane_w_guess;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            use crate::theme::{self, icon};
            if theme::icon_button_ex(ui, icon::ZOOM_OUT, crate::i18n::t("Dézoomer ( - )", "Zoom out ( - )"), 26.0, false, true).clicked() { self.zoom_by(1.0 / 1.5, inp.playhead); }
            let mut z = self.pps;
            let sl = ui.add(egui::Slider::new(&mut z, MIN_PPS..=MAX_PPS).logarithmic(true).show_value(false)).on_hover_text(crate::i18n::t("Zoom de la timeline", "Timeline zoom"));
            if sl.changed() { self.zoom_by(z / self.pps, inp.playhead); }
            if theme::icon_button_ex(ui, icon::ZOOM_IN, crate::i18n::t("Zoomer ( + )", "Zoom in ( + )"), 26.0, false, true).clicked() { self.zoom_by(1.5, inp.playhead); }
            if theme::icon_button_ex(ui, icon::FIT, crate::i18n::t("Afficher tout le montage (Maj+Z)", "Show the whole edit (Shift+Z)"), 26.0, false, true).clicked() { self.zoom_to_fit(project, lane_w_guess); }
            ui.add_space(10.0);
            theme::pill_toggle(ui, &mut self.snap, crate::i18n::t("Magnétisme", "Snapping")).on_hover_text(crate::i18n::t("Aimante les clips aux bords, à la tête de lecture et aux repères (N)", "Snaps clips to edges, the playhead and markers (N)"));
            ui.add_space(10.0);
            ui.label(egui::RichText::new(crate::i18n::t("Ctrl + molette : zoom · molette : défilement · clic droit : menu du clip, ou de la règle (repères, partie à exporter)", "Ctrl + wheel: zoom · wheel: scroll · right click: clip menu, or ruler menu (markers, part to export)")).small().color(TEXT_DIM));
        });
        ui.add_space(2.0);
        let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, BG);
        let lane_left = rect.left() + HEADER_W;
        let lane_w = (rect.right() - lane_left).max(10.0);
        let dur = project.duration();
        let content_w = lane_w.max(((dur + 30.0) as f32) * self.pps);
        let now = ui.input(|i| i.time);

        // Rows geometry (vertical scroll applies to rows only).
        let rows_top = rect.top() + RULER_H;
        let rows_bottom = rect.bottom() - SCROLLBAR_H;
        let total_h: f32 = project.tracks.iter().map(|t| track_height(t.kind)).sum();
        let max_v = (total_h - (rows_bottom - rows_top)).max(0.0);

        // Wheel: zoom (Ctrl), vertical scroll over headers, else horizontal scroll.
        if ui.rect_contains_pointer(rect) {
            let (zoom, delta, ptr) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta, i.pointer.hover_pos()));
            if zoom != 1.0 {
                let ax = ptr.map_or(lane_w / 2.0, |p| (p.x - lane_left).max(0.0));
                let at = ((ax + self.scroll) / self.pps) as f64;
                self.set_zoom(self.pps * zoom, at, ax);
            } else if ptr.is_some_and(|p| p.x < lane_left) && max_v > 0.0 {
                self.vscroll -= delta.y;
            } else if delta.x != 0.0 || delta.y != 0.0 {
                self.scroll -= delta.x + delta.y;
            }
        }
        self.vscroll = self.vscroll.clamp(0.0, max_v);
        if inp.follow {
            let x = inp.playhead as f32 * self.pps - self.scroll;
            if x > lane_w - 40.0 || x < 0.0 { self.scroll = inp.playhead as f32 * self.pps - 40.0; }
        }
        let content_w = content_w.max(lane_w);
        self.scroll = self.scroll.clamp(0.0, (content_w - lane_w).max(0.0));
        let pps = self.pps;
        let scroll = self.scroll;
        let t2x = move |t: f64| lane_left + t as f32 * pps - scroll;
        let x2t = move |x: f32| (((x - lane_left + scroll) / pps) as f64).max(0.0);

        let mut rows: Vec<Rect> = vec![];
        let mut y = rows_top - self.vscroll;
        for t in &project.tracks {
            let h = track_height(t.kind);
            rows.push(Rect::from_min_max(pos2(rect.left(), y), pos2(rect.right(), y + h)));
            y += h;
        }
        let rows_clip = Rect::from_min_max(pos2(rect.left(), rows_top), pos2(rect.right(), rows_bottom));
        let lanes_clip = Rect::from_min_max(pos2(lane_left, rows_top), pos2(rect.right(), rows_bottom));
        let heads_clip = Rect::from_min_max(pos2(rect.left(), rows_top), pos2(lane_left, rows_bottom));
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let hover = ui.input(|i| i.pointer.hover_pos());
        let released = ui.input(|i| i.pointer.any_released());
        let rp_ = painter.with_clip_rect(rows_clip);

        // Lanes background, alternating grid.
        let major = ruler_step(pps);
        for (ti, row) in rows.iter().enumerate() {
            let track = &project.tracks[ti];
            let lane = Rect::from_min_max(pos2(lane_left, row.top()), row.max);
            let mut bg = if track.kind == TrackKind::Video { LANE_V } else { LANE_A };
            if track.hidden || (track.muted && track.kind == TrackKind::Audio) { bg = mix(bg, BG, 0.6); }
            rp_.rect_filled(lane, 0.0, bg);
            if track.locked { hatch(&rp_.with_clip_rect(lane.intersect(lanes_clip)), lane, Color32::from_white_alpha(6)); }
            rp_.line_segment([pos2(rect.left(), row.bottom() - 0.5), pos2(rect.right(), row.bottom() - 0.5)], Stroke::new(1.0, GRID));
        }
        {
            let gp = painter.with_clip_rect(lanes_clip);
            let t0 = (x2t(lane_left) / major).floor() * major;
            let mut t = t0;
            while t2x(t) < rect.right() {
                let x = t2x(t).round() + 0.5;
                gp.line_segment([pos2(x, rows_top), pos2(x, rows_bottom)], Stroke::new(1.0, Color32::from_white_alpha(5)));
                t += major;
            }
        }

        // Ruler.
        let ruler = Rect::from_min_max(pos2(lane_left, rect.top()), pos2(rect.right(), rect.top() + RULER_H));
        painter.rect_filled(Rect::from_min_max(rect.min, pos2(rect.right(), ruler.bottom())), 0.0, RULER_BG);
        painter.line_segment([pos2(rect.left(), ruler.bottom() - 0.5), pos2(rect.right(), ruler.bottom() - 0.5)], Stroke::new(1.0, GRID));
        {
            let rp = painter.with_clip_rect(ruler);
            let minor = major / 5.0;
            let t0 = (x2t(lane_left) - major).max(0.0);
            let t1 = x2t(rect.right()) + major;
            let mut k = (t0 / minor).floor() as i64;
            loop {
                let t = k as f64 * minor;
                if t > t1 { break; }
                let x = t2x(t).round() + 0.5;
                let is_major = ((t / major) - (t / major).round()).abs() < 1e-6;
                rp.line_segment([pos2(x, ruler.bottom()), pos2(x, ruler.bottom() - if is_major { 12.0 } else { 5.0 })], Stroke::new(1.0, Color32::from_rgb(64, 84, 116)));
                if is_major {
                    rp.text(pos2(x + 4.0, ruler.top() + 3.0), Align2::LEFT_TOP, format_ruler(t), FontId::proportional(10.5), TEXT_DIM);
                }
                k += 1;
            }
            // Markers: flags.
            for &m in &project.markers {
                let x = t2x(m);
                if x < lane_left - 10.0 || x > rect.right() + 10.0 { continue; }
                let hov = hover.is_some_and(|h| ruler.contains(h) && (h.x - x).abs() < 6.0);
                let col = if hov { mix(MARKER, Color32::WHITE, 0.35) } else { MARKER };
                rp.line_segment([pos2(x, ruler.top() + 3.0), pos2(x, ruler.bottom())], Stroke::new(1.5, col));
                rp.add(egui::Shape::convex_polygon(vec![pos2(x, ruler.top() + 3.0), pos2(x + 9.0, ruler.top() + 6.5), pos2(x, ruler.top() + 10.0)], col, Stroke::NONE));
            }
        }
        // Marker lines through lanes.
        for &m in &project.markers {
            let x = t2x(m);
            if x >= lane_left && x <= rect.right() {
                painter.with_clip_rect(lanes_clip).line_segment([pos2(x, rows_top), pos2(x, rows_bottom)], Stroke::new(1.0, MARKER.gamma_multiply(0.35)));
            }
        }
        let rr = ui.interact(ruler, Id::new("tl_ruler"), Sense::click_and_drag());
        let tol = 6.0 / pps as f64;
        if rr.clicked() {
            if let Some(p) = rr.interact_pointer_pos() {
                let t = x2t(p.x);
                ev.push(Event::Seek(marker_hit(&project.markers, t, tol).map_or(t, |i| project.markers[i])));
            }
        } else if rr.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down()) {
            // Scrub on press, no drag threshold.
            if let Some(p) = rr.interact_pointer_pos() { ev.push(Event::Seek(x2t(p.x))); }
        }
        if rr.secondary_clicked() {
            self.menu_t = None;
            if let Some(p) = rr.interact_pointer_pos() {
                let t = x2t(p.x);
                match marker_hit(&project.markers, t, tol) {
                    Some(i) => ev.push(Event::RemoveMarker(i)),
                    None => self.menu_t = Some(t),
                }
            }
        }
        let menu_t = self.menu_t;
        let playhead = inp.playhead;
        let has_range = project.mark_in.is_some() || project.mark_out.is_some();
        rr.context_menu(|ui| match menu_t {
            Some(t) => {
                if menu_item(ui, crate::i18n::t("Ajouter un repère ici", "Add a marker here"), "", true) { ev.push(Event::AddMarker(t)); ui.close(); }
                if menu_item(ui, crate::i18n::t("Ajouter un repère à la tête de lecture", "Add a marker at the playhead"), "M", true) { ev.push(Event::AddMarker(playhead)); ui.close(); }
                ui.separator();
                if menu_item(ui, crate::i18n::t("Début de l’export ici", "Export starts here"), "I", true) { ev.push(Event::SetInOut(false, t)); ui.close(); }
                if menu_item(ui, crate::i18n::t("Fin de l’export ici", "Export ends here"), "O", true) { ev.push(Event::SetInOut(true, t)); ui.close(); }
                if menu_item(ui, crate::i18n::t("Exporter tout le montage", "Export the whole edit"), crate::i18n::t("Maj+X", "Shift+X"), has_range) { ev.push(Event::ClearInOut); ui.close(); }
            }
            None => ui.close(),
        });
        rr.on_hover_text(crate::i18n::t("Clic : aller à · clic droit : repères et plage d’export (ou supprimer le repère visé)", "Click: go to · right click: markers and export range (or delete the marker under the pointer)"));

        // Corner: add-track buttons.
        {
            let corner = Rect::from_min_max(rect.min, pos2(lane_left, ruler.bottom()));
            painter.rect_filled(corner, 0.0, HEAD_BG);
            for (i, (kind, label, tip)) in [(TrackKind::Video, "V", crate::i18n::t("Ajouter une piste vidéo", "Add a video track")), (TrackKind::Audio, "A", crate::i18n::t("Ajouter une piste audio", "Add an audio track"))].into_iter().enumerate() {
                let r = Rect::from_min_size(pos2(corner.left() + 8.0 + i as f32 * 44.0, corner.top() + 4.0), vec2(38.0, RULER_H - 8.0));
                let resp = icon_button(ui, &painter, r, Id::new(("add_track", i)), false, ACCENT, tip, |p, c, col| {
                    icon_plus(p, c - vec2(7.0, 0.0), col);
                    p.text(c + vec2(6.0, 0.0), Align2::CENTER_CENTER, label, FontId::proportional(11.0), col);
                });
                if resp.clicked() { ev.push(Event::AddTrack(kind)); }
            }
        }

        // Track headers.
        let hp = painter.with_clip_rect(heads_clip);
        let n_tracks = project.tracks.len();
        for (ti, row) in rows.iter().enumerate() {
            if row.bottom() < rows_top || row.top() > rows_bottom { continue; }
            let track = &project.tracks[ti];
            let head = Rect::from_min_max(row.min, pos2(lane_left, row.bottom()));
            let hresp = ui.interact(head.intersect(heads_clip), Id::new(("head", ti)), Sense::click()).on_hover_text(crate::i18n::t("Clic droit : volume de la piste, baisse automatique", "Right click: track volume, auto ducking"));
            hp.rect_filled(head, 0.0, HEAD_BG);
            let stripe = if track.kind == TrackKind::Video { kind_color(ClipKind::Media(MediaType::Video, false)) } else { kind_color(ClipKind::Media(MediaType::Audio, true)) };
            hp.rect_filled(Rect::from_min_size(head.min + vec2(0.0, 1.0), vec2(3.0, head.height() - 2.0)), 0.0, stripe);
            hp.line_segment([pos2(lane_left - 0.5, head.top()), pos2(lane_left - 0.5, head.bottom())], Stroke::new(1.0, GRID));
            hp.line_segment([pos2(rect.left(), row.bottom() - 0.5), pos2(lane_left, row.bottom() - 0.5)], Stroke::new(1.0, GRID));
            hp.text(head.left_top() + vec2(12.0, 7.0), Align2::LEFT_TOP, &track.name, FontId::proportional(13.5), if track.hidden { TEXT_DIM } else { TEXT });
            let mut info = vec![];
            if (track.volume - 1.0).abs() > 1e-3 { info.push(format!("{:.0} %", track.volume * 100.0)); }
            if track.duck { info.push(crate::i18n::t("baisse auto", "auto ducking").to_string()); }
            if !info.is_empty() && head.height() > 40.0 {
                hp.text(head.left_top() + vec2(12.0, 25.0), Align2::LEFT_TOP, info.join(" · "), FontId::proportional(10.5), ACCENT);
            }
            let (mut vol, mut duck, kind) = (track.volume, track.duck, track.kind);
            // Buttons row (bottom right): [hide] [lock] [mute].
            let by = head.bottom() - 15.0;
            let mut x = lane_left - 16.0;
            let mut next = || { let r = Rect::from_center_size(pos2(x, by), vec2(24.0, 20.0)); x -= 28.0; r.intersect(heads_clip) };
            let r = next();
            let tip = if track.muted { crate::i18n::t("Réactiver le son de la piste", "Unmute the track") } else { crate::i18n::t("Couper le son de la piste", "Mute the track") };
            if icon_button(ui, &hp, r, Id::new(("mute", ti)), track.muted, DANGER.gamma_multiply(0.8), tip, |p, c, col| icon_speaker(p, c, col, track.muted)).clicked() { ev.push(Event::ToggleMute(ti)); }
            let r = next();
            let tip = if track.locked { crate::i18n::t("Déverrouiller la piste", "Unlock the track") } else { crate::i18n::t("Verrouiller la piste", "Lock the track") };
            if icon_button(ui, &hp, r, Id::new(("lock", ti)), track.locked, Color32::from_rgb(176, 128, 52), tip, |p, c, col| icon_lock(p, c, col, track.locked)).clicked() { ev.push(Event::ToggleLocked(ti)); }
            if track.kind == TrackKind::Video {
                let r = next();
                let tip = if track.hidden { crate::i18n::t("Afficher la piste", "Show the track") } else { crate::i18n::t("Masquer la piste", "Hide the track") };
                if icon_button(ui, &hp, r, Id::new(("hide", ti)), track.hidden, Color32::from_rgb(64, 84, 116), tip, |p, c, col| icon_eye(p, c, col, !track.hidden)).clicked() { ev.push(Event::ToggleHidden(ti)); }
            }
            // Remove-track button, shown on hover.
            let rm_hover = ui.ctx().animate_bool_with_time(Id::new(("head_h", ti)), hresp.hovered() || hover.is_some_and(|h| head.contains(h)), 0.15);
            if rm_hover > 0.01 && n_tracks > 1 {
                let r = Rect::from_center_size(pos2(lane_left - 14.0, head.top() + 13.0), vec2(18.0, 16.0)).intersect(heads_clip);
                if r.height() > 4.0 {
                    let resp = ui.interact(r, Id::new(("rm_track", ti)), Sense::click()).on_hover_text(crate::i18n::t("Supprimer la piste", "Delete the track"));
                    let c = if resp.hovered() { DANGER } else { TEXT_DIM.gamma_multiply(rm_hover) };
                    hp.line_segment([r.center() - vec2(5.0, 0.0), r.center() + vec2(5.0, 0.0)], Stroke::new(2.0, c));
                    if resp.clicked() { ev.push(Event::RemoveTrack(ti)); }
                }
            }
            let mut menu_changed = false;
            hresp.context_menu(|ui| {
                ui.label(egui::RichText::new(crate::i18n::t("Volume de la piste", "Track volume")).small().color(TEXT_DIM));
                menu_changed |= ui.add(egui::Slider::new(&mut vol, 0.0..=2.0).step_by(0.05).custom_formatter(|v, _| format!("{:.0} %", v * 100.0))
                    .custom_parser(|s| s.trim().trim_end_matches('%').trim().replace(',', ".").parse::<f64>().ok().map(|v| v / 100.0))).changed();
                menu_changed |= ui.checkbox(&mut duck, crate::i18n::t("Baisser sous les autres pistes", "Duck under the other tracks")).on_hover_text(crate::i18n::t("La musique de cette piste baisse toute seule quand les autres pistes parlent (voix, interview)", "This track's music goes down by itself when the other tracks speak (voice, interview)")).changed();
                if kind == TrackKind::Video { ui.label(egui::RichText::new(crate::i18n::t("Le son des clips vidéo de la piste suit ces réglages.", "The sound of the track's video clips follows these settings.")).small().color(TEXT_DIM)); }
                if ui.button(crate::i18n::t("Volume d’origine", "Original volume")).clicked() { vol = 1.0; duck = false; menu_changed = true; ui.close(); }
            });
            if menu_changed {
                project.tracks[ti].volume = vol;
                project.tracks[ti].duck = duck;
                ev.push(Event::Edited);
            }
        }

        // Lanes: click = deselect + seek; media drop target.
        for (ti, row) in rows.iter().enumerate() {
            let track = &project.tracks[ti];
            let lane = Rect::from_min_max(pos2(lane_left, row.top()), row.max);
            let vis = lane.intersect(lanes_clip);
            if vis.height() <= 0.0 { continue; }
            let lr = ui.interact(vis, Id::new(("lane", ti)), Sense::click_and_drag());
            if lr.drag_started() && inp.drag.is_none() { self.marquee = lr.interact_pointer_pos(); }
            if lr.clicked() {
                ev.push(Event::Select(None));
                if let Some(p) = lr.interact_pointer_pos() { ev.push(Event::Seek(x2t(p.x))); }
            }
            if let (Some(DragPayload::Media(mid)), Some(p)) = (inp.drag, pointer) {
                if vis.contains(p) {
                    let ok = !track.locked && project.media(mid).is_some_and(|m| compatible(track.kind, media_kind(m)));
                    rp_.rect_stroke(vis.shrink(1.0), 4.0, Stroke::new(2.0, if ok { ACCENT } else { DANGER }), StrokeKind::Inside);
                    if released && ok {
                        let pts = snap_points(project, inp.playhead, None);
                        let t = if self.snap { snap(x2t(p.x), &pts, 8.0 / pps as f64) } else { x2t(p.x) };
                        ev.push(Event::DropMedia { media: mid, track: ti, time: t });
                    }
                }
            }
        }

        // Clips.
        let cp = painter.with_clip_rect(lanes_clip);
        let preset_target = match (inp.drag, pointer) {
            (Some(DragPayload::Preset(_)), Some(p)) if lanes_clip.contains(p) => rows.iter().position(|r| p.y >= r.top() && p.y < r.bottom())
                .and_then(|ti| (!project.tracks[ti].locked).then_some(ti))
                .and_then(|ti| project.tracks[ti].clips.iter().find(|c| { let t = x2t(p.x); t >= c.start && t < c.end() && clip_kind(c, project) != ClipKind::Media(MediaType::Audio, true) && clip_kind(c, project) != ClipKind::Media(MediaType::Audio, false) }).map(|c| c.id)),
            _ => None,
        };
        for (ti, row) in rows.iter().enumerate() {
            if row.bottom() < rows_top || row.top() > rows_bottom { continue; }
            let locked = project.tracks[ti].locked;
            for c in &project.tracks[ti].clips {
                let x0 = t2x(c.start);
                let x1 = t2x(c.end()).max(x0 + 2.0);
                let r = Rect::from_min_max(pos2(x0, row.top() + 3.0), pos2(x1, row.bottom() - 3.0));
                if r.right() < lane_left || r.left() > rect.right() { continue; }
                let vis = r.intersect(lanes_clip);
                if vis.width() <= 0.0 || vis.height() <= 0.0 { continue; }
                let body = ui.interact(vis, Id::new(("clip", c.id)), if locked { Sense::click() } else { Sense::click_and_drag() });
                let kind = clip_kind(c, project);
                let m = c.media_id.and_then(|id| project.media(id));
                if body.secondary_clicked() { ev.push(Event::Select(Some(c.id))); }
                body.context_menu(|ui| clip_menu(ui, c, m, inp.playhead, locked, &mut ev));
                let selected = inp.selected == Some(c.id) || inp.multi.contains(&c.id);
                let ctrl = ui.input(|i| i.modifiers.command);
                let hov = ui.ctx().animate_bool_with_time(Id::new(("clip_h", c.id)), body.hovered() || preset_target == Some(c.id), 0.12);
                let sel = ui.ctx().animate_bool_with_time(Id::new(("clip_s", c.id)), selected, 0.18);
                let base = kind_color(kind);
                let base = if project.tracks[ti].hidden { mix(base, Color32::from_gray(70), 0.6) } else { base };
                let body_col = mix(mix(base, BG, 0.55), base, hov * 0.25);
                let band_h = 17.0f32.min(r.height() / 2.0);
                let rad = 6.0;
                cp.rect_filled(r, rad, body_col);
                let inner = cp.with_clip_rect(r.shrink(1.0).intersect(lanes_clip));
                let content = Rect::from_min_max(pos2(r.left(), r.top() + band_h), r.max);
                let audio_view = project.tracks[ti].kind == TrackKind::Audio || matches!(kind, ClipKind::Media(MediaType::Audio, _));
                if let Some(m) = m {
                    if audio_view {
                        if let Some(w) = inp.waves.get(&m.id) {
                            let d = m.duration.max(1e-6);
                            let (u0, u1) = ((c.input / d) as f32, (c.out / d) as f32);
                            let uv = if c.reverse { Rect::from_min_max(pos2(u1, 0.0), pos2(u0, 1.0)) } else { Rect::from_min_max(pos2(u0, 0.0), pos2(u1, 1.0)) };
                            inner.image(w.id(), content.shrink2(vec2(0.0, 2.0)), uv, mix(base, Color32::WHITE, 0.55).gamma_multiply(0.9));
                        }
                    } else if let Some(th) = inp.thumbs.get(&m.id) {
                        let h = content.height();
                        let [tw, thh] = th.size();
                        let w = (h * tw as f32 / thh.max(1) as f32).max(8.0);
                        // Thumbnails at fixed time positions so they don't swim when trimming.
                        let mut x = content.left();
                        let mut n = 0;
                        while x < content.right() && n < 80 {
                            if x + w > lane_left {
                                let cell = Rect::from_min_size(pos2(x, content.top()), vec2(w, h));
                                inner.image(th.id(), cell, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::from_white_alpha(200));
                                inner.line_segment([cell.right_top(), cell.right_bottom()], Stroke::new(1.0, Color32::from_black_alpha(90)));
                            }
                            x += w;
                            n += 1;
                        }
                    }
                } else if let Some(s) = &c.shape {
                    // Annotation glyph.
                    let cc = content.center();
                    let col = mix(base, Color32::WHITE, 0.4);
                    let st = Stroke::new(1.5, col);
                    match s.kind {
                        crate::model::ShapeKind::Rectangle => { inner.rect_stroke(Rect::from_center_size(cc, vec2(22.0, 13.0)), 2.0, st, StrokeKind::Inside); }
                        crate::model::ShapeKind::Ellipse => { inner.add(egui::Shape::ellipse_stroke(cc, vec2(11.0, 7.0), st)); }
                        crate::model::ShapeKind::Arrow => { inner.arrow(cc - vec2(11.0, 0.0), vec2(22.0, 0.0), st); }
                        crate::model::ShapeKind::Highlight => { inner.rect_filled(Rect::from_center_size(cc, vec2(24.0, 10.0)), 2.0, col.gamma_multiply(0.5)); }
                    }
                }
                // Label band.
                let band = Rect::from_min_max(r.min, pos2(r.right(), r.top() + band_h));
                inner.rect_filled(band, egui::CornerRadius { nw: rad as u8, ne: rad as u8, sw: 0, se: 0 }, mix(base, Color32::WHITE, hov * 0.15));
                let mut label = match (&c.title, &c.shape, m) {
                    (Some(t), _, _) => format!("T  {}", t.content.replace('\n', " ")),
                    (None, Some(s), _) => s.kind.label().to_string(),
                    (None, None, Some(m)) => m.name.clone(),
                    _ => crate::i18n::t("Média manquant", "Missing media").to_string(),
                };
                if (c.speed - 1.0).abs() > 1e-9 && !c.ramped() { label += &format!("  ×{}", (c.speed * 1000.0).round() / 1000.0).replace('.', ","); }
                if c.reverse { label += crate::i18n::t("  inversé", "  reversed"); }
                if !c.effects.look_neutral() { label += "  fx"; }
                if c.effects.cropped() { label += crate::i18n::t("  rogné", "  cropped"); }
                if c.effects.keyed() { label += crate::i18n::t("  fond retiré", "  background removed"); }
                if c.ramped() { label = format!("{label}  ×{:.2}→{:.2}", c.speed, c.end_speed()).replace(".", ","); }
                if c.mask.is_some() { label += crate::i18n::t("  masque", "  mask"); }
                if c.blend != crate::model::BlendMode::Normal { label += &format!("  {}", c.blend.label().to_lowercase()); }
                let galley = ui.painter().layout_no_wrap(label, FontId::proportional(11.5), Color32::WHITE);
                let lp = pos2(r.left().max(lane_left) + 7.0, band.center().y - galley.size().y / 2.0);
                inner.galley(lp, galley, Color32::WHITE);
                // Fades: darkened ramps.
                let fade_tri = |a: Pos2, b: Pos2, c: Pos2| inner.add(egui::Shape::convex_polygon(vec![a, b, c], Color32::from_black_alpha(90), Stroke::new(1.0, Color32::from_white_alpha(70))));
                if c.fade_in > 0.0 { let fx = t2x(c.start + c.fade_in); fade_tri(content.left_top(), content.left_bottom(), pos2(fx, content.top())); }
                if c.fade_out > 0.0 { let fx = t2x(c.end() - c.fade_out); fade_tri(content.right_top(), pos2(fx, content.top()), content.right_bottom()); }
                // Keyframes: diamonds on the bottom edge; a click goes to the keyframe.
                for (ki, k) in c.keys.iter().enumerate() {
                    let kx = t2x(c.start + k.t);
                    if kx < r.left() - 1.0 || kx > r.right() + 1.0 { continue; }
                    let kc = pos2(kx.clamp(r.left() + 5.0, r.right() - 5.0), r.bottom() - 7.0);
                    let hit = Rect::from_center_size(kc, vec2(11.0, 11.0)).intersect(lanes_clip);
                    let kr = if hit.width() > 0.0 && hit.height() > 0.0 { Some(ui.interact(hit, Id::new(("key", c.id, ki)), Sense::click()).on_hover_text(crate::i18n::t("Image clé : cliquer pour y aller", "Keyframe: click to go there"))) } else { None };
                    let on = kr.as_ref().is_some_and(|k| k.hovered()) || (inp.playhead - (c.start + k.t)).abs() < 0.5 / inp.fps.max(1) as f64;
                    let s = if on { 5.5 } else { 4.5 };
                    inner.add(egui::Shape::convex_polygon(vec![kc + vec2(0.0, -s), kc + vec2(s, 0.0), kc + vec2(0.0, s), kc + vec2(-s, 0.0)], if on { SNAP } else { Color32::from_rgb(250, 230, 160) }, Stroke::new(1.0, Color32::from_black_alpha(170))));
                    if kr.is_some_and(|k| k.clicked()) { ev.push(Event::Select(Some(c.id))); ev.push(Event::Seek(c.start + k.t)); }
                }
                if locked { hatch(&inner, r, Color32::from_black_alpha(70)); }
                // Border: selection glow.
                if sel > 0.0 {
                    cp.rect_stroke(r.expand(1.5), rad + 1.5, Stroke::new(3.0, SELECT.gamma_multiply(0.25 * sel)), StrokeKind::Outside);
                }
                let border = mix(mix(Color32::from_black_alpha(140), mix(base, Color32::WHITE, 0.4), hov * 0.6), SELECT, sel);
                cp.rect_stroke(r, rad, Stroke::new(1.0 + 1.2 * sel, border), StrokeKind::Inside);
                if preset_target == Some(c.id) {
                    cp.rect_stroke(r.expand(2.0), rad + 2.0, Stroke::new(2.5, ACCENT), StrokeKind::Outside);
                }

                if locked {
                    if body.clicked() { ev.push(if ctrl { Event::ToggleSelect(c.id) } else { Event::Select(Some(c.id)) }); }
                    continue;
                }
                let hw = HANDLE_W.min(r.width() / 3.0);
                let hl = Rect::from_min_max(r.min, pos2(r.left() + hw, r.bottom())).intersect(lanes_clip);
                let hr = Rect::from_min_max(pos2(r.right() - hw, r.top()), r.max).intersect(lanes_clip);
                let mut grabbed = None;
                for (hrect, salt, mode) in [(hl, "hl", Mode::Left), (hr, "hr", Mode::Right)] {
                    if hrect.width() <= 0.0 { continue; }
                    let h = ui.interact(hrect, Id::new((salt, c.id)), Sense::drag());
                    let ha = ui.ctx().animate_bool_with_time(Id::new((salt, c.id, "a")), h.hovered() || h.dragged(), 0.1);
                    if h.hovered() || h.dragged() { ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal); }
                    if ha > 0.0 {
                        let bar = Rect::from_center_size(hrect.center(), vec2(3.0, (r.height() - 12.0).max(4.0)));
                        inner.rect_filled(hrect, 2.0, Color32::from_white_alpha((40.0 * ha) as u8));
                        inner.rect_filled(bar, 1.5, Color32::from_white_alpha((220.0 * ha) as u8));
                    }
                    if h.drag_started() { grabbed = Some((mode, h.interact_pointer_pos())); }
                }
                // Fade knobs on the top corners of the picture area, at the end of each fade ramp. Registered
                // after the trim handles: at a corner (no fade yet) the knob wins.
                if r.width() >= 30.0 {
                    let active = self.drag.as_ref().is_some_and(|d| d.clip == c.id && matches!(d.mode, Mode::FadeIn | Mode::FadeOut));
                    for (mode, salt, x) in [(Mode::FadeIn, "fi", t2x(c.start + c.fade_in).max(r.left() + 7.0)), (Mode::FadeOut, "fo", t2x(c.end() - c.fade_out).min(r.right() - 7.0))] {
                        let centre = pos2(x, content.top());
                        let hit = Rect::from_center_size(centre, vec2(14.0, 14.0)).intersect(lanes_clip);
                        if hit.width() <= 0.0 || hit.height() <= 0.0 { continue; }
                        let h = ui.interact(hit, Id::new((salt, c.id)), Sense::drag());
                        let tip = if mode == Mode::FadeIn { crate::i18n::t("Glisser : fondu d’entrée", "Drag: fade in") } else { crate::i18n::t("Glisser : fondu de sortie", "Drag: fade out") };
                        let h = h.on_hover_text(tip);
                        let ka = ui.ctx().animate_bool_with_time(Id::new((salt, c.id, "a")), h.hovered() || h.dragged(), 0.1);
                        let show = hov.max(sel).max(ka).max(if active { 1.0 } else { 0.0 });
                        if show > 0.01 {
                            inner.circle_filled(centre, 4.5 + 1.5 * ka, Color32::from_white_alpha((235.0 * show) as u8));
                            inner.circle_stroke(centre, 4.5 + 1.5 * ka, Stroke::new(1.0, Color32::from_black_alpha((160.0 * show) as u8)));
                        }
                        if h.hovered() || h.dragged() { ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal); }
                        if h.drag_started() { grabbed = Some((mode, h.interact_pointer_pos())); }
                    }
                }
                if body.clicked() { ev.push(if ctrl { Event::ToggleSelect(c.id) } else { Event::Select(Some(c.id)) }); }
                if grabbed.is_none() && body.drag_started() { grabbed = Some((Mode::Move, body.interact_pointer_pos())); }
                if let (Some((mode, Some(p))), None) = (grabbed, &self.drag) {
                    // A selected clip of a group drags the whole group along.
                    let in_group = mode == Mode::Move && inp.multi.len() > 1 && inp.multi.contains(&c.id);
                    let group: Vec<(u64, f64)> = if in_group {
                        inp.multi.iter().filter(|id| **id != c.id).filter_map(|id| find_clip(project, *id).filter(|(t, _)| !project.tracks[*t].locked).map(|(t, i)| (*id, project.tracks[t].clips[i].start))).collect()
                    } else {
                        ev.push(Event::Select(Some(c.id)));
                        vec![]
                    };
                    let fade0 = if mode == Mode::FadeOut { c.fade_out } else { c.fade_in };
                    self.drag = Some(Drag { clip: c.id, mode, x0: p.x, orig: Span { start: c.start, input: c.input, out: c.out }, grab: x2t(p.x) - c.start, moved: false, fade0, group });
                }
            }
        }
        if let (Some(DragPayload::Preset(preset)), Some(clip)) = (inp.drag, preset_target) {
            if released { ev.push(Event::DropPreset { clip, preset }); }
        }

        // Transition badges.
        let spans = project.transitions();
        if !self.born_init {
            for s in &spans { self.born.insert((s.a, s.b), -10.0); }
            self.born_init = true;
        }
        self.born.retain(|k, _| spans.iter().any(|s| (s.a, s.b) == *k));
        for s in &spans {
            let Some(row) = rows.get(s.track) else { continue };
            let born = *self.born.entry((s.a, s.b)).or_insert(now);
            let u = ((now - born) / 0.35).clamp(0.0, 1.0) as f32;
            if u < 1.0 { ui.ctx().request_repaint(); }
            // easeOutBack for the drop-in.
            let k = { let c1 = 1.70158f32; let v = u - 1.0; 1.0 + (c1 + 1.0) * v * v * v + c1 * v * v };
            let cx = t2x(s.center);
            let win = Rect::from_min_max(pos2(t2x(s.center - s.half), row.top() + 3.0), pos2(t2x(s.center + s.half), row.bottom() - 3.0));
            if win.right() < lane_left || win.left() > rect.right() { continue; }
            let selected = inp.selected == Some(s.a);
            cp.rect_filled(win, 4.0, Color32::from_white_alpha((28.0 * u) as u8));
            cp.rect_stroke(win, 4.0, Stroke::new(1.0, Color32::from_white_alpha((70.0 * u) as u8)), StrokeKind::Inside);
            let badge = Rect::from_center_size(pos2(cx, row.center().y + 4.0), vec2(26.0, 18.0) * k.max(0.05));
            let resp = ui.interact(badge.expand(2.0).intersect(lanes_clip), Id::new(("tr_badge", s.a)), Sense::click()).on_hover_text(format!("Transition : {} ({} s)", s.kind.label(), egui::emath::format_with_decimals_in_range(s.half * 2.0, 0..=2).replace('.', ",")));
            let bh = ui.ctx().animate_bool_with_time(Id::new(("tr_h", s.a)), resp.hovered(), 0.12);
            cp.rect_filled(badge, 5.0, mix(BTN, BTN_HOVER, bh));
            cp.rect_stroke(badge, 5.0, Stroke::new(if selected { 2.0 } else { 1.0 }, if selected { SELECT } else { Color32::from_white_alpha(120) }), StrokeKind::Inside);
            bowtie(&cp, badge.center(), vec2(8.0, 5.5) * k.max(0.05), mix(Color32::from_gray(210), Color32::WHITE, bh), Stroke::NONE);
            if resp.clicked() { ev.push(Event::Select(Some(s.a))); }
        }

        // Library drop targets: transitions (cuts), shapes/titles (lanes).
        match (inp.drag, pointer) {
            (Some(DragPayload::Transition(kind)), p) => {
                let cuts = find_cuts(project);
                let ptr_track = p.filter(|p| lanes_clip.contains(*p)).and_then(|p| rows.iter().position(|r| p.y >= r.top() && p.y < r.bottom()));
                let near = match (p, ptr_track) {
                    (Some(p), Some(ti)) if !project.tracks[ti].locked => nearest_cut(&cuts, ti, x2t(p.x), 24.0 / pps as f64),
                    _ => None,
                };
                let pulse = (0.5 + 0.5 * (now * 5.0).sin()) as f32;
                ui.ctx().request_repaint();
                for cut in &cuts {
                    if project.tracks[cut.track].locked { continue; }
                    let Some(row) = rows.get(cut.track) else { continue };
                    let x = t2x(cut.time);
                    let hot = near == Some(*cut);
                    let col = if hot { ACCENT } else { ACCENT.gamma_multiply(0.35 + 0.3 * pulse) };
                    let r = Rect::from_center_size(pos2(x, row.center().y), vec2(if hot { 6.0 } else { 4.0 }, row.height() - 6.0));
                    if hot { cp.rect_filled(r.expand2(vec2(8.0, 0.0)), 6.0, ACCENT.gamma_multiply(0.18)); }
                    cp.rect_filled(r, 2.0, col);
                    if hot { bowtie(&cp, pos2(x, row.top() - 1.0 + 9.0), vec2(7.0, 5.0), Color32::WHITE, Stroke::NONE); }
                }
                if let (Some(cut), true) = (near, released) { ev.push(Event::DropTransition { clip: cut.left, kind }); }
                if let Some(cut) = near {
                    if let Some(p) = p { painter.text(p + vec2(14.0, -14.0), Align2::LEFT_BOTTOM, kind.label(), FontId::proportional(12.0), Color32::WHITE); }
                    let _ = cut;
                }
            }
            (Some(pl @ (DragPayload::Shape(_) | DragPayload::Title)), Some(p)) if lanes_clip.contains(p) => {
                if let Some(ti) = rows.iter().position(|r| p.y >= r.top() && p.y < r.bottom()) {
                    let track = &project.tracks[ti];
                    let ok = track.kind == TrackKind::Video && !track.locked;
                    let lane = Rect::from_min_max(pos2(lane_left, rows[ti].top()), rows[ti].max).intersect(lanes_clip);
                    let pts = snap_points(project, inp.playhead, None);
                    let t = if self.snap { snap(x2t(p.x), &pts, 8.0 / pps as f64) } else { x2t(p.x) };
                    let col = if ok { ACCENT } else { DANGER };
                    cp.rect_filled(lane, 0.0, col.gamma_multiply(0.08));
                    cp.rect_stroke(lane.shrink(1.0), 4.0, Stroke::new(2.0, col), StrokeKind::Inside);
                    if ok {
                        let x = t2x(t);
                        cp.line_segment([pos2(x, lane.top() + 2.0), pos2(x, lane.bottom() - 2.0)], Stroke::new(2.0, col));
                        let ghost = Rect::from_min_size(pos2(x, lane.top() + 4.0), vec2(3.0 * pps, lane.height() - 8.0));
                        let gk = if pl == DragPayload::Title { ClipKind::Title } else { ClipKind::Shape };
                        cp.rect_filled(ghost, 6.0, kind_color(gk).gamma_multiply(0.35));
                        if released {
                            match pl {
                                DragPayload::Shape(kind) => ev.push(Event::DropShape { kind, track: ti, time: t }),
                                _ => ev.push(Event::DropTitle { track: ti, time: t }),
                            }
                        }
                    }
                }
            }
            _ => {}
        }

        // Active drag.
        let down = ui.input(|i| i.pointer.primary_down());
        if let Some(d) = &mut self.drag {
            if down {
                if let Some(p) = pointer {
                    if d.moved || (p.x - d.x0).abs() >= 3.0 {
                        d.moved = true;
                        let target_track = rows.iter().position(|r| p.y >= r.top() && p.y < r.bottom()).filter(|&t| !project.tracks[t].locked);
                        let target_track = if d.group.is_empty() { target_track } else { None };
                        self.snap_hint = apply_drag(project, d, p.x, target_track, &x2t, self.snap, pps, inp.playhead, inp.fps);
                        if !d.group.is_empty() {
                            if let Some((ti, ci)) = find_clip(project, d.clip) {
                                let lo = d.group.iter().map(|g| g.1).fold(d.orig.start, f64::min);
                                let delta = (project.tracks[ti].clips[ci].start - d.orig.start).max(-lo);
                                project.tracks[ti].clips[ci].start = d.orig.start + delta;
                                for (id, s0) in &d.group {
                                    if let Some((gt, gi)) = find_clip(project, *id) { project.tracks[gt].clips[gi].start = (s0 + delta).max(0.0); }
                                }
                            }
                        }
                        ev.push(Event::Edited);
                    }
                }
            } else {
                if d.moved {
                    if let Some((ti, _)) = find_clip(project, d.clip) {
                        if d.mode == Mode::Move {
                            let mut moved = false;
                            for id in std::iter::once(d.clip).chain(d.group.iter().map(|g| g.0)) {
                                let Some((ti, ci)) = find_clip(project, id) else { continue };
                                let c = &project.tracks[ti].clips[ci];
                                let s = project.free_start(ti, c.start, c.duration(), Some(c.id));
                                moved |= (s - c.start).abs() > 1e-6;
                                project.tracks[ti].clips[ci].start = s;
                                sort_track(project, ti);
                            }
                            if moved { ev.push(Event::Overlap); }
                        }
                        sort_track(project, ti);
                    }
                    ev.push(Event::Edited);
                }
                self.drag = None;
            }
        }
        if self.drag.is_none() { self.snap_hint = None; }
        if let Some(a) = self.marquee {
            let b = hover.unwrap_or(a);
            let sel = Rect::from_two_pos(a, b);
            let mp = painter.with_clip_rect(lanes_clip);
            mp.rect_filled(sel, 2.0, ACCENT.gamma_multiply(0.12));
            mp.rect_stroke(sel, 2.0, Stroke::new(1.0, ACCENT), StrokeKind::Inside);
            if !down {
                self.marquee = None;
                if sel.width() > 4.0 || sel.height() > 4.0 {
                    let mut ids = vec![];
                    for (ti, row) in rows.iter().enumerate() {
                        for c in &project.tracks[ti].clips {
                            let r = Rect::from_min_max(pos2(t2x(c.start), row.top() + 3.0), pos2(t2x(c.end()).max(t2x(c.start) + 2.0), row.bottom() - 3.0));
                            if r.intersects(sel) { ids.push(c.id); }
                        }
                    }
                    ev.push(Event::SelectMany(ids));
                }
            } else {
                ui.ctx().request_repaint();
            }
        }
        // Fade length next to the pointer while a fade knob is dragged.
        if let (Some(d), Some(p)) = (&self.drag, pointer) {
            if let (true, Some((ti, ci))) = (matches!(d.mode, Mode::FadeIn | Mode::FadeOut), find_clip(project, d.clip)) {
                let c = &project.tracks[ti].clips[ci];
                let text = if d.mode == Mode::FadeIn { if crate::i18n::english() { format!("Fade in: {}", secs_fr(c.fade_in)) } else { format!("Fondu d’entrée : {}", secs_fr(c.fade_in)) } } else { if crate::i18n::english() { format!("Fade out: {}", secs_fr(c.fade_out)) } else { format!("Fondu de sortie : {}", secs_fr(c.fade_out)) } };
                let galley = ui.painter().layout_no_wrap(text, FontId::proportional(12.0), Color32::WHITE);
                let at = pos2(p.x + 14.0, p.y - 26.0);
                let bg = Rect::from_min_size(at, galley.size()).expand2(vec2(7.0, 4.0));
                let tp = ui.painter();
                tp.rect_filled(bg, 5.0, Color32::from_rgba_unmultiplied(14, 20, 32, 235));
                tp.rect_stroke(bg, 5.0, Stroke::new(1.0, ACCENT.gamma_multiply(0.7)), StrokeKind::Inside);
                tp.galley(at, galley, Color32::WHITE);
            }
        }
        // Snap guide.
        if let Some(st) = self.snap_hint {
            let x = t2x(st);
            if x >= lane_left && x <= rect.right() {
                let gp = painter.with_clip_rect(lanes_clip);
                gp.line_segment([pos2(x, rows_top), pos2(x, rows_bottom)], Stroke::new(5.0, SNAP.gamma_multiply(0.18)));
                gp.line_segment([pos2(x, rows_top), pos2(x, rows_bottom)], Stroke::new(1.5, SNAP));
            }
        }

        // In/out range: band and brackets on the ruler, what lies outside dimmed in the lanes.
        if let Some((a, b)) = project.in_out() {
            let (xa, xb) = (t2x(a), t2x(b));
            let lp = painter.with_clip_rect(lanes_clip);
            lp.rect_filled(Rect::from_min_max(pos2(lane_left, rows_top), pos2(xa, rows_bottom)), 0.0, Color32::from_black_alpha(90));
            lp.rect_filled(Rect::from_min_max(pos2(xb, rows_top), pos2(rect.right(), rows_bottom)), 0.0, Color32::from_black_alpha(90));
            let rp = painter.with_clip_rect(ruler);
            rp.rect_filled(Rect::from_min_max(pos2(xa, ruler.top() + 1.0), pos2(xb, ruler.bottom())), 0.0, ACCENT.gamma_multiply(0.16));
            for (x, dx, set) in [(xa, 6.0, project.mark_in.is_some()), (xb, -6.0, project.mark_out.is_some())] {
                if !set { continue; }
                let (top, bot) = (ruler.top() + 2.0, ruler.bottom() - 1.0);
                rp.add(egui::Shape::line(vec![pos2(x + dx, top), pos2(x, top), pos2(x, bot), pos2(x + dx, bot)], Stroke::new(2.0, ACCENT)));
                lp.line_segment([pos2(x, rows_top), pos2(x, rows_bottom)], Stroke::new(1.0, ACCENT.gamma_multiply(0.5)));
            }
        }

        // Playhead.
        let px = t2x(inp.playhead);
        if px >= lane_left && px <= rect.right() {
            painter.line_segment([pos2(px, rect.top() + 6.0), pos2(px, rows_bottom)], Stroke::new(1.5, PLAYHEAD));
            let top = rect.top() + 2.0;
            painter.add(egui::Shape::convex_polygon(vec![pos2(px - 6.0, top), pos2(px + 6.0, top), pos2(px + 6.0, top + 8.0), pos2(px, top + 14.0), pos2(px - 6.0, top + 8.0)], PLAYHEAD, Stroke::NONE));
        }

        // Scrollbar.
        let sb = Rect::from_min_max(pos2(lane_left, rect.bottom() - SCROLLBAR_H), rect.max);
        painter.rect_filled(sb, 0.0, Color32::from_rgb(16, 23, 36));
        let ratio = lane_w / content_w;
        let thumb = Rect::from_min_size(pos2(lane_left + self.scroll * ratio, sb.top() + 2.0), vec2((lane_w * ratio).max(20.0), SCROLLBAR_H - 4.0));
        let sr = ui.interact(sb, Id::new("tl_scrollbar"), Sense::drag());
        let sh = ui.ctx().animate_bool_with_time(Id::new("tl_sb_h"), sr.hovered() || sr.dragged(), 0.12);
        painter.rect_filled(thumb, 3.0, mix(Color32::from_rgb(52, 70, 100), ACCENT, sh * 0.7));
        if sr.dragged() { self.scroll = (self.scroll + sr.drag_delta().x / ratio).clamp(0.0, (content_w - lane_w).max(0.0)); }
        ev
    }
}


fn snap_points(p: &Project, playhead: f64, exclude: Option<u64>) -> Vec<f64> {
    let mut pts = vec![playhead, 0.0];
    pts.extend(p.markers.iter().copied());
    for t in &p.tracks { for c in &t.clips { if Some(c.id) != exclude { pts.push(c.start); pts.push(c.end()); } } }
    pts
}

/// Applies a drag step. Returns the time snapped to, if any (for the guide line).
#[allow(clippy::too_many_arguments)]
fn apply_drag(p: &mut Project, d: &Drag, px: f32, target_track: Option<usize>, x2t: &dyn Fn(f32) -> f64, snapping: bool, pps: f32, playhead: f64, fps: u32) -> Option<f64> {
    let Some((mut ti, mut ci)) = find_clip(p, d.clip) else { return None };
    let pts = snap_points(p, playhead, Some(d.clip));
    let thr = 8.0 / pps as f64;
    let hit = std::cell::Cell::new(None);
    let sn = |t: f64| if snapping { let s = snap(t, &pts, thr); if s != t { hit.set(Some(s)); } s } else { t };
    let min_dur = 1.0 / fps.max(1) as f64;
    let kind = clip_kind(&p.tracks[ti].clips[ci], p);
    let media = p.tracks[ti].clips[ci].media_id.and_then(|id| p.media(id)).cloned();
    let dx = ((px - d.x0) / pps) as f64;
    match d.mode {
        Mode::FadeIn | Mode::FadeOut => {
            let c = &mut p.tracks[ti].clips[ci];
            let fade_in = d.mode == Mode::FadeIn;
            let other = if fade_in { c.fade_out } else { c.fade_in };
            let v = fade_drag(d.fade0, dx, fade_in, c.duration(), other, fps);
            if fade_in { c.fade_in = v; } else { c.fade_out = v; }
            return None;
        }
        Mode::Move => {
            if let Some(nt) = target_track {
                if nt != ti && compatible(p.tracks[nt].kind, kind) {
                    let c = p.tracks[ti].clips.remove(ci);
                    p.tracks[nt].clips.push(c);
                    ti = nt;
                    ci = p.tracks[nt].clips.len() - 1;
                }
            }
            let dur = p.tracks[ti].clips[ci].duration();
            let s = (x2t(px) - d.grab).max(0.0);
            let ss = sn(s);
            let se = sn(s + dur) - dur;
            let (s, h) = if (ss - s).abs() <= (se - s).abs() { (ss, ss) } else { (se, se + dur) };
            hit.set(((s - (x2t(px) - d.grab).max(0.0)).abs() > 1e-9).then_some(h));
            p.tracks[ti].clips[ci].start = s.max(0.0);
        }
        Mode::Left => {
            let others: Vec<(f64, f64)> = p.tracks[ti].clips.iter().filter(|c| c.id != d.clip).map(|c| (c.start, c.end())).collect();
            let prev_end = others.iter().filter(|o| o.1 <= d.orig.start + EPS).map(|o| o.1).fold(0.0, f64::max);
            let c = &mut p.tracks[ti].clips[ci];
            let still = media.as_ref().is_none_or(|m| m.kind == MediaType::Image);
            if c.reverse && !still {
                // The left edge shows `out`: trim in the mirrored source (sd - t).
                let sd = media.as_ref().map_or(0.0, |m| m.duration);
                let sp = trim_left(mirror(d.orig, sd), c.speed, false, prev_end, sn(d.orig.start + dx), min_dur);
                c.start = sp.start;
                c.input = sd - sp.out;
                c.out = sd - sp.input;
            } else {
                let sp = trim_left(d.orig, c.speed, still, prev_end, sn(d.orig.start + dx), min_dur);
                c.start = sp.start;
                c.input = sp.input;
                c.out = sp.out;
            }
        }
        Mode::Right => {
            let c = &p.tracks[ti].clips[ci];
            let dur = (d.orig.out - d.orig.input) / c.speed;
            let next = p.tracks[ti].clips.iter().filter(|o| o.id != d.clip && o.start >= d.orig.start + dur - EPS).map(|o| o.start).fold(f64::INFINITY, f64::min);
            let src = media.as_ref().filter(|m| m.kind != MediaType::Image).map(|m| m.duration);
            let c = &mut p.tracks[ti].clips[ci];
            match src {
                Some(sd) if c.reverse => c.input = sd - trim_right(mirror(d.orig, sd), c.speed, Some(sd), next, sn(d.orig.start + dur + dx), min_dur),
                _ => c.out = trim_right(d.orig, c.speed, src, next, sn(d.orig.start + dur + dx), min_dur),
            }
        }
    }
    let c = &mut p.tracks[ti].clips[ci];
    c.fade_in = c.fade_in.min(c.duration());
    c.fade_out = c.fade_out.min(c.duration());
    hit.get()
}

/// Source span seen from the other end (`sd` = source duration), for reversed clips.
pub fn mirror(s: Span, sd: f64) -> Span { Span { start: s.start, input: sd - s.out, out: sd - s.input } }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fade_lengths() {
        // Whole frames, from the length at the grab; never past what the other fade leaves.
        assert!((fade_drag(0.0, 0.61, true, 4.0, 0.0, 25) - 0.6).abs() < 1e-9);
        assert!((fade_drag(1.0, 0.28, false, 4.0, 0.0, 25) - 0.72).abs() < 1e-9);
        assert_eq!(fade_drag(0.5, -2.0, true, 4.0, 0.0, 25), 0.0);
        assert!((fade_drag(0.0, 9.0, true, 4.0, 1.5, 25) - 2.5).abs() < 1e-9);
        assert_eq!(fade_drag(0.0, 1.0, true, 1.0, 2.0, 25), 0.0);
        assert_eq!(secs_fr(0.5), "0,50 s");
    }

    /// Drives the real widget with pointer events: dragging the fade-in knob 36 px right (0.6 s at 60 px/s)
    /// sets a 0.6 s fade, the clip does not move or trim; the fade-out knob dragged 48 px left gives 0.8 s.
    /// At a clip corner with no fade yet, the knob wins over the trim handle.
    #[test]
    fn fade_knobs_drag() {
        let ctx = egui::Context::default();
        let mut tl = Timeline::default();
        let mut p = Project::default();
        p.tracks[1].clips.push(Clip { id: 5, start: 1.0, out: 4.0, title: Some(crate::model::Title::new("T")), ..Default::default() });
        let (thumbs, waves) = (HashMap::new(), HashMap::new());
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 400.0));
        let frame = |events: Vec<egui::Event>, tl: &mut Timeline, p: &mut Project| {
            let raw = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
            let _ = ctx.run_ui(raw, |ui| {
                let inp = Input { thumbs: &thumbs, waves: &waves, playhead: 0.0, selected: Some(5), multi: &[], fps: 25, drag: None, follow: false };
                tl.show(ui, p, inp);
            });
        };
        let mv = |p: Pos2| egui::Event::PointerMoved(p);
        let btn = |p: Pos2, pressed: bool| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let drag = |id: (&str, u64), dx: f32, tl: &mut Timeline, p: &mut Project| {
            frame(vec![], tl, p);
            frame(vec![], tl, p);
            let k = ctx.read_response(Id::new(id)).expect("poignée de fondu").rect.center();
            frame(vec![mv(k)], tl, p);
            frame(vec![btn(k, true)], tl, p);
            frame(vec![mv(k + vec2(dx / 3.0, 0.0))], tl, p);
            frame(vec![mv(k + vec2(dx, 0.0))], tl, p);
            frame(vec![btn(k + vec2(dx, 0.0), false)], tl, p);
            frame(vec![], tl, p);
        };
        assert_eq!(tl.pps, 60.0);
        drag(("fi", 5), 36.0, &mut tl, &mut p);
        let c = p.tracks[1].clips[0].clone();
        assert!((c.fade_in - 0.6).abs() < 1e-6, "fondu d’entrée {}", c.fade_in);
        assert_eq!((c.start, c.input, c.out, c.fade_out), (1.0, 0.0, 4.0, 0.0));
        drag(("fo", 5), -48.0, &mut tl, &mut p);
        let c = &p.tracks[1].clips[0];
        assert!((c.fade_out - 0.8).abs() < 1e-6 && (c.fade_in - 0.6).abs() < 1e-6, "fondus {} {}", c.fade_in, c.fade_out);
        assert_eq!((c.start, c.out), (1.0, 4.0));
        assert!(!tl.is_dragging());
    }

    #[test]
    fn compat() {
        assert!(compatible(TrackKind::Video, ClipKind::Title));
        assert!(!compatible(TrackKind::Audio, ClipKind::Title));
        assert!(compatible(TrackKind::Audio, ClipKind::Media(MediaType::Video, true)));
        assert!(!compatible(TrackKind::Audio, ClipKind::Media(MediaType::Video, false)));
        assert!(!compatible(TrackKind::Video, ClipKind::Media(MediaType::Audio, true)));
        assert!(compatible(TrackKind::Video, ClipKind::Media(MediaType::Image, false)));
    }

    #[test]
    fn snapping() {
        assert_eq!(snap(1.05, &[0.0, 1.0, 3.0], 0.1), 1.0);
        assert_eq!(snap(1.5, &[0.0, 1.0, 3.0], 0.1), 1.5);
    }

    #[test]
    fn trims() {
        let o = Span { start: 10.0, input: 2.0, out: 6.0 };
        // Video: cannot go before source start (start - input = 8).
        assert_eq!(trim_left(o, 1.0, false, 0.0, 5.0, 0.1), Span { start: 8.0, input: 0.0, out: 6.0 });
        // Bounded by previous clip.
        assert_eq!(trim_left(o, 1.0, false, 9.0, 5.0, 0.1).start, 9.0);
        // Still: extends freely, out grows.
        assert_eq!(trim_left(Span { start: 10.0, input: 0.0, out: 5.0 }, 1.0, true, 0.0, 7.0, 0.1), Span { start: 7.0, input: 0.0, out: 8.0 });
        // Right: bounded by source duration 7 => end 15.
        assert_eq!(trim_right(o, 1.0, Some(7.0), f64::INFINITY, 30.0, 0.1), 7.0);
        assert_eq!(trim_right(o, 1.0, None, 12.0, 30.0, 0.1), 4.0);
        // Minimum duration.
        assert!((trim_right(o, 1.0, None, 99.0, 0.0, 0.5) - 2.5).abs() < 1e-9);
        // Reversed clip (source 10 s, shows 6 -> 2): moving the left edge right by 1 s lowers `out`.
        let m = mirror(o, 10.0);
        assert_eq!(m, Span { start: 10.0, input: 4.0, out: 8.0 });
        let r = trim_left(m, 1.0, false, 0.0, 11.0, 0.1);
        assert_eq!((10.0 - r.out, 10.0 - r.input), (2.0, 5.0));
        // ...and cannot extend left past the end of the source (out = 10 => start 6).
        assert_eq!(trim_left(m, 1.0, false, 0.0, 0.0, 0.1).start, 6.0);
    }

    #[test]
    fn formats() {
        assert_eq!(format_timecode(3.5, 30), "00:00:03:15");
        assert_eq!(format_timecode(3661.0, 25), "01:01:01:00");
        assert_eq!(format_ruler(65.0), "1:05");
        assert_eq!(format_ruler(0.5), "0:00.5");
        assert_eq!(ruler_step(60.0), 2.0);
        assert_eq!(ruler_step(400.0), 0.5);
    }

    #[test]
    fn cuts_and_markers() {
        let mut p = Project::default();
        let mk = |id, start: f64, out: f64| Clip { id, start, out, ..Default::default() };
        p.tracks[1].clips = vec![mk(1, 0.0, 2.0), mk(2, 2.0, 3.0), mk(3, 6.0, 1.0)];
        p.tracks[2].clips = vec![mk(4, 0.0, 2.0), mk(5, 2.0, 1.0)]; // audio track: no cuts
        let cuts = find_cuts(&p);
        assert_eq!(cuts, vec![Cut { track: 1, left: 1, right: 2, time: 2.0 }]);
        assert_eq!(nearest_cut(&cuts, 1, 2.2, 0.3).map(|c| c.left), Some(1));
        assert!(nearest_cut(&cuts, 1, 2.5, 0.3).is_none());
        assert!(nearest_cut(&cuts, 0, 2.0, 0.3).is_none());
        let m = [1.0, 5.0, 5.2];
        assert_eq!(marker_hit(&m, 5.15, 0.1), Some(2));
        assert_eq!(marker_hit(&m, 0.95, 0.1), Some(0));
        assert_eq!(marker_hit(&m, 3.0, 0.1), None);
        assert!((fit_pps(10.0, 1000.0) - 95.0).abs() < 1e-3);
        assert!(compatible(TrackKind::Video, ClipKind::Shape) && !compatible(TrackKind::Audio, ClipKind::Shape));
    }
}
