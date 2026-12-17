#![allow(deprecated)]
//! Inspector of the selected clip: collapsible sections.
use crate::model::{BlendMode, ChromaKey, Clip, Curves, Ease, EffectPreset, Mask, MaskKind, MaskMode, MediaType, Motion, Project, ShapeKind, TextAlign, TrackKind, Transition, TransitionGroup, TransitionKind};

/// What the inspector needs from the app, and what it asks back.
#[derive(Default)]
pub struct Extra {
    /// Timeline time of the playhead (keyframes).
    pub playhead: f64,
    /// Asks the app to read the green-screen colour from the picture.
    pub detect_key: bool,
    /// Set when the clip's new start overlapped another clip and was moved to a free spot.
    pub moved: bool,
    pub action: Option<Action>,
}

/// Work the app does for the inspector (dialogs, long jobs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action { Stabilize(u64), TrackMask(u64), PickLut(u64), AutoSubtitles(u64), Proxy(u64), Seek(f64) }

/// Curve editor: points of one channel in a square, dragged with the mouse.
/// Double click adds a point, right click removes one (the two ends stay).
fn curve_editor(ui: &mut Ui, pts: &mut Vec<[f32; 2]>, col: egui::Color32) -> bool {
    if pts.len() < 2 { *pts = vec![[0.0, 0.0], [1.0, 1.0]]; }
    let size = ui.available_width().min(220.0);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(size, size * 0.75), egui::Sense::click());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 4.0, theme::BG0);
    for i in 1..4 {
        let f = i as f32 / 4.0;
        let s = egui::Stroke::new(1.0, theme::BORDER);
        p.line_segment([egui::pos2(rect.left() + rect.width() * f, rect.top()), egui::pos2(rect.left() + rect.width() * f, rect.bottom())], s);
        p.line_segment([egui::pos2(rect.left(), rect.top() + rect.height() * f), egui::pos2(rect.right(), rect.top() + rect.height() * f)], s);
    }
    p.line_segment([rect.left_bottom(), rect.right_top()], egui::Stroke::new(1.0, theme::TEXT_FAINT));
    let to = |q: [f32; 2]| egui::pos2(rect.left() + q[0] * rect.width(), rect.bottom() - q[1] * rect.height());
    let from = |s: egui::Pos2| [((s.x - rect.left()) / rect.width()).clamp(0.0, 1.0), ((rect.bottom() - s.y) / rect.height()).clamp(0.0, 1.0)];
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
    p.add(egui::Shape::line(pts.iter().map(|q| to(*q)).collect(), egui::Stroke::new(2.0, col)));
    let mut changed = false;
    let mut remove = None;
    let n = pts.len();
    for (i, q) in pts.iter_mut().enumerate() {
        let c = to(*q);
        let r = ui.interact(egui::Rect::from_center_size(c, egui::vec2(14.0, 14.0)), ui.id().with(("curve_pt", i)), egui::Sense::click_and_drag());
        if r.dragged() {
            if let Some(ptr) = r.interact_pointer_pos() {
                let mut v = from(ptr);
                // The ends keep their input; inner points stay between their neighbours.
                if i == 0 { v[0] = 0.0; } else if i == n - 1 { v[0] = 1.0; }
                *q = v;
                changed = true;
            }
        }
        if r.secondary_clicked() && i > 0 && i < n - 1 { remove = Some(i); }
        let hot = r.hovered() || r.dragged();
        p.circle_filled(c, if hot { 5.5 } else { 4.0 }, col);
        p.circle_stroke(c, if hot { 5.5 } else { 4.0 }, egui::Stroke::new(1.0, egui::Color32::BLACK));
    }
    if let Some(i) = remove { pts.remove(i); changed = true; }
    if resp.double_clicked() && pts.len() < 12 {
        if let Some(ptr) = resp.interact_pointer_pos() { pts.push(from(ptr)); changed = true; }
    }
    if changed { pts.sort_by(|a, b| a[0].total_cmp(&b[0])); }
    changed
}
use crate::theme::{self, icon, prop_label, section};
use crate::timeline::find_clip;
use eframe::egui::{self, DragValue, Slider, Ui};

/// Clamp a clip's fields to valid values (min duration 1/fps, speed range, fades, picture, effects...).
pub fn sanitize(c: &mut Clip, fps: u32, source_dur: Option<f64>) {
    let min = 1.0 / fps.max(1) as f64;
    c.speed = if c.speed.is_finite() { c.speed.clamp(0.25, 4.0) } else { 1.0 };
    if c.reverse { c.speed_end = None; }
    if let Some(s) = &mut c.speed_end { *s = if s.is_finite() { s.clamp(0.25, 4.0) } else { c.speed }; }
    if let Some(m) = &mut c.mask {
        m.cx = m.cx.clamp(-0.5, 1.5); m.cy = m.cy.clamp(-0.5, 1.5);
        m.w = m.w.clamp(0.01, 2.0); m.h = m.h.clamp(0.01, 2.0);
        m.feather = m.feather.clamp(0.0, 1.0); m.amount = m.amount.clamp(0.002, 0.2);
    }
    for k in &mut c.keys {
        k.scale = k.scale.clamp(0.01, 20.0); k.opacity = k.opacity.clamp(0.0, 1.0); k.volume = k.volume.clamp(0.0, 4.0);
        k.rotation = if k.rotation.is_finite() { k.rotation.clamp(-3600.0, 3600.0) } else { 0.0 };
    }
    c.start = c.start.max(0.0);
    c.input = c.input.max(0.0);
    if let Some(d) = source_dur { c.out = c.out.min(d); c.input = c.input.min((d - min).max(0.0)); }
    if c.out < c.input + min { c.out = c.input + min; }
    c.fade_in = c.fade_in.clamp(0.0, c.duration());
    c.fade_out = c.fade_out.clamp(0.0, c.duration());
    c.volume = c.volume.clamp(0.0, 4.0);
    c.bass = if c.bass.is_finite() { c.bass.clamp(-12.0, 12.0) } else { 0.0 };
    c.treble = if c.treble.is_finite() { c.treble.clamp(-12.0, 12.0) } else { 0.0 };
    c.opacity = c.opacity.clamp(0.0, 1.0);
    c.scale = c.scale.clamp(0.01, 20.0);
    c.rotation = if c.rotation.is_finite() { c.rotation.clamp(-360.0, 360.0) } else { 0.0 };
    let e = &mut c.effects;
    e.brightness = e.brightness.clamp(-1.0, 1.0);
    e.contrast = e.contrast.clamp(0.0, 2.0);
    e.saturation = e.saturation.clamp(0.0, 3.0);
    e.hue = e.hue.clamp(-180.0, 180.0);
    e.blur = e.blur.clamp(0.0, 40.0);
    e.vignette = e.vignette.clamp(0.0, 1.0);
    e.temperature = if e.temperature.is_finite() { e.temperature.clamp(-1.0, 1.0) } else { 0.0 };
    e.tint = if e.tint.is_finite() { e.tint.clamp(-1.0, 1.0) } else { 0.0 };
    e.gamma = if e.gamma.is_finite() { e.gamma.clamp(0.2, 3.0) } else { 1.0 };
    e.sharpen = if e.sharpen.is_finite() { e.sharpen.clamp(0.0, 1.5) } else { 0.0 };
    e.crop = e.crop.map(|v| if v.is_finite() { v.clamp(0.0, 0.45) } else { 0.0 });
    if let Some(k) = &mut e.key {
        k.similarity = if k.similarity.is_finite() { k.similarity.clamp(0.01, 0.6) } else { 0.15 };
        k.blend = if k.blend.is_finite() { k.blend.clamp(0.0, 0.5) } else { 0.08 };
    }
    // Stills (images, titles, shapes) have no direction.
    if source_dur.is_none() { c.reverse = false; }
    if let Some(m) = &mut c.motion { m.end_scale = m.end_scale.clamp(0.01, 20.0); }
    let dur = c.duration();
    if let Some(t) = &mut c.transition { t.duration = t.duration.clamp(0.04_f64.min(dur), dur.max(0.04)); }
    if let Some(t) = &mut c.title { t.size = t.size.clamp(4.0, 1000.0); t.outline = t.outline.clamp(0.0, 50.0); }
    if let Some(s) = &mut c.shape { s.w = s.w.clamp(4.0, 8000.0); s.h = s.h.clamp(4.0, 8000.0); s.stroke = s.stroke.clamp(0.0, 200.0); }
}

/// Quick placements of a picture in the frame.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Placement { Fit, Fill, TopLeft, TopRight, BottomLeft, BottomRight }

impl Placement {
    pub const ALL: [Placement; 6] = [Placement::Fit, Placement::Fill, Placement::TopLeft, Placement::TopRight, Placement::BottomLeft, Placement::BottomRight];
    pub fn label(self) -> &'static str {
        match self { Placement::Fit => crate::i18n::t("Ajuster", "Fit"), Placement::Fill => crate::i18n::t("Remplir", "Fill"), Placement::TopLeft => "↖", Placement::TopRight => "↗", Placement::BottomLeft => "↙", Placement::BottomRight => "↘" }
    }
    pub fn hint(self) -> &'static str {
        match self {
            Placement::Fit => crate::i18n::t("Image entière, centrée (bandes si le format diffère)", "Whole picture, centred (bars if the format differs)"),
            Placement::Fill => crate::i18n::t("Remplit tout le cadre, quitte à rogner les bords", "Fills the whole frame, cropping the edges if needed"),
            Placement::TopLeft => crate::i18n::t("Incrustation en haut à gauche", "Picture-in-picture top left"),
            Placement::TopRight => crate::i18n::t("Incrustation en haut à droite", "Picture-in-picture top right"),
            Placement::BottomLeft => crate::i18n::t("Incrustation en bas à gauche", "Picture-in-picture bottom left"),
            Placement::BottomRight => crate::i18n::t("Incrustation en bas à droite", "Picture-in-picture bottom right"),
        }
    }
    /// (scale, x, y) of a `sw` x `sh` picture in a `pw` x `ph` project. Corners keep a small scale
    /// (35 % unless the picture is already at most 60 %) with a margin of 4 % of the height.
    pub fn apply(self, pw: f32, ph: f32, sw: f32, sh: f32, scale: f32) -> (f32, f32, f32) {
        let (kx, ky) = (pw / sw.max(1.0), ph / sh.max(1.0));
        let fit = kx.min(ky);
        let corner = |dx: f32, dy: f32| {
            let s = if scale > 0.0 && scale <= 0.6 { scale } else { 0.35 };
            let (w, h, m) = (sw * fit * s, sh * fit * s, ph * 0.04);
            (s, dx * (pw / 2.0 - w / 2.0 - m), dy * (ph / 2.0 - h / 2.0 - m))
        };
        match self {
            Placement::Fit => (1.0, 0.0, 0.0),
            Placement::Fill => (kx.max(ky) / fit, 0.0, 0.0),
            Placement::TopLeft => corner(-1.0, -1.0),
            Placement::TopRight => corner(1.0, -1.0),
            Placement::BottomLeft => corner(-1.0, 1.0),
            Placement::BottomRight => corner(1.0, 1.0),
        }
    }
}

/// A value typed in a number box: decimal comma or point, spaces and unit ignored before and after
/// ("12,5 %" gives 12.5, "+3 dB" gives 3, "×2" gives 2).
fn parse_num(s: &str) -> Option<f64> {
    let t: String = s.chars().filter(|c| !c.is_whitespace()).map(|c| match c { ',' => '.', '−' => '-', c => c }).collect();
    let numeric = |c: char| c.is_ascii_digit() || matches!(c, '.' | '-' | '+');
    let t = &t[t.find(numeric).unwrap_or(t.len())..];
    t[..t.find(|c| !numeric(c)).unwrap_or(t.len())].parse().ok()
}

/// egui's number text with a decimal comma ("-0" shows as "0").
fn comma(v: f64, decimals: std::ops::RangeInclusive<usize>) -> String {
    let s = egui::emath::format_with_decimals_in_range(v, decimals);
    let s = match s.strip_prefix('-') { Some(r) if r.bytes().all(|b| b == b'0' || b == b'.') => r.to_string(), _ => s };
    s.replace('.', ",")
}

/// Number boxes in French: decimal comma on display; typing takes a comma or a point, with or without the unit.
trait French: Sized {
    fn fr(self) -> Self;
    /// A 0..1 value shown and typed as a percentage.
    fn percent(self) -> Self;
}
impl French for Slider<'_> {
    fn fr(self) -> Self { self.custom_formatter(comma).custom_parser(parse_num) }
    fn percent(self) -> Self { self.custom_formatter(|v, _| format!("{:.0} %", v * 100.0)).custom_parser(|s| parse_num(s).map(|v| v / 100.0)) }
}
impl French for DragValue<'_> {
    fn fr(self) -> Self { self.custom_formatter(comma).custom_parser(parse_num) }
    fn percent(self) -> Self { self.custom_formatter(|v, _| format!("{:.0} %", v * 100.0)).custom_parser(|s| parse_num(s).map(|v| v / 100.0)) }
}

fn ease_label(e: Ease) -> &'static str {
    match e { Ease::Linear => crate::i18n::t("Linéaire", "Linear"), Ease::In => crate::i18n::t("Accélération", "Ease in"), Ease::Out => crate::i18n::t("Décélération", "Ease out"), Ease::InOut => crate::i18n::t("Douce", "Smooth") }
}

fn row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> bool) -> bool {
    ui.horizontal(|ui| { prop_label(ui, label); add(ui) }).inner
}

/// Width of a drop-down list in a property row: at most 150 px, never past the panel's edge
/// (the arrow comes on top of this width).
fn combo_width(ui: &Ui) -> f32 {
    (ui.available_width() - 24.0).clamp(60.0, 150.0)
}

/// Side-by-side choice buttons, or a drop-down list when they do not fit: too-wide buttons pushed
/// the whole inspector past the panel's left edge. Returns true when the value changed.
fn choice<T: PartialEq + Copy>(ui: &mut Ui, id: &str, value: &mut T, items: &[(T, &str)]) -> bool {
    if theme::segmented_width(ui, items) <= ui.available_width() { return theme::segmented(ui, id, value, items); }
    let mut ch = false;
    let cur = items.iter().find(|i| i.0 == *value).map_or("", |i| i.1);
    egui::ComboBox::from_id_salt((id, "list")).selected_text(cur).width(combo_width(ui)).truncate().show_ui(ui, |ui| {
        for &(k, l) in items { ch |= ui.selectable_value(value, k, l).changed(); }
    });
    ch
}

fn color_row(ui: &mut Ui, label: &str, c: &mut [u8; 4]) -> bool {
    row(ui, label, |ui| ui.color_edit_button_srgba_unmultiplied(c).changed())
}

/// Returns true if the project changed. `detect_key` is set when the user asks to read the key colour
/// of the selected clip from its picture (the app decodes the frame on a worker). `scroll`: scroll the
/// properties to this offset (screenshot mode, to show the lower sections).
pub fn show(ui: &mut Ui, p: &mut Project, selected: Option<u64>, x: &mut Extra, scroll: Option<f32>) -> bool {
    ui.label(egui::RichText::new(crate::i18n::t("Inspecteur", "Inspector")).font(theme::semibold(15.0)).color(theme::TEXT));
    ui.add_space(theme::S1);
    let Some((ti, ci)) = selected.and_then(|id| find_clip(p, id)) else {
        ui.add_space(40.0);
        ui.vertical_centered(|ui| {
            ui.label(egui::RichText::new(icon::SETTINGS).font(theme::icon_font(28.0)).color(theme::TEXT_FAINT));
            ui.add_space(6.0);
            ui.label(egui::RichText::new(crate::i18n::t("Aucun clip sélectionné", "No clip selected")).color(theme::TEXT_DIM));
            ui.label(egui::RichText::new(crate::i18n::t("Cliquez sur un clip de la timeline\npour régler ses propriétés.", "Click a clip on the timeline\nto adjust its properties.")).small().color(theme::TEXT_FAINT));
        });
        return false;
    };
    let fps = p.fps;
    let (pw, ph) = (p.width as f32, p.height as f32);
    let media = p.tracks[ti].clips[ci].media_id.and_then(|id| p.media(id)).cloned();
    let before = p.tracks[ti].clips[ci].clone();
    let locked = p.tracks[ti].locked;
    let mut c = before.clone();
    let is_title = c.title.is_some();
    let is_shape = c.shape.is_some();
    let kind = media.as_ref().map(|m| m.kind);
    let still = is_title || is_shape || kind == Some(MediaType::Image);
    let video_track = p.tracks[ti].kind == TrackKind::Video;
    let visual = video_track && (is_title || is_shape || kind != Some(MediaType::Audio));
    let audible = !is_title && !is_shape && kind != Some(MediaType::Image) && media.as_ref().is_none_or(|m| m.has_audio || m.kind == MediaType::Audio);
    // Next clip on the track that starts exactly at this clip's end (a transition can live there).
    let next_len = p.tracks[ti].clips.iter().find(|b| b.id != c.id && (b.start - c.end()).abs() < 1e-3).map(|b| b.duration());
    let is_video = kind == Some(MediaType::Video);
    let tl = (x.playhead - c.start).clamp(0.0, c.duration());
    let key_eps = 0.5 / fps.max(1) as f64;
    let mut action = None;

    let (name, ic) = if is_title { (crate::i18n::t("Titre", "Title").to_string(), icon::TEXT) } else if let Some(s) = &c.shape { (format!("Annotation · {}", s.kind.label()), icon::SHAPES) }
        else { (media.as_ref().map_or(crate::i18n::t("Média manquant", "Missing media").into(), |m| m.name.clone()), match kind { Some(MediaType::Audio) => icon::MUSIC, Some(MediaType::Image) => icon::PHOTO, _ => icon::VIDEO }) };
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(ic).font(theme::icon_font(16.0)).color(theme::ACCENT));
            ui.add(egui::Label::new(egui::RichText::new(&name).font(theme::semibold(13.5))).truncate());
        });
        ui.label(egui::RichText::new(if crate::i18n::english() { format!("Track {} · {} s", p.tracks[ti].name, comma(c.duration(), 0..=2)) } else { format!("Piste {} · {} s", p.tracks[ti].name, comma(c.duration(), 0..=2)) }).small().color(theme::TEXT_DIM));
    });
    if locked {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(icon::LOCK).font(theme::icon_font(13.0)).color(theme::TEXT_DIM));
            ui.label(egui::RichText::new(crate::i18n::t("Piste verrouillée : déverrouillez-la pour modifier.", "Locked track: unlock it to edit.")).small().color(theme::TEXT_DIM));
        });
    }
    ui.add_space(theme::S1);
    let mut timing = false;
    let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
    if let Some(y) = scroll { area = area.vertical_scroll_offset(y); }
    area.show(ui, |ui| {
        ui.add_enabled_ui(!locked, |ui| {
            // 96 label column, 90 value box, 14 section margins.
            ui.spacing_mut().slider_width = (ui.available_width() - 96.0 - 90.0 - 14.0).clamp(50.0, 200.0);
            ui.set_max_width(ui.available_width());
            section(ui, "sec_time", icon::FLAG, crate::i18n::t("Temps", "Time"), true, |ui| {
                timing |= row(ui, crate::i18n::t("Début", "Start"), |ui| ui.add(DragValue::new(&mut c.start).speed(0.05).range(0.0..=1e6).max_decimals(3).fr().suffix(" s")).changed());
                if still {
                    let mut d = c.out - c.input;
                    if row(ui, crate::i18n::t("Durée", "Duration"), |ui| ui.add(DragValue::new(&mut d).speed(0.05).range(1.0 / fps as f64..=1e5).max_decimals(3).fr().suffix(" s")).changed()) { c.out = c.input + d; timing = true; }
                } else {
                    let sd = media.as_ref().map_or(1e6, |m| m.duration);
                    timing |= row(ui, crate::i18n::t("Entrée", "In"), |ui| ui.add(DragValue::new(&mut c.input).speed(0.02).range(0.0..=sd).max_decimals(3).fr().suffix(" s"))
                        .on_hover_text(crate::i18n::t("Point du média où le clip commence", "Point of the media where the clip starts")).changed());
                    timing |= row(ui, crate::i18n::t("Sortie", "Out"), |ui| ui.add(DragValue::new(&mut c.out).speed(0.02).range(0.0..=sd).max_decimals(3).fr().suffix(" s"))
                        .on_hover_text(crate::i18n::t("Point du média où le clip s’arrête", "Point of the media where the clip stops")).changed());
                    let lab = if c.speed_end.is_some() { crate::i18n::t("Vitesse début", "Start speed") } else { crate::i18n::t("Vitesse", "Speed") };
                    timing |= row(ui, lab, |ui| ui.add(Slider::new(&mut c.speed, 0.25..=4.0).logarithmic(true).max_decimals(3).fr().suffix("×")).changed());
                    if !c.reverse {
                        let mut ramp = c.speed_end.is_some();
                        if row(ui, crate::i18n::t("Rampe", "Ramp"), |ui| theme::pill_toggle(ui, &mut ramp, "").on_hover_text(crate::i18n::t("La vitesse change en douceur du début à la fin du clip", "The speed changes smoothly from the start to the end of the clip")).changed()) {
                            c.speed_end = ramp.then(|| if c.speed < 1.5 { (c.speed * 3.0).min(4.0) } else { (c.speed / 3.0).max(0.25) });
                            timing = true;
                        }
                        if let Some(se) = &mut c.speed_end {
                            timing |= row(ui, crate::i18n::t("Vitesse fin", "End speed"), |ui| ui.add(Slider::new(se, 0.25..=4.0).logarithmic(true).max_decimals(3).fr().suffix("×")).changed());
                        }
                    }
                    ui.horizontal_wrapped(|ui| {
                        prop_label(ui, crate::i18n::t("Ralenti", "Slow motion"));
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.spacing_mut().button_padding.x = 5.0;
                        for (v, l) in [(0.25, "×0,25"), (0.5, "×0,5"), (1.0, "×1"), (2.0, "×2")] {
                            if ui.small_button(l).on_hover_text(crate::i18n::t("Vitesse constante", "Constant speed")).clicked() { c.speed = v; c.speed_end = None; timing = true; }
                        }
                    });
                    row(ui, crate::i18n::t("Inverser", "Reverse"), |ui| theme::pill_toggle(ui, &mut c.reverse, "").on_hover_text(crate::i18n::t("Lecture à l’envers (Ctrl+R)", "Play backwards (Ctrl+R)")).changed());
                }
                row(ui, crate::i18n::t("Fondu entrée", "Fade in"), |ui| ui.add(DragValue::new(&mut c.fade_in).speed(0.02).range(0.0..=1e5).max_decimals(2).fr().suffix(" s")).changed());
                row(ui, crate::i18n::t("Fondu sortie", "Fade out"), |ui| ui.add(DragValue::new(&mut c.fade_out).speed(0.02).range(0.0..=1e5).max_decimals(2).fr().suffix(" s")).changed());
            });
            if video_track && (c.transition.is_some() || next_len.is_some()) {
                section(ui, "sec_tr", icon::TRANSITIONS, "Transition", c.transition.is_some(), |ui| {
                    if next_len.is_none() {
                        ui.label(egui::RichText::new(crate::i18n::t("Inactive : le clip suivant ne touche pas celui-ci.", "Inactive: the next clip does not touch this one.")).small().color(theme::warn()));
                    }
                    let max = c.duration().min(next_len.unwrap_or(f64::MAX)).max(0.05);
                    match &mut c.transition {
                        None => {
                            if theme::button(ui, Some(icon::ADD), crate::i18n::t("Ajouter une transition", "Add a transition"), false, true).clicked() {
                                c.transition = Some(Transition { kind: TransitionKind::Fade, duration: 1.0f64.min(max) });
                            }
                        }
                        Some(t) => {
                            row(ui, "Type", |ui| {
                                let mut ch = false;
                                egui::ComboBox::from_id_salt("insp_tr_kind").selected_text(t.kind.label()).width(combo_width(ui)).truncate().height(420.0).show_ui(ui, |ui| {
                                    for g in TransitionGroup::ALL {
                                        ui.label(egui::RichText::new(g.label()).small().strong().color(theme::ACCENT));
                                        for k in TransitionKind::ALL.into_iter().filter(|k| k.group() == g) {
                                            ch |= ui.selectable_value(&mut t.kind, k, k.label()).changed();
                                        }
                                        ui.add_space(2.0);
                                    }
                                });
                                ch
                            });
                            row(ui, crate::i18n::t("Durée", "Duration"), |ui| ui.add(Slider::new(&mut t.duration, 0.05..=max).max_decimals(2).fr().suffix(" s")).changed());
                            let mut rm = false;
                            if theme::button(ui, Some(icon::DELETE), crate::i18n::t("Retirer la transition", "Remove the transition"), false, true).clicked() { rm = true; }
                            if rm { c.transition = None; }
                        }
                    }
                });
            }
            if visual {
                section(ui, "sec_img", icon::PHOTO, crate::i18n::t("Image", "Picture"), true, |ui| {
                    if let Some(m) = media.as_ref().filter(|m| m.width > 0 && m.height > 0) {
                        let (sw, sh) = (m.width as f32, m.height as f32);
                        // Two rows: whole frame, then the four corners (picture in picture).
                        for (label, set) in [(crate::i18n::t("Cadre", "Frame"), &Placement::ALL[..2]), (crate::i18n::t("Incrustation", "Picture-in-picture"), &Placement::ALL[2..])] {
                            ui.horizontal_wrapped(|ui| {
                                prop_label(ui, label);
                                for &pl in set {
                                    if ui.small_button(pl.label()).on_hover_text(pl.hint()).clicked() {
                                        (c.scale, c.x, c.y) = pl.apply(pw, ph, sw, sh, c.scale);
                                        c.rotation = 0.0;
                                    }
                                }
                            });
                        }
                    }
                    row(ui, crate::i18n::t("Échelle", "Scale"), |ui| ui.add(Slider::new(&mut c.scale, 0.05..=5.0).clamping(egui::SliderClamping::Edits).logarithmic(true).max_decimals(2).fr().suffix("×")).changed());
                    row(ui, "Position X", |ui| ui.add(DragValue::new(&mut c.x).speed(1.0).max_decimals(1).fr().suffix(" px")).changed());
                    row(ui, "Position Y", |ui| ui.add(DragValue::new(&mut c.y).speed(1.0).max_decimals(1).fr().suffix(" px")).changed());
                    row(ui, "Rotation", |ui| ui.add(Slider::new(&mut c.rotation, -180.0..=180.0).clamping(egui::SliderClamping::Edits).max_decimals(1).fr().suffix("°")).changed());
                    row(ui, crate::i18n::t("Opacité", "Opacity"), |ui| ui.add(Slider::new(&mut c.opacity, 0.0..=1.0).step_by(0.01).percent()).changed());
                    row(ui, crate::i18n::t("Fusion", "Blend"), |ui| {
                        let mut ch = false;
                        egui::ComboBox::from_id_salt("insp_blend").selected_text(c.blend.label()).width(combo_width(ui)).truncate().show_ui(ui, |ui| {
                            for b in BlendMode::ALL { ch |= ui.selectable_value(&mut c.blend, b, b.label()).changed(); }
                        });
                        ch
                    });
                    if theme::button(ui, Some(icon::UNDO), crate::i18n::t("Réinitialiser", "Reset"), false, true).clicked() { c.scale = 1.0; c.x = 0.0; c.y = 0.0; c.rotation = 0.0; c.opacity = 1.0; c.blend = BlendMode::Normal; }
                    if is_video {
                        ui.horizontal_wrapped(|ui| {
                            if ui.small_button(crate::i18n::t("Stabiliser l’image", "Stabilize the picture")).on_hover_text(crate::i18n::t("Corrige les tremblements de la caméra (crée une copie stabilisée de la vidéo)", "Fixes camera shake (makes a stabilized copy of the video)")).clicked() { action = Some(Action::Stabilize(c.id)); }
                            if let Some(m) = &media {
                                if crate::media::proxy_of(m).is_some() {
                                    ui.label(egui::RichText::new(crate::i18n::t("Proxy actif", "Proxy on")).small().color(theme::TEXT_DIM)).on_hover_text(crate::i18n::t("L’aperçu lit une copie légère ; l’export utilise l’original", "The preview plays a light copy; the export uses the original"));
                                } else if ui.small_button(crate::i18n::t("Créer un proxy", "Make a proxy")).on_hover_text(crate::i18n::t("Copie légère pour un aperçu fluide ; l’export utilise toujours l’original", "Light copy for a smooth preview; the export always uses the original")).clicked() {
                                    action = Some(Action::Proxy(m.id));
                                }
                            }
                        });
                    }
                });
                section(ui, "sec_keys", icon::FLAG, "Animation", !c.keys.is_empty(), |ui| {
                    let near = c.key_near(tl, key_eps);
                    if c.keys.is_empty() {
                        ui.label(egui::RichText::new(crate::i18n::t("Ajoutez une image clé, déplacez la tête de lecture puis changez la position, l’échelle, la rotation, l’opacité ou le volume : une nouvelle image clé s’ajoute toute seule.", "Add a keyframe, move the playhead, then change the position, scale, rotation, opacity or volume: a new keyframe is added by itself.")).small().color(theme::TEXT_DIM));
                    } else {
                        ui.label(egui::RichText::new(if crate::i18n::english() { format!("{} keyframe(s) · playhead {} s from the clip start", c.keys.len(), comma(tl, 0..=2)) } else { format!("{} image(s) clé(s) · tête de lecture à {} s du début du clip", c.keys.len(), comma(tl, 0..=2)) }).small().color(theme::TEXT_DIM));
                    }
                    ui.horizontal_wrapped(|ui| {
                        let prev = c.keys.iter().rev().find(|k| k.t < tl - key_eps).map(|k| k.t);
                        let next = c.keys.iter().find(|k| k.t > tl + key_eps).map(|k| k.t);
                        if ui.add_enabled(prev.is_some(), egui::Button::new("◀").small()).on_hover_text(crate::i18n::t("Image clé précédente", "Previous keyframe")).clicked() { action = prev.map(|t| Action::Seek(c.start + t)); }
                        match near {
                            None => if ui.small_button(crate::i18n::t("Ajouter une image clé", "Add a keyframe")).clicked() { let q = c.base_pose(); c.set_key(tl, q, key_eps); },
                            Some(i) => if ui.small_button(crate::i18n::t("Supprimer cette image clé", "Delete this keyframe")).clicked() { c.keys.remove(i); },
                        }
                        if ui.add_enabled(next.is_some(), egui::Button::new("▶").small()).on_hover_text(crate::i18n::t("Image clé suivante", "Next keyframe")).clicked() { action = next.map(|t| Action::Seek(c.start + t)); }
                    });
                    if let Some(i) = c.key_near(tl, key_eps) {
                        if i + 1 < c.keys.len() {
                            row(ui, crate::i18n::t("Courbe", "Curve"), |ui| {
                                let mut ch = false;
                                let k = &mut c.keys[i];
                                egui::ComboBox::from_id_salt("insp_key_ease").selected_text(ease_label(k.ease)).show_ui(ui, |ui| {
                                    for e in [Ease::Linear, Ease::In, Ease::Out, Ease::InOut] { ch |= ui.selectable_value(&mut k.ease, e, ease_label(e)).changed(); }
                                });
                                ch
                            });
                        }
                    }
                    if !c.keys.is_empty() && theme::button(ui, Some(icon::DELETE), crate::i18n::t("Retirer l’animation", "Remove the animation"), false, true).clicked() {
                        let q = c.pose_at(c.start + tl);
                        c.keys.clear();
                        (c.scale, c.x, c.y, c.rotation, c.opacity, c.volume) = (q.scale, q.x, q.y, q.rotation, q.opacity, q.volume);
                    }
                });
                section(ui, "sec_motion", icon::ZOOM_IN, crate::i18n::t("Mouvement", "Motion"), c.motion.is_some(), |ui| {
                    if !c.keys.is_empty() { ui.label(egui::RichText::new(crate::i18n::t("Les images clés remplacent ce mouvement.", "Keyframes replace this motion.")).small().color(theme::warn())); }
                    let mut on = c.motion.is_some();
                    if theme::pill_toggle(ui, &mut on, crate::i18n::t("Zoom / panoramique", "Zoom / pan")).changed() {
                        c.motion = on.then_some(Motion { end_scale: c.scale * 1.3, end_x: c.x, end_y: c.y, ease: Ease::InOut });
                    }
                    if let Some(m) = &mut c.motion {
                        ui.label(egui::RichText::new(crate::i18n::t("Du réglage « Image » au début, vers ces valeurs à la fin :", "From the « Picture » settings at the start, to these values at the end:")).small().color(theme::TEXT_DIM));
                        row(ui, crate::i18n::t("Échelle finale", "End scale"), |ui| ui.add(Slider::new(&mut m.end_scale, 0.05..=5.0).logarithmic(true).max_decimals(2).fr().suffix("×")).changed());
                        row(ui, crate::i18n::t("X final", "End X"), |ui| ui.add(DragValue::new(&mut m.end_x).speed(1.0).max_decimals(1).fr().suffix(" px")).changed());
                        row(ui, crate::i18n::t("Y final", "End Y"), |ui| ui.add(DragValue::new(&mut m.end_y).speed(1.0).max_decimals(1).fr().suffix(" px")).changed());
                        row(ui, crate::i18n::t("Courbe", "Curve"), |ui| {
                            let mut ch = false;
                            egui::ComboBox::from_id_salt("insp_ease").selected_text(ease_label(m.ease)).show_ui(ui, |ui| {
                                for e in [Ease::Linear, Ease::In, Ease::Out, Ease::InOut] { ch |= ui.selectable_value(&mut m.ease, e, ease_label(e)).changed(); }
                            });
                            ch
                        });
                    }
                    if c.motion.is_some() && theme::button(ui, Some(icon::FLAG), crate::i18n::t("Utiliser la position actuelle comme fin", "Use the current position as the end"), false, true).clicked() {
                        let (s, x, y) = (c.scale, c.x, c.y);
                        if let Some(m) = &mut c.motion { m.end_scale = s; m.end_x = x; m.end_y = y; }
                    }
                });
                if !is_shape && !is_title {
                    let cropped = c.effects.cropped();
                    section(ui, "sec_crop", icon::CROP, crate::i18n::t("Rognage", "Crop"), cropped, |ui| {
                        ui.label(egui::RichText::new(crate::i18n::t("Les bords rognés deviennent transparents : la piste du dessous apparaît.", "Cropped edges turn transparent: the track below shows through.")).small().color(theme::TEXT_DIM));
                        for (i, label) in [(0, crate::i18n::t("Gauche", "Left")), (2, crate::i18n::t("Droite", "Right")), (1, crate::i18n::t("Haut", "Top")), (3, crate::i18n::t("Bas", "Bottom"))] {
                            row(ui, label, |ui| ui.add(Slider::new(&mut c.effects.crop[i], 0.0..=0.45).step_by(0.01).percent()).changed());
                        }
                        if theme::button(ui, Some(icon::UNDO), crate::i18n::t("Retirer le rognage", "Remove the crop"), false, cropped).clicked() { c.effects.crop = [0.0; 4]; }
                    });
                    section(ui, "sec_mask", icon::CROP, crate::i18n::t("Masque", "Mask"), c.mask.is_some(), |ui| {
                        let mut on = c.mask.is_some();
                        if theme::pill_toggle(ui, &mut on, crate::i18n::t("Masque", "Mask")).on_hover_text(crate::i18n::t("Garde, floute ou pixelise une zone de l’image", "Keeps, blurs or pixelates an area of the picture")).changed() {
                            c.mask = on.then(Mask::default);
                        }
                        if let Some(m) = &mut c.mask {
                            row(ui, crate::i18n::t("Effet", "Effect"), |ui| {
                                let mut ch = false;
                                egui::ComboBox::from_id_salt("insp_mask_mode").selected_text(m.mode.label()).width(combo_width(ui)).truncate().show_ui(ui, |ui| {
                                    for k in MaskMode::ALL { ch |= ui.selectable_value(&mut m.mode, k, k.label()).changed(); }
                                });
                                ch
                            });
                            row(ui, crate::i18n::t("Forme", "Shape"), |ui| choice(ui, "insp_mask_kind", &mut m.kind, &[(MaskKind::Ellipse, "Ellipse"), (MaskKind::Rectangle, "Rectangle")]));
                            let tracked = !m.track.is_empty();
                            if !tracked {
                                row(ui, "Centre X", |ui| ui.add(Slider::new(&mut m.cx, 0.0..=1.0).step_by(0.005).percent()).changed());
                                row(ui, "Centre Y", |ui| ui.add(Slider::new(&mut m.cy, 0.0..=1.0).step_by(0.005).percent()).changed());
                            }
                            row(ui, crate::i18n::t("Largeur", "Width"), |ui| ui.add(Slider::new(&mut m.w, 0.02..=1.5).step_by(0.005).percent()).changed());
                            row(ui, crate::i18n::t("Hauteur", "Height"), |ui| ui.add(Slider::new(&mut m.h, 0.02..=1.5).step_by(0.005).percent()).changed());
                            row(ui, crate::i18n::t("Adoucir", "Soften"), |ui| ui.add(Slider::new(&mut m.feather, 0.0..=1.0).step_by(0.01).percent()).changed());
                            if m.mode != MaskMode::Keep {
                                row(ui, crate::i18n::t("Intensité", "Strength"), |ui| ui.add(Slider::new(&mut m.amount, 0.005..=0.1).logarithmic(true).step_by(0.001).percent()).changed());
                            }
                            row(ui, crate::i18n::t("Inverser", "Reverse"), |ui| theme::pill_toggle(ui, &mut m.invert, "").on_hover_text(crate::i18n::t("L’effet s’applique hors de la zone", "The effect applies outside the area")).changed());
                            ui.horizontal_wrapped(|ui| {
                                if ui.small_button(if tracked { crate::i18n::t("Refaire le suivi", "Track again") } else { crate::i18n::t("Suivre l’objet", "Track the object") })
                                    .on_hover_text(crate::i18n::t("Place la zone sur l’objet à la tête de lecture : le masque le suit dans tout le clip", "Put the area on the object at the playhead: the mask follows it through the whole clip")).clicked() { action = Some(Action::TrackMask(c.id)); }
                                if tracked && ui.small_button(crate::i18n::t("Effacer le suivi", "Clear the tracking")).clicked() {
                                    let (cx, cy) = m.centre(tl);
                                    m.track.clear();
                                    (m.cx, m.cy) = (cx, cy);
                                }
                            });
                            if tracked { ui.label(egui::RichText::new(if crate::i18n::english() { format!("Tracking: {} positions", m.track.len()) } else { format!("Suivi : {} positions", m.track.len()) }).small().color(theme::TEXT_DIM)); }
                        }
                    });
                    let keyed = c.effects.keyed();
                    section(ui, "sec_key", icon::EYEDROPPER, crate::i18n::t("Fond vert", "Green screen"), keyed, |ui| {
                        ui.label(egui::RichText::new(crate::i18n::t("Fond vert ou bleu : sa couleur devient transparente, la piste du dessous apparaît.", "Green or blue screen: its colour turns transparent, the track below shows through.")).small().color(theme::TEXT_DIM));
                        let mut on = keyed;
                        if theme::pill_toggle(ui, &mut on, crate::i18n::t("Retirer le fond", "Remove the background")).changed() {
                            c.effects.key = on.then(ChromaKey::default);
                            // The real screen colour is read from the picture right away.
                            x.detect_key |= on;
                        }
                        if let Some(k) = &mut c.effects.key {
                            row(ui, crate::i18n::t("Couleur", "Colour"), |ui| {
                                let mut ch = ui.color_edit_button_srgb(&mut k.color).on_hover_text(crate::i18n::t("Couleur du fond à retirer", "Background colour to remove")).changed();
                                for (rgb, label) in [(ChromaKey::GREEN, crate::i18n::t("Vert", "Green")), (ChromaKey::BLUE, crate::i18n::t("Bleu", "Blue"))] {
                                    if ui.small_button(label).on_hover_text(if crate::i18n::english() { format!("{} studio screen", label.to_lowercase()) } else { format!("Fond {} de studio", label.to_lowercase()) }).clicked() { k.color = rgb; ch = true; }
                                }
                                ch
                            });
                            if theme::button(ui, Some(icon::EYEDROPPER), crate::i18n::t("Détecter la couleur du fond", "Detect the background colour"), false, true)
                                .on_hover_text(crate::i18n::t("Prend la couleur la plus présente sur les bords de l’image, à la tête de lecture", "Takes the most common colour on the picture's edges, at the playhead")).clicked() { x.detect_key = true; }
                            row(ui, crate::i18n::t("Tolérance", "Tolerance"), |ui| ui.add(Slider::new(&mut k.similarity, 0.01..=0.6).step_by(0.01).percent())
                                .on_hover_text(crate::i18n::t("Plus haut : plus de nuances du fond disparaissent (trop haut : le sujet aussi)", "Higher: more shades of the background disappear (too high: the subject too)")).changed());
                            row(ui, crate::i18n::t("Douceur", "Softness"), |ui| ui.add(Slider::new(&mut k.blend, 0.0..=0.5).step_by(0.01).percent())
                                .on_hover_text(crate::i18n::t("Bord progressif entre le sujet et le fond", "Gradual edge between the subject and the background")).changed());
                            if k.screen().is_some() {
                                row(ui, crate::i18n::t("Reflets", "Spill"), |ui| theme::pill_toggle(ui, &mut k.despill, "").on_hover_text(crate::i18n::t("Retire la lueur verte (ou bleue) renvoyée par le fond sur le sujet", "Removes the green (or blue) glow the background casts on the subject")).changed());
                            }
                            // The toggle above turns the key off; this only brings the sliders back.
                            let defaults = ChromaKey { color: k.color, ..ChromaKey::default() };
                            if theme::button(ui, Some(icon::UNDO), crate::i18n::t("Réglages par défaut", "Default settings"), false, *k != defaults)
                                .on_hover_text(crate::i18n::t("Tolérance, douceur et reflets d’origine ; la couleur du fond reste", "Original tolerance, softness and spill; the background colour stays")).clicked() { *k = defaults; }
                        }
                    });
                    let e0 = c.effects;
                    let colour_set = e0.brightness != 0.0 || e0.contrast != 1.0 || e0.saturation != 1.0 || e0.hue != 0.0 || e0.temperature != 0.0 || e0.tint != 0.0 || e0.gamma != 1.0;
                    section(ui, "sec_color", icon::EFFECTS, crate::i18n::t("Couleur", "Colour"), colour_set, |ui| {
                        let e = &mut c.effects;
                        row(ui, crate::i18n::t("Température", "Temperature"), |ui| ui.add(Slider::new(&mut e.temperature, -1.0..=1.0).max_decimals(2).fr()).on_hover_text(crate::i18n::t("Froid (bleu) à chaud (orangé)", "Cold (blue) to warm (orange)")).changed());
                        row(ui, crate::i18n::t("Nuance", "Tint"), |ui| ui.add(Slider::new(&mut e.tint, -1.0..=1.0).max_decimals(2).fr()).on_hover_text(crate::i18n::t("Vert à magenta", "Green to magenta")).changed());
                        row(ui, crate::i18n::t("Luminosité", "Brightness"), |ui| ui.add(Slider::new(&mut e.brightness, -1.0..=1.0).max_decimals(2).fr()).changed());
                        row(ui, crate::i18n::t("Contraste", "Contrast"), |ui| ui.add(Slider::new(&mut e.contrast, 0.0..=2.0).max_decimals(2).fr()).changed());
                        row(ui, "Gamma", |ui| ui.add(Slider::new(&mut e.gamma, 0.2..=3.0).logarithmic(true).max_decimals(2).fr()).on_hover_text(crate::i18n::t("Éclaircit ou assombrit les tons moyens", "Brightens or darkens the midtones")).changed());
                        row(ui, "Saturation", |ui| ui.add(Slider::new(&mut e.saturation, 0.0..=3.0).max_decimals(2).fr()).changed());
                        row(ui, crate::i18n::t("Teinte", "Hue"), |ui| ui.add(Slider::new(&mut e.hue, -180.0..=180.0).max_decimals(0).fr().suffix("°")).changed());
                        if theme::button(ui, Some(icon::UNDO), crate::i18n::t("Réinitialiser la couleur", "Reset the colour"), false, colour_set).clicked() {
                            e.brightness = 0.0; e.contrast = 1.0; e.saturation = 1.0; e.hue = 0.0; e.temperature = 0.0; e.tint = 0.0; e.gamma = 1.0;
                        }
                    });
                    section(ui, "sec_grade", icon::EFFECTS, crate::i18n::t("Étalonnage", "Grading"), c.lut.is_some() || c.curves.is_some(), |ui| {
                        row(ui, "LUT", |ui| {
                            let mut ch = false;
                            match &c.lut {
                                Some(l) => {
                                    let name = l.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                                    let col = if l.is_file() { theme::TEXT } else { theme::warn() };
                                    // The name shortens to leave room for « Retirer » on the same row.
                                    let room = (ui.available_width() - 80.0).max(30.0);
                                    ui.scope(|ui| { ui.set_max_width(room); ui.add(egui::Label::new(egui::RichText::new(name).small().color(col)).truncate()) }).inner.on_hover_text(l.display().to_string());
                                    if ui.small_button(crate::i18n::t("Retirer", "Remove")).clicked() { c.lut = None; ch = true; }
                                }
                                None => if ui.small_button(crate::i18n::t("Choisir un .cube", "Choose a .cube")).clicked() { action = Some(Action::PickLut(c.id)); },
                            }
                            ch
                        });
                        let mut on = c.curves.is_some();
                        if theme::pill_toggle(ui, &mut on, crate::i18n::t("Courbes", "Curves")).changed() {
                            c.curves = on.then(|| Curves { master: vec![[0.0, 0.0], [1.0, 1.0]], r: vec![[0.0, 0.0], [1.0, 1.0]], g: vec![[0.0, 0.0], [1.0, 1.0]], b: vec![[0.0, 0.0], [1.0, 1.0]] });
                        }
                        if let Some(cv) = &mut c.curves {
                            let id = ui.id().with("curve_channel");
                            let mut ch: u8 = ui.data(|d| d.get_temp(id)).unwrap_or(0);
                            let items = [(0, crate::i18n::t("Lumière", "Light")), (1, crate::i18n::t("Rouge", "Red")), (2, crate::i18n::t("Vert", "Green")), (3, crate::i18n::t("Bleu", "Blue"))];
                            choice(ui, "insp_curve_ch", &mut ch, &items);
                            ui.data_mut(|d| d.insert_temp(id, ch));
                            let (pts, col) = match ch {
                                1 => (&mut cv.r, egui::Color32::from_rgb(240, 90, 90)),
                                2 => (&mut cv.g, egui::Color32::from_rgb(90, 220, 120)),
                                3 => (&mut cv.b, egui::Color32::from_rgb(100, 150, 255)),
                                _ => (&mut cv.master, egui::Color32::from_gray(230)),
                            };
                            curve_editor(ui, pts, col);
                            ui.label(egui::RichText::new(crate::i18n::t("Glisser : déplacer un point · double clic : ajouter · clic droit : retirer", "Drag: move a point · double click: add · right click: remove")).small().color(theme::TEXT_FAINT));
                            if theme::button(ui, Some(icon::UNDO), crate::i18n::t("Remettre droit", "Straighten"), false, !pts.iter().all(|p| (p[0] - p[1]).abs() < 1e-3)).clicked() { *pts = vec![[0.0, 0.0], [1.0, 1.0]]; }
                        }
                    });
                    section(ui, "sec_fx", icon::EFFECTS, crate::i18n::t("Effets", "Effects"), !c.effects.look_neutral(), |ui| {
                        let e = &mut c.effects;
                        row(ui, crate::i18n::t("Flou", "Blur"), |ui| ui.add(Slider::new(&mut e.blur, 0.0..=40.0).max_decimals(1).fr().suffix(" px")).changed());
                        row(ui, crate::i18n::t("Netteté", "Sharpness"), |ui| ui.add(Slider::new(&mut e.sharpen, 0.0..=1.5).max_decimals(2).fr()).changed());
                        row(ui, crate::i18n::t("Vignettage", "Vignette"), |ui| ui.add(Slider::new(&mut e.vignette, 0.0..=1.0).max_decimals(2).fr()).changed());
                        ui.horizontal_wrapped(|ui| {
                            theme::pill_toggle(ui, &mut e.grayscale, crate::i18n::t("N&B", "B&W"));
                            theme::pill_toggle(ui, &mut e.sepia, crate::i18n::t("Sépia", "Sepia"));
                        });
                        ui.horizontal_wrapped(|ui| {
                            theme::pill_toggle(ui, &mut e.flip_h, crate::i18n::t("Miroir H", "Mirror H"));
                            theme::pill_toggle(ui, &mut e.flip_v, crate::i18n::t("Miroir V", "Mirror V"));
                        });
                        ui.add_space(4.0);
                        theme::caption(ui, crate::i18n::t("Préréglages", "Presets"));
                        ui.horizontal_wrapped(|ui| {
                            for pr in EffectPreset::ALL {
                                if pr == EffectPreset::Aucun { continue; }
                                if ui.small_button(pr.label()).clicked() { pr.apply(e); }
                            }
                        });
                        if theme::button(ui, Some(icon::UNDO), crate::i18n::t("Réinitialiser les effets", "Reset the effects"), false, !e.look_neutral()).clicked() { EffectPreset::Aucun.apply(e); }
                    });
                }
            }
            if audible {
                section(ui, "sec_audio", icon::VOLUME, "Audio", true, |ui| {
                    row(ui, "Volume", |ui| ui.add(Slider::new(&mut c.volume, 0.0..=4.0).step_by(0.05).percent()).changed());
                    row(ui, crate::i18n::t("Fondu entrée", "Fade in"), |ui| ui.add(DragValue::new(&mut c.fade_in).speed(0.02).range(0.0..=1e5).max_decimals(2).fr().suffix(" s")).changed());
                    row(ui, crate::i18n::t("Fondu sortie", "Fade out"), |ui| ui.add(DragValue::new(&mut c.fade_out).speed(0.02).range(0.0..=1e5).max_decimals(2).fr().suffix(" s")).changed());
                    row(ui, crate::i18n::t("Débruitage", "Noise reduction"), |ui| theme::pill_toggle(ui, &mut c.denoise, "").on_hover_text(crate::i18n::t("Réduit le souffle et les bruits de fond", "Reduces hiss and background noise")).changed());
                    row(ui, crate::i18n::t("Niveau égal", "Even level"), |ui| theme::pill_toggle(ui, &mut c.normalize, "").on_hover_text(crate::i18n::t("Égalise le volume : les passages faibles sont remontés", "Evens out the volume: quiet passages are raised")).changed());
                    let db = |v: f64, _| if v.abs() < 0.05 { "0 dB".to_string() } else { format!("{v:+.0} dB") };
                    row(ui, crate::i18n::t("Graves", "Bass"), |ui| ui.add(Slider::new(&mut c.bass, -12.0..=12.0).step_by(1.0).custom_formatter(db).custom_parser(parse_num))
                        .on_hover_text(crate::i18n::t("Sons graves : voix plus chaude (+) ou moins sourde (-)", "Low sounds: warmer voice (+) or less muffled (-)")).changed());
                    row(ui, crate::i18n::t("Aigus", "Treble"), |ui| ui.add(Slider::new(&mut c.treble, -12.0..=12.0).step_by(1.0).custom_formatter(db).custom_parser(parse_num))
                        .on_hover_text(crate::i18n::t("Sons aigus : voix plus claire (+) ou moins sifflante (-)", "High sounds: clearer voice (+) or less sibilant (-)")).changed());
                    // Presets wrap on their own line so the panel never grows wider than it is.
                    ui.add_space(2.0);
                    theme::caption(ui, crate::i18n::t("Préréglages", "Presets"));
                    ui.horizontal_wrapped(|ui| {
                        if ui.small_button(crate::i18n::t("Fondus 0,5 s", "0.5 s fades")).on_hover_text(crate::i18n::t("Fondu d’entrée et de sortie de 0,5 s", "0.5 s fade in and fade out")).clicked() { c.fade_in = 0.5; c.fade_out = 0.5; }
                        if ui.small_button(crate::i18n::t("Voix claire", "Clear voice")).on_hover_text(crate::i18n::t("Graves -3 dB, aigus +4 dB, niveau égal", "Bass -3 dB, treble +4 dB, even level")).clicked() { c.bass = -3.0; c.treble = 4.0; c.normalize = true; }
                        if ui.small_button(crate::i18n::t("Muet", "Mute")).clicked() { c.volume = 0.0; }
                        if ui.small_button(crate::i18n::t("Son d’origine", "Original sound")).on_hover_text(crate::i18n::t("Volume 100 %, graves et aigus à 0", "Volume 100 %, bass and treble at 0")).clicked() { c.volume = 1.0; c.bass = 0.0; c.treble = 0.0; }
                    });
                    if theme::button(ui, Some(icon::TEXT), crate::i18n::t("Sous-titres automatiques", "Automatic subtitles"), false, true)
                        .on_hover_text(crate::i18n::t("Reconnaît la voix du clip et ajoute ses sous-titres sur une piste vidéo", "Recognizes the clip's voice and adds its subtitles on a video track")).clicked() { action = Some(Action::AutoSubtitles(c.id)); }
                });
            }
            if let Some(t) = &mut c.title {
                section(ui, "sec_title", icon::TEXT, crate::i18n::t("Titre", "Title"), true, |ui| {
                    ui.add(egui::TextEdit::multiline(&mut t.content).desired_rows(3).desired_width(f32::INFINITY));
                    row(ui, crate::i18n::t("Taille", "Size"), |ui| ui.add(Slider::new(&mut t.size, 8.0..=400.0).logarithmic(true).max_decimals(0).fr().suffix(" px")).changed());
                    color_row(ui, crate::i18n::t("Couleur", "Colour"), &mut t.color);
                    row(ui, crate::i18n::t("Police", "Font"), |ui| {
                        let mut ch = false;
                        egui::ComboBox::from_id_salt("insp_font").selected_text(t.font.clone()).width(combo_width(ui)).truncate().show_ui(ui, |ui| {
                            for f in crate::title::FONTS { ch |= ui.selectable_value(&mut t.font, f.to_string(), f).changed(); }
                        });
                        ch
                    });
                    row(ui, "Style", |ui| {
                        let b = ui.toggle_value(&mut t.bold, egui::RichText::new(crate::i18n::t("  G  ", "  B  ")).strong()).on_hover_text(crate::i18n::t("Gras", "Bold"));
                        let i = ui.toggle_value(&mut t.italic, egui::RichText::new("  I  ").italics()).on_hover_text(crate::i18n::t("Italique", "Italic"));
                        b.changed() || i.changed()
                    });
                    if t.content.contains('\n') {
                        row(ui, crate::i18n::t("Alignement", "Alignment"), |ui| choice(ui, "insp_align", &mut t.align, &[(TextAlign::Left, crate::i18n::t("Gauche", "Left")), (TextAlign::Center, "Centre"), (TextAlign::Right, crate::i18n::t("Droite", "Right"))]));
                    }
                    row(ui, crate::i18n::t("Fond", "Background"), |ui| {
                        let mut on = t.background[3] > 0;
                        let mut ch = false;
                        if theme::pill_toggle(ui, &mut on, "").changed() { t.background = if on { [0, 0, 0, 160] } else { [0, 0, 0, 0] }; ch = true; }
                        if on { ch |= ui.color_edit_button_srgba_unmultiplied(&mut t.background).changed(); }
                        ch
                    });
                    row(ui, crate::i18n::t("Contour", "Outline"), |ui| ui.add(Slider::new(&mut t.outline, 0.0..=20.0).max_decimals(1).fr().suffix(" px")).changed());
                    if t.outline > 0.0 { color_row(ui, crate::i18n::t("Couleur contour", "Outline colour"), &mut t.outline_color); }
                    row(ui, crate::i18n::t("Ombre", "Shadow"), |ui| theme::pill_toggle(ui, &mut t.shadow, "").changed());
                    if t.background[3] > 0 || t.border[3] > 0 {
                        row(ui, crate::i18n::t("Coins arrondis", "Rounded corners"), |ui| ui.add(Slider::new(&mut t.radius, 0.0..=80.0).max_decimals(0).fr().suffix(" px")).changed());
                    }
                    row(ui, crate::i18n::t("Bordure", "Border"), |ui| {
                        let mut on = t.border[3] > 0 && t.border_width > 0.0;
                        let mut ch = false;
                        if theme::pill_toggle(ui, &mut on, "").changed() {
                            if on { t.border = [96, 205, 255, 255]; t.border_width = t.border_width.max(3.0); } else { t.border = [0; 4]; }
                            ch = true;
                        }
                        if on { ch |= ui.color_edit_button_srgba_unmultiplied(&mut t.border).changed(); }
                        ch
                    });
                    // On its own row: toggle, colour and width side by side were wider than a narrow panel.
                    if t.border[3] > 0 && t.border_width > 0.0 {
                        row(ui, crate::i18n::t("Épaisseur bordure", "Border width"), |ui| ui.add(DragValue::new(&mut t.border_width).speed(0.2).range(0.5..=30.0).max_decimals(1).fr().suffix(" px")).changed());
                    }
                    row(ui, crate::i18n::t("Étiquette", "Label"), |ui| ui.add(egui::TextEdit::singleline(&mut t.label).hint_text(crate::i18n::t("ex. VOUS", "e.g. YOU")).desired_width(140.0)).changed());
                    if !t.label.is_empty() { color_row(ui, crate::i18n::t("Couleur étiquette", "Label colour"), &mut t.label_color); }
                    row(ui, crate::i18n::t("Coches", "Check marks"), |ui| theme::pill_toggle(ui, &mut t.bullets, "").changed());
                    row(ui, crate::i18n::t("Halo", "Glow"), |ui| ui.add(Slider::new(&mut t.glow, 0.0..=1.0).max_decimals(2).fr()).changed());
                    row(ui, crate::i18n::t("Espacement", "Spacing"), |ui| ui.add(Slider::new(&mut t.spacing, 0.0..=60.0).max_decimals(0).fr().suffix(" px")).changed());
                    row(ui, crate::i18n::t("Apparition", "Entrance"), |ui| {
                        use crate::model::{AnimKind, TextAnim};
                        let mut kind = t.anim.map(|a| Some(a.kind)).unwrap_or(None);
                        let items = [(None, crate::i18n::t("Aucune", "None")), (Some(AnimKind::Typewriter), crate::i18n::t("Frappe", "Typing")), (Some(AnimKind::Letters), crate::i18n::t("Lettres", "Letters")), (Some(AnimKind::Lines), crate::i18n::t("Lignes", "Lines")), (Some(AnimKind::Counter), crate::i18n::t("Compteur", "Counter"))];
                        let ch = choice(ui, "insp_anim", &mut kind, &items);
                        if ch {
                            t.anim = kind.map(|k| TextAnim { kind: k, start: 0.2, duration: match k { AnimKind::Typewriter | AnimKind::Counter => 1.5, AnimKind::Letters => 0.05, AnimKind::Lines => 0.4 }, cursor: k == AnimKind::Typewriter, at: None });
                        }
                        ch
                    });
                    if let Some(a) = &mut t.anim {
                        row(ui, crate::i18n::t("Départ", "Start"), |ui| ui.add(DragValue::new(&mut a.start).speed(0.02).range(0.0..=60.0).max_decimals(2).suffix(" s")).changed());
                        let lab = match a.kind { crate::model::AnimKind::Typewriter => crate::i18n::t("Durée de frappe", "Typing duration"), crate::model::AnimKind::Counter => crate::i18n::t("Durée du comptage", "Counting duration"),
                            crate::model::AnimKind::Letters => crate::i18n::t("Écart entre lettres", "Gap between letters"), crate::model::AnimKind::Lines => crate::i18n::t("Écart entre lignes", "Gap between lines") };
                        row(ui, lab, |ui| ui.add(DragValue::new(&mut a.duration).speed(0.02).range(0.0..=60.0).max_decimals(2).suffix(" s")).changed());
                        if a.kind == crate::model::AnimKind::Typewriter { row(ui, crate::i18n::t("Curseur", "Cursor"), |ui| theme::pill_toggle(ui, &mut a.cursor, "").changed()); }
                    }
                });
            }
            if let Some(s) = &mut c.shape {
                section(ui, "sec_shape", icon::SHAPES, "Annotation", true, |ui| {
                    row(ui, crate::i18n::t("Forme", "Shape"), |ui| {
                        let mut ch = false;
                        egui::ComboBox::from_id_salt("insp_shape").selected_text(s.kind.label()).show_ui(ui, |ui| {
                            for k in ShapeKind::ALL { ch |= ui.selectable_value(&mut s.kind, k, k.label()).changed(); }
                        });
                        ch
                    });
                    row(ui, crate::i18n::t("Largeur", "Width"), |ui| ui.add(DragValue::new(&mut s.w).speed(2.0).range(4.0..=8000.0).max_decimals(0).fr().suffix(" px")).changed());
                    row(ui, crate::i18n::t("Hauteur", "Height"), |ui| ui.add(DragValue::new(&mut s.h).speed(2.0).range(4.0..=8000.0).max_decimals(0).fr().suffix(" px")).changed());
                    if s.kind != ShapeKind::Highlight {
                        row(ui, crate::i18n::t("Épaisseur", "Thickness"), |ui| ui.add(Slider::new(&mut s.stroke, 0.0..=60.0).max_decimals(0).fr().suffix(" px")).changed());
                        color_row(ui, crate::i18n::t("Trait", "Stroke"), &mut s.color);
                    }
                    color_row(ui, crate::i18n::t("Remplissage", "Fill"), &mut s.fill);
                });
            }
        });
    });
    if locked { return false; }
    x.action = action.or(x.action);
    let src = if still { None } else { media.as_ref().map(|m| m.duration) };
    sanitize(&mut c, fps, src);
    if timing {
        // Keep clips from overlapping: move to the nearest free spot (and say so).
        let s = p.free_start(ti, c.start, c.duration(), Some(c.id));
        if (s - c.start).abs() > 1e-6 { x.moved = true; }
        c.start = s;
    }
    let changed = serde_json::to_string(&c).ok() != serde_json::to_string(&before).ok();
    if changed {
        p.tracks[ti].clips[ci] = c;
        crate::timeline::sort_track(p, ti);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every clip kind, with every optional row shown, fits the narrowest inspector panel (260 px):
    /// a too-wide row pushed the whole panel past its left edge (0.2.0).
    #[test]
    fn fits_narrow_panel() {
        use crate::model::*;
        let mut p = Project::default();
        let media = |id, kind, name: &str| Media { id, name: name.into(), path: format!("C:/x/{name}").into(), kind, duration: 20.0, width: 1920, height: 1080, has_audio: kind != MediaType::Image };
        p.media = vec![media(1, MediaType::Video, "une vidéo au nom très long.mp4"), media(7, MediaType::Image, "image.png"), media(9, MediaType::Audio, "musique.mp3")];
        let mut v = Track::new("V1", TrackKind::Video);
        let mut a = Clip { id: 2, media_id: Some(1), out: 4.0, blend: BlendMode::Screen, mask: Some(Mask::default()), lut: Some("C:/x/une table de couleurs au nom long.cube".into()),
            curves: Some(Curves { master: vec![[0.0, 0.0], [1.0, 1.0]], r: vec![[0.0, 0.0], [1.0, 1.0]], g: vec![[0.0, 0.0], [1.0, 1.0]], b: vec![[0.0, 0.0], [1.0, 1.0]] }),
            motion: Some(Motion { end_scale: 1.2, end_x: 0.0, end_y: 0.0, ease: Ease::InOut }), transition: Some(Transition { kind: TransitionKind::FadeBlack, duration: 0.5 }), ..Default::default() };
        let q = a.base_pose();
        a.set_key(0.0, q, 0.01);
        a.set_key(2.0, q, 0.01);
        v.clips = vec![a, Clip { id: 3, media_id: Some(1), start: 4.0, out: 4.0, ..Default::default() }];
        let mut t = Track::new("V2", TrackKind::Video);
        let mut title = Title::new("Deux\nlignes");
        title.anim = Some(TextAnim { kind: AnimKind::Typewriter, start: 0.2, duration: 1.5, cursor: true, at: None });
        (title.background, title.border, title.border_width, title.outline, title.label) = ([0, 0, 0, 160], [255; 4], 3.0, 2.0, "VOUS".into());
        t.clips = vec![Clip { id: 4, out: 3.0, title: Some(title), ..Default::default() }, Clip { id: 5, start: 10.0, out: 3.0, shape: Some(Shape::new(ShapeKind::Arrow)), ..Default::default() }];
        let mut i = Track::new("V3", TrackKind::Video);
        i.clips = vec![Clip { id: 6, media_id: Some(7), out: 3.0, ..Default::default() }];
        let mut s = Track::new("A1", TrackKind::Audio);
        s.clips = vec![Clip { id: 8, media_id: Some(9), out: 3.0, ..Default::default() }];
        p.tracks = vec![t, i, v, s];
        for english in [false, true] {
            crate::i18n::with(english, || {
                for id in [2, 4, 5, 6, 8] {
                    let ctx = egui::Context::default();
                    crate::theme::setup(&ctx);
                    // The width the inspector panel leaves inside its 10 px margins.
                    let width = 260.0 - 20.0;
                    for frame in 0..4 {
                        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 4000.0))), ..Default::default() };
                        let _ = ctx.run_ui(input, |ui| {
                            show(ui, &mut p.clone(), Some(id), &mut Extra { playhead: 1.0, ..Default::default() }, None);
                            let used = ui.min_rect().width();
                            assert!(frame == 0 || used <= width + 0.5, "clip {id} (english {english}): {used} px used for {width} px");
                        });
                    }
                }
            });
        }
    }

    #[test]
    fn placements() {
        // 4:3 picture in a 16:9 frame: contain fit by height.
        assert_eq!(Placement::Fit.apply(1920.0, 1080.0, 640.0, 480.0, 0.3), (1.0, 0.0, 0.0));
        let (s, x, y) = Placement::Fill.apply(1920.0, 1080.0, 640.0, 480.0, 1.0);
        assert!((s - 4.0 / 3.0).abs() < 1e-5 && x == 0.0 && y == 0.0);
        // Corner: 35 % of the fitted 1440 x 1080, 43.2 px from the edges.
        let (s, x, y) = Placement::TopLeft.apply(1920.0, 1080.0, 640.0, 480.0, 1.0);
        let (w, h) = (1440.0 * 0.35, 1080.0 * 0.35);
        assert!((s - 0.35).abs() < 1e-6);
        assert!((x - -(960.0 - w / 2.0 - 43.2)).abs() < 1e-3 && (y - -(540.0 - h / 2.0 - 43.2)).abs() < 1e-3);
        // A small picture keeps its scale; the opposite corner mirrors the offsets.
        let (s2, x2, y2) = Placement::BottomRight.apply(1920.0, 1080.0, 640.0, 480.0, 0.5);
        assert!(s2 == 0.5 && x2 > 0.0 && y2 > 0.0);
        let r = crate::preview::layer_rect(eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(1920.0, 1080.0)), 1920.0, 1080.0, 640.0, 480.0, s2, x2, y2);
        assert!((r.right() - (1920.0 - 43.2)).abs() < 1e-3 && (r.bottom() - (1080.0 - 43.2)).abs() < 1e-3);
    }

    #[test]
    fn typed_values() {
        assert_eq!(parse_num("12,5 %"), Some(12.5));
        assert_eq!(parse_num(" 80% "), Some(80.0));
        assert_eq!(parse_num("+3 dB"), Some(3.0));
        assert_eq!(parse_num("−4"), Some(-4.0));
        assert_eq!(parse_num("×0,25"), Some(0.25));
        assert_eq!(parse_num("1 920 px"), Some(1920.0));
        assert_eq!(parse_num("2.5s"), Some(2.5));
        assert_eq!(parse_num("abc"), None);
        assert_eq!(parse_num(""), None);
        // Shown with a decimal comma, never "-0".
        assert_eq!(comma(1.5, 0..=3), "1,5");
        assert_eq!(comma(-0.0, 0..=2), "0");
        assert_eq!(comma(-0.0001, 0..=2), "0,00");
        assert_eq!(comma(-12.25, 2..=2), "-12,25");
        for v in [0.0, 1.5, -3.25, 1920.0] { assert_eq!(parse_num(&comma(v, 0..=3)), Some(v)); }
        // Crop: each border 0..45 %, never NaN; the look reset keeps it, its own reset clears it.
        let mut c = Clip { out: 2.0, ..Default::default() };
        c.effects.crop = [0.9, -1.0, f32::NAN, 0.2];
        sanitize(&mut c, 30, None);
        assert_eq!(c.effects.crop, [0.45, 0.0, 0.0, 0.2]);
        c.effects.grayscale = true;
        assert!(!c.effects.look_neutral() && c.effects.cropped());
        EffectPreset::Aucun.apply(&mut c.effects);
        assert!(c.effects.look_neutral() && c.effects.cropped() && !c.effects.is_neutral());
    }

    #[test]
    fn sanitize_bounds() {
        let mut c = Clip { id: 1, media_id: Some(1), start: -2.0, input: 3.0, out: 2.0, volume: 9.0, fade_in: 50.0, fade_out: 0.0, speed: 10.0, scale: 1.0, x: 0.0, y: 0.0, opacity: 2.0, title: None, ..Default::default() };
        sanitize(&mut c, 10, Some(10.0));
        assert_eq!(c.start, 0.0);
        assert_eq!(c.speed, 4.0);
        assert!((c.out - 3.1).abs() < 1e-9);
        assert!(c.fade_in <= c.duration() + 1e-9);
        assert_eq!(c.opacity, 1.0);
        assert_eq!(c.volume, 4.0);
    }

    #[test]
    fn sanitize_new_ranges() {
        let mut c = Clip { out: 2.0, rotation: 900.0, ..Default::default() };
        c.effects.brightness = 3.0;
        c.effects.blur = -1.0;
        c.effects.saturation = 9.0;
        c.effects.hue = 400.0;
        c.motion = Some(Motion { end_scale: 0.0, end_x: 0.0, end_y: 0.0, ease: Ease::Linear });
        c.transition = Some(Transition { kind: TransitionKind::Fade, duration: 10.0 });
        c.shape = Some(crate::model::Shape { w: 0.0, ..crate::model::Shape::new(ShapeKind::Arrow) });
        sanitize(&mut c, 30, None);
        assert_eq!(c.rotation, 360.0);
        assert_eq!(c.effects.brightness, 1.0);
        assert_eq!(c.effects.blur, 0.0);
        assert_eq!(c.effects.saturation, 3.0);
        assert_eq!(c.effects.hue, 180.0);
        assert!(c.motion.unwrap().end_scale > 0.0);
        assert!((c.transition.unwrap().duration - 2.0).abs() < 1e-9);
        assert_eq!(c.shape.unwrap().w, 4.0);
        // Colour fields and reverse on a still.
        let mut c = Clip { out: 2.0, reverse: true, ..Default::default() };
        c.effects.temperature = 5.0;
        c.effects.gamma = 0.0;
        c.effects.sharpen = f32::NAN;
        sanitize(&mut c, 30, None);
        assert_eq!((c.effects.temperature, c.effects.gamma, c.effects.sharpen, c.reverse), (1.0, 0.2, 0.0, false));
    }
}
