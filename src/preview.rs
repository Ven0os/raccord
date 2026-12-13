#![allow(deprecated)]
//! Preview compositing: one texture per visible clip, painted bottom track first.
//! Mirrors the export: per-clip ffmpeg filters (effects), motion, rotation, opacity/fades,
//! hidden tracks, titles and shapes. Transition windows are composited on the CPU with the exact
//! xfade formulas (compose.rs) from CPU copies of the two clips' pictures, then drawn as one texture.
use crate::app::{Workers, frame_to_image, guard};
use crate::compose::{self, Canvas, Pic};
use crate::media::{Frame, VideoStream};
use crate::model::{BlendMode, Clip, Media, MediaType, Project, Shape, Title, TrackKind, TransitionSpan};
use eframe::egui::{Color32, ColorImage, Context, Mesh, Pos2, Rect, TextureHandle, TextureId, TextureOptions, Ui, epaint, pos2, vec2};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

/// Max size of decoded preview frames.
pub const PREVIEW_W: u32 = 960;
pub const PREVIEW_H: u32 = 540;

/// Pictures of clips further than this from the playhead (seconds) are dropped from memory.
const KEEP_AROUND: f64 = 20.0;

/// Identifies the picture shown for a clip: (hash of media id + effect filters, frame index).
/// With neutral effects the first member is the media id (0 for titles/shapes).
pub type FrameKey = (u64, i64);

/// Rect of a layer in `canvas`: contain fit * scale, then x/y offset (project pixels).
pub fn layer_rect(canvas: Rect, proj_w: f32, proj_h: f32, src_w: f32, src_h: f32, scale: f32, x: f32, y: f32) -> Rect {
    let k = canvas.width() / proj_w.max(1.0);
    let fit = (proj_w / src_w.max(1.0)).min(proj_h / src_h.max(1.0)) * scale;
    let size = vec2(src_w * fit * k, src_h * fit * k);
    Rect::from_center_size(canvas.center() + vec2(x * k, y * k), size)
}

/// Largest rect of aspect w/h centered in `avail`.
pub fn fit_canvas(avail: Rect, w: f32, h: f32) -> Rect {
    let s = (avail.width() / w).min(avail.height() / h);
    Rect::from_center_size(avail.center(), vec2(w * s, h * s))
}

/// Framing guides of a picture: the rule-of-thirds lines, the centre, and the areas a TV or a phone
/// may cut: keep action inside 90 % of the picture and text inside 80 %.
pub struct Guides { pub thirds: [[Pos2; 2]; 4], pub centre: Pos2, pub action: Rect, pub title: Rect }

pub fn guides(canvas: Rect) -> Guides {
    let x = |u: f32| canvas.left() + canvas.width() * u;
    let y = |v: f32| canvas.top() + canvas.height() * v;
    let thirds = [
        [pos2(x(1.0 / 3.0), canvas.top()), pos2(x(1.0 / 3.0), canvas.bottom())],
        [pos2(x(2.0 / 3.0), canvas.top()), pos2(x(2.0 / 3.0), canvas.bottom())],
        [pos2(canvas.left(), y(1.0 / 3.0)), pos2(canvas.right(), y(1.0 / 3.0))],
        [pos2(canvas.left(), y(2.0 / 3.0)), pos2(canvas.right(), y(2.0 / 3.0))],
    ];
    let c = canvas.center();
    Guides { thirds, centre: c, action: Rect::from_center_size(c, canvas.size() * 0.9), title: Rect::from_center_size(c, canvas.size() * 0.8) }
}

/// Paints the framing guides over the picture. Each light line has a dark line under it, so the guides
/// show on bright and dark pictures alike. Labels only when the picture is big enough to keep them apart.
pub fn paint_guides(painter: &eframe::egui::Painter, canvas: Rect) {
    use eframe::egui::{Align2, FontId, Stroke, StrokeKind};
    let g = guides(canvas);
    let under = Stroke::new(3.0, Color32::from_black_alpha(60));
    let line = |a: Pos2, b: Pos2| {
        painter.line_segment([a, b], under);
        painter.line_segment([a, b], Stroke::new(1.0, Color32::from_white_alpha(140)));
    };
    for [a, b] in g.thirds { line(a, b); }
    line(g.centre - vec2(10.0, 0.0), g.centre + vec2(10.0, 0.0));
    line(g.centre - vec2(0.0, 10.0), g.centre + vec2(0.0, 10.0));
    painter.rect_stroke(g.action, 0.0, under, StrokeKind::Middle);
    painter.rect_stroke(g.action, 0.0, Stroke::new(1.0, Color32::from_white_alpha(90)), StrokeKind::Middle);
    let t = g.title;
    let ring = [t.left_top(), t.right_top(), t.right_bottom(), t.left_bottom(), t.left_top()];
    painter.extend(epaint::Shape::dashed_line(&ring, under, 6.0, 4.0));
    painter.extend(epaint::Shape::dashed_line(&ring, Stroke::new(1.0, Color32::from_white_alpha(170)), 6.0, 4.0));
    if canvas.height() >= 260.0 {
        for (r, text) in [(g.action, "Action 90 %"), (g.title, "Textes 80 %")] {
            let at = r.left_top() + vec2(5.0, 4.0);
            painter.text(at + vec2(1.0, 1.0), Align2::LEFT_TOP, text, FontId::proportional(10.5), Color32::from_black_alpha(160));
            painter.text(at, Align2::LEFT_TOP, text, FontId::proportional(10.5), Color32::from_white_alpha(180));
        }
    }
}

/// Transition windows active at `t` on visible tracks.
pub fn spans_at(p: &Project, t: f64) -> Vec<TransitionSpan> {
    p.transitions().into_iter().filter(|s| s.contains(t) && !p.tracks[s.track].hidden).collect()
}

fn is_visual(p: &Project, c: &Clip) -> bool {
    c.title.is_some() || c.shape.is_some() || c.media_id.and_then(|id| p.media(id)).is_some_and(|m| m.kind != MediaType::Audio)
}

/// Visible picture layers at `t`: (track index, clip), bottom track first. Includes both clips
/// of a transition window (A keeps playing past its end, B starts before its start).
pub fn layers_at(p: &Project, t: f64) -> Vec<(usize, &Clip)> {
    let spans = spans_at(p, t);
    let mut v = vec![];
    for (ti, tr) in p.tracks.iter().enumerate().rev() {
        if tr.kind != TrackKind::Video || tr.hidden { continue; }
        for c in &tr.clips {
            let in_win = spans.iter().any(|s| s.track == ti && (s.a == c.id || s.b == c.id));
            if !c.contains(t) && !in_win { continue; }
            if is_visual(p, c) { v.push((ti, c)); }
        }
    }
    v
}

/// One thing the preview draws: a clip, or a transition window (its two clips composited together).
#[derive(Clone, Copy)]
pub enum Item<'a> { Clip(&'a Clip), Span(TransitionSpan) }

/// What is drawn at `t`, bottom first. Same order as the export (tracks bottom-up; on one track the
/// clips never overlap except inside a window, which is drawn once).
pub fn draw_list(p: &Project, t: f64) -> Vec<Item<'_>> {
    let spans = spans_at(p, t);
    let mut done: Vec<(u64, u64)> = vec![];
    let mut out = vec![];
    for (ti, c) in layers_at(p, t) {
        match spans.iter().find(|s| s.track == ti && (s.a == c.id || s.b == c.id)) {
            None => out.push(Item::Clip(c)),
            Some(s) if !done.contains(&(s.a, s.b)) => { done.push((s.a, s.b)); out.push(Item::Span(*s)); }
            Some(_) => {}
        }
    }
    out
}

/// Preview size of the project frame (used for titles, shapes and transition composites).
pub fn title_size(p: &Project) -> (u32, u32) {
    let s = (PREVIEW_W as f32 / p.width as f32).min(PREVIEW_H as f32 / p.height as f32).min(1.0);
    (((p.width as f32 * s).round() as u32).max(2), ((p.height as f32 * s).round() as u32).max(2))
}

/// ffmpeg filters of the clip at preview scale (same function as the export).
pub fn clip_vf(p: &Project, c: &Clip) -> String {
    crate::export::clip_filters(c, PREVIEW_W as f64 / p.width.max(1) as f64)
}

fn vf_hash(vf: &str) -> u64 {
    if vf.is_empty() { return 0; }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    vf.hash(&mut h);
    h.finish() | 1
}

/// Source time shown for `c` at `t`, also outside the clip inside a transition window
/// (clamped to the media).
pub fn src_time(p: &Project, c: &Clip, t: f64) -> f64 {
    match c.media_id.and_then(|id| p.media(id)) {
        Some(m) if m.kind == MediaType::Video => c.source_time(t).clamp(0.0, (m.duration - 1.0 / p.fps.max(1) as f64).max(0.0)),
        _ => 0.0,
    }
}

pub fn frame_key(p: &Project, c: &Clip, t: f64) -> FrameKey {
    let mut mid = c.media_id.unwrap_or(0) ^ vf_hash(&clip_vf(p, c)).rotate_left(17);
    if let Some(m) = &c.mask { mid ^= vf_hash(&serde_json::to_string(m).unwrap_or_default()).rotate_left(29); }
    match c.media_id.and_then(|id| p.media(id)) {
        Some(m) if m.kind == MediaType::Video => (mid, (src_time(p, c, t) * p.fps as f64).round() as i64),
        _ => (mid, 0),
    }
}

/* ---------------- geometry (pure) ---------------- */

/// Corners tl, tr, br, bl of `r` rotated by `deg` (clockwise on screen) around its center.
pub fn rotated_quad(r: Rect, deg: f32) -> [Pos2; 4] {
    let c = r.center();
    let (s, co) = deg.to_radians().sin_cos();
    [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()].map(|p| {
        let d = p - c;
        c + vec2(d.x * co - d.y * s, d.x * s + d.y * co)
    })
}

fn cross(a: eframe::egui::Vec2, b: eframe::egui::Vec2) -> f32 { a.x * b.y - a.y * b.x }

/// Sutherland–Hodgman: `subject` clipped by the convex polygon `clip`.
pub fn clip_poly(subject: &[Pos2], clip: &[Pos2]) -> Vec<Pos2> {
    let n = clip.len();
    if n < 3 { return vec![]; }
    let area: f32 = (0..n).map(|i| cross(clip[i].to_vec2(), clip[(i + 1) % n].to_vec2())).sum();
    let sg = if area >= 0.0 { 1.0 } else { -1.0 };
    let mut out = subject.to_vec();
    for i in 0..n {
        let (a, b) = (clip[i], clip[(i + 1) % n]);
        let side = |p: Pos2| sg * cross(b - a, p - a);
        let input = std::mem::take(&mut out);
        let m = input.len();
        if m == 0 { break; }
        for j in 0..m {
            let (cur, prev) = (input[j], input[(j + m - 1) % m]);
            let (dc, dp) = (side(cur), side(prev));
            if dc >= 0.0 {
                if dp < 0.0 { out.push(prev + (cur - prev) * (dp / (dp - dc))); }
                out.push(cur);
            } else if dp >= 0.0 {
                out.push(prev + (cur - prev) * (dp / (dp - dc)));
            }
        }
    }
    out
}

/// UV of `p` in the parallelogram quad (tl, tr, br, bl).
pub fn quad_uv(q: &[Pos2; 4], p: Pos2) -> Pos2 {
    let (ex, ey, d) = (q[1] - q[0], q[3] - q[0], p - q[0]);
    let det = cross(ex, ey);
    if det.abs() < 1e-9 { return Pos2::ZERO; }
    pos2(cross(d, ey) / det, cross(ex, d) / det)
}

fn rect_poly(r: Rect) -> Vec<Pos2> { vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()] }

/// Size of the picture of `c` in its own pixels (titles and shapes are drawn at project size).
/// `fw` x `fh` = size of the decoded picture, used when the media size is unknown.
pub fn src_dims(p: &Project, c: &Clip, fw: u32, fh: u32) -> (f32, f32) {
    if c.title.is_some() || c.shape.is_some() { return (p.width as f32, p.height as f32); }
    match c.media_id.and_then(|id| p.media(id)) {
        Some(m) if m.width > 0 && m.height > 0 => (m.width as f32, m.height as f32),
        _ => (fw as f32, fh as f32),
    }
}

/// Quad (tl, tr, br, bl) and alpha of clip `c` at `t` in `canvas`. Poses and fades are clamped inside
/// the clip, so A keeps its last pose in the second half of a transition window, as in the export.
pub fn place(p: &Project, c: &Clip, t: f64, canvas: Rect, sw: f32, sh: f32) -> ([Pos2; 4], f32) {
    let tc = t.clamp(c.start, (c.end() - 1e-6).max(c.start));
    let q = c.pose_at(tc);
    let r = layer_rect(canvas, p.width as f32, p.height as f32, sw, sh, q.scale, q.x, q.y);
    (rotated_quad(r, q.rotation), (q.opacity * c.fade_factor(tc)).clamp(0.0, 1.0))
}

/* ---------------- direct manipulation ---------------- */

/// Part of the quad of clip `c` that its picture covers, in the quad's UV (0..1): the uncropped part
/// of a media, the box of a shape, the text block of a title (both drawn centred on a frame-sized
/// transparent picture).
pub fn content_uv(p: &Project, c: &Clip) -> Rect {
    let (pw, ph) = (p.width.max(1) as f32, p.height.max(1) as f32);
    let centred = |w: f32, h: f32| Rect::from_center_size(pos2(0.5, 0.5), vec2((w / pw).clamp(0.0, 1.0), (h / ph).clamp(0.0, 1.0)));
    if let Some(s) = &c.shape { return centred(s.w + s.stroke, s.h + s.stroke); }
    if let Some(t) = &c.title {
        return crate::title::text_box(t).map_or(Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), |(w, h)| centred(w, h));
    }
    let [l, t, r, b] = c.effects.crop.map(|v| if v.is_finite() { v.clamp(0.0, 0.45) } else { 0.0 });
    Rect::from_min_max(pos2(l, t), pos2(1.0 - r, 1.0 - b))
}

/// Corners (tl, tr, br, bl) of the part `uv` of the parallelogram `q` (tl, tr, br, bl).
pub fn sub_quad(q: &[Pos2; 4], uv: Rect) -> [Pos2; 4] {
    let at = |u: f32, v: f32| q[0] + (q[1] - q[0]) * u + (q[3] - q[0]) * v;
    [at(uv.min.x, uv.min.y), at(uv.max.x, uv.min.y), at(uv.max.x, uv.max.y), at(uv.min.x, uv.max.y)]
}

/// Quad and alpha of clip `c` at `t` in `canvas`, its size taken from the media (or the project).
fn quad_of(p: &Project, c: &Clip, t: f64, canvas: Rect) -> ([Pos2; 4], f32) {
    let (sw, sh) = src_dims(p, c, p.width, p.height);
    place(p, c, t, canvas, sw, sh)
}

/// Outline (tl, tr, br, bl) of the picture of clip `c` at `t` in `canvas`, and the centre its scale
/// applies around.
pub fn outline(p: &Project, c: &Clip, t: f64, canvas: Rect) -> ([Pos2; 4], Pos2) {
    let (q, _) = quad_of(p, c, t, canvas);
    (sub_quad(&q, content_uv(p, c)), pos2((q[0].x + q[2].x) / 2.0, (q[0].y + q[2].y) / 2.0))
}

/// Topmost clip whose picture is under `pos` at `t` (fully faded clips and locked tracks are skipped).
pub fn pick(p: &Project, t: f64, canvas: Rect, pos: Pos2) -> Option<u64> {
    layers_at(p, t).into_iter().rev()
        .filter(|(ti, _)| !p.tracks[*ti].locked)
        .find(|(_, c)| {
            let (q, alpha) = quad_of(p, c, t, canvas);
            alpha > 0.0 && content_uv(p, c).contains(quad_uv(&q, pos))
        })
        .map(|(_, c)| c.id)
}

/// Offset of a clip dragged `d` screen points from (x0, y0); `k` = project pixels per point. Within
/// `snap` points of the frame centre an axis sticks to it; returns which axes stuck.
pub fn drag_offset(x0: f32, y0: f32, d: eframe::egui::Vec2, k: f32, snap: f32) -> (f32, f32, [bool; 2]) {
    let (mut x, mut y) = (x0 + d.x * k, y0 + d.y * k);
    let k = k.max(1e-6);
    let stuck = [(x / k).abs() < snap, (y / k).abs() < snap];
    if stuck[0] { x = 0.0; }
    if stuck[1] { y = 0.0; }
    (x, y, stuck)
}

/// Scale after dragging a corner that was `d0` points from the centre to `d` points from it.
pub fn drag_scale(s0: f32, d0: f32, d: f32) -> f32 { (s0 * d / d0.max(1.0)).clamp(0.01, 20.0) }

/// Draws clip `c` at `t` over `cv` (a picture of the whole frame) from its picture `f`.
pub fn draw_clip(cv: &mut Canvas, p: &Project, c: &Clip, t: f64, f: &Pic) {
    let (sw, sh) = src_dims(p, c, f.cv.w as u32, f.cv.h as u32);
    let canvas = Rect::from_min_size(Pos2::ZERO, vec2(cv.w as f32, cv.h as f32));
    let (q, alpha) = place(p, c, t, canvas, sw, sh);
    compose::draw(cv, f, q.map(|q| [q.x, q.y]), alpha);
}

/// xfade progress at `t` (1 = all A, 0 = all B), on the export's frame grid.
pub fn xfade_p(p: &Project, s: &TransitionSpan, t: f64) -> f32 {
    let fps = p.fps.clamp(1, 120) as f64;
    let n = (2.0 * s.half * fps).round().max(1.0) as i64;
    let k = ((t - (s.center - s.half)) * fps).round() as i64;
    compose::progress(k.clamp(0, n), n)
}

/// Pictures of a transition composite, kept between frames: playing a transition allocates nothing.
#[derive(Default)]
pub struct TransBufs { a: Canvas, b: Canvas, out: Canvas }

/// Picture (`cw` x `ch`, premultiplied) of transition window `s` at `t`: A and B each drawn on a
/// transparent frame, then xfade, exactly like the export. `pic(id)` = picture of a clip, None while
/// it loads (that clip is then transparent).
pub fn transition_into<'b, 'f>(bufs: &'b mut TransBufs, p: &Project, s: &TransitionSpan, t: f64, cw: usize, ch: usize, pic: impl Fn(u64) -> Option<&'f Pic>) -> &'b Canvas {
    let tr = &p.tracks[s.track];
    for (id, cv) in [(s.a, &mut bufs.a), (s.b, &mut bufs.b)] {
        if cv.w == cw && cv.h == ch && cv.px.len() == cw * ch { cv.px.fill([0; 4]); } else { *cv = Canvas::new(cw, ch); }
        if let (Some(c), Some(f)) = (tr.clips.iter().find(|c| c.id == id), pic(id)) { draw_clip(cv, p, c, t, f); }
    }
    let out = std::mem::take(&mut bufs.out);
    bufs.out = compose::xfade_reuse(s.kind, xfade_p(p, s, t), &bufs.a, &bufs.b, out);
    &bufs.out
}

/// [`transition_into`] with fresh pictures.
#[cfg_attr(not(test), allow(dead_code))]
pub fn transition_canvas<'f>(p: &Project, s: &TransitionSpan, t: f64, cw: usize, ch: usize, pic: impl Fn(u64) -> Option<&'f Pic>) -> Canvas {
    let mut bufs = TransBufs::default();
    transition_into(&mut bufs, p, s, t, cw, ch, pic);
    bufs.out
}

/* ---------------- workers ---------------- */

type Req = (Media, f64, FrameKey, String);

/// Latest-only request slot for one clip: scrubbing overwrites, never queues.
#[derive(Default)]
struct Slot { req: Mutex<Option<Req>>, busy: std::sync::atomic::AtomicBool }
impl Slot {
    fn put(&self, r: Req) -> bool {
        use std::sync::atomic::Ordering;
        *self.req.lock().unwrap() = Some(r);
        !self.busy.swap(true, Ordering::AcqRel)
    }
    fn next(&self) -> Option<Req> {
        use std::sync::atomic::Ordering;
        loop {
            if let Some(r) = self.req.lock().unwrap().take() { return Some(r); }
            self.busy.store(false, Ordering::Release);
            if self.req.lock().unwrap().is_some() && !self.busy.swap(true, Ordering::AcqRel) { continue; }
            return None;
        }
    }
}

enum Res {
    Frame(u64, FrameKey, Result<Frame, String>),
    Shape(u64, Shape, u32, u32, Option<Frame>),
}

struct Jobs { tx: Sender<Res>, rx: Receiver<Res>, slots: HashMap<u64, Arc<Slot>>, last: HashMap<u64, FrameKey> }

struct Stream { vs: VideoStream, src0: f64, sp: f64, last: f64, n: u64, pending: Option<Frame>, vf: String }

/// Texture + geometry of a layer ready to draw.
#[derive(Clone, Copy)]
struct Layer { tex: TextureId, quad: [Pos2; 4], alpha: f32 }

#[derive(Default)]
pub struct Preview {
    tex: HashMap<u64, (TextureHandle, FrameKey)>,
    titles: HashMap<u64, (Title, u32, u32, TextureHandle)>,
    titles_inflight: HashSet<u64>,
    shapes: HashMap<u64, (Shape, u32, u32, TextureHandle)>,
    shapes_inflight: HashSet<u64>,
    failed: HashSet<(u64, FrameKey)>,
    streams: HashMap<u64, Stream>,
    stream_failed: HashSet<u64>,
    jobs: Option<Jobs>,
    /// CPU copies (key, version, premultiplied picture) of the clips of transition windows near the
    /// playhead: the composite is computed from them (GPU textures cannot be read back).
    cpu: HashMap<u64, (FrameKey, u64, Arc<Pic>)>,
    cpu_ver: u64,
    want_cpu: HashSet<u64>,
    /// Transition composites: (A, B) -> (inputs hash, texture).
    trans: HashMap<(u64, u64), (u64, TextureHandle)>,
    bufs: TransBufs,
    /// Masked clips near the playhead: their mask is applied to each decoded picture.
    masked: HashMap<u64, Clip>,
    fps: f64,
    /// Blend modes: everything up to the topmost blended layer, composited on the CPU
    /// (inputs hash, texture, number of draw-list items it covers).
    stack: Option<(u64, TextureHandle, usize)>,
}

impl Preview {
    /// Forgets the pictures that could not be decoded (ffmpeg was missing): they are asked again.
    pub fn forget_failures(&mut self) {
        self.failed.clear();
        self.stream_failed.clear();
    }

    /// A frame arrived from a worker.
    pub fn on_frame(&mut self, ctx: &Context, clip: u64, key: FrameKey, res: Result<Frame, String>) {
        match res {
            Ok(f) => self.set_tex(ctx, clip, key, f),
            Err(_) => { self.failed.insert((clip, key)); }
        }
    }

    pub fn on_title(&mut self, ctx: &Context, clip: u64, title: Title, w: u32, h: u32, f: Option<Frame>) {
        self.titles_inflight.remove(&clip);
        let f = f.unwrap_or(Frame { width: 1, height: 1, rgba: vec![0; 4] });
        let img = frame_to_image(&f);
        match self.titles.get_mut(&clip) {
            Some(e) => { e.3.set(img, TextureOptions::LINEAR); e.0 = title; e.1 = w; e.2 = h; }
            None => { let t = ctx.load_texture(format!("title{clip}"), img, TextureOptions::LINEAR); self.titles.insert(clip, (title, w, h, t)); }
        }
        if self.want_cpu.contains(&clip) { self.keep_cpu(clip, (0, 0), f); }
    }

    /// A rasterized shape arrived (the preview renders shapes on its own threads; exposed for symmetry).
    pub fn on_shape(&mut self, ctx: &Context, clip: u64, shape: Shape, w: u32, h: u32, f: Option<Frame>) {
        self.shapes_inflight.remove(&clip);
        let f = f.unwrap_or(Frame { width: 1, height: 1, rgba: vec![0; 4] });
        let img = frame_to_image(&f);
        match self.shapes.get_mut(&clip) {
            Some(e) => { e.3.set(img, TextureOptions::LINEAR); e.0 = shape; e.1 = w; e.2 = h; }
            None => { let t = ctx.load_texture(format!("shape{clip}"), img, TextureOptions::LINEAR); self.shapes.insert(clip, (shape, w, h, t)); }
        }
        if self.want_cpu.contains(&clip) { self.keep_cpu(clip, (0, 0), f); }
    }

    fn keep_cpu(&mut self, clip: u64, key: FrameKey, f: Frame) {
        self.cpu_ver += 1;
        let pic = Pic::from_straight(f.width as usize, f.height as usize, &f.rgba);
        self.cpu.insert(clip, (key, self.cpu_ver, Arc::new(pic)));
    }

    fn set_tex(&mut self, ctx: &Context, clip: u64, key: FrameKey, mut f: Frame) {
        if let Some(c) = self.masked.get(&clip) {
            if let Some(m) = &c.mask {
                let tau = if key.1 == 0 && c.input == 0.0 { 0.0 } else { c.local_of_source(key.1 as f64 / self.fps.max(1.0)) };
                crate::mask::apply(m, &mut f.rgba, f.width as usize, f.height as usize, tau);
            }
        }
        let img = frame_to_image(&f);
        match self.tex.get_mut(&clip) {
            // Update in place: the last frame stays visible until replaced.
            Some(e) => { e.0.set(img, TextureOptions::LINEAR); e.1 = key; }
            None => { let t = ctx.load_texture(format!("clip{clip}"), img, TextureOptions::LINEAR); self.tex.insert(clip, (t, key)); }
        }
        if self.want_cpu.contains(&clip) { self.keep_cpu(clip, key, f); }
    }

    fn jobs(&mut self) -> &mut Jobs {
        self.jobs.get_or_insert_with(|| { let (tx, rx) = channel(); Jobs { tx, rx, slots: HashMap::new(), last: HashMap::new() } })
    }

    fn drain(&mut self, ctx: &Context) {
        let Some(j) = &self.jobs else { return };
        let got: Vec<Res> = j.rx.try_iter().collect();
        for r in got {
            match r {
                Res::Frame(c, k, r) => self.on_frame(ctx, c, k, r),
                Res::Shape(c, s, w, h, f) => self.on_shape(ctx, c, s, w, h, f),
            }
        }
    }

    /// Latest-only still-frame request, decoded with the clip's effect filters.
    fn request_frame(&mut self, ctx: &Context, clip: u64, m: Media, t: f64, key: FrameKey, vf: String) {
        let j = self.jobs();
        if j.last.get(&clip) == Some(&key) { return; }
        j.last.insert(clip, key);
        let slot = j.slots.entry(clip).or_default().clone();
        if slot.put((m, t, key, vf)) {
            let (tx, ctx) = (j.tx.clone(), ctx.clone());
            std::thread::spawn(move || {
                while let Some((m, t, key, vf)) = slot.next() {
                    let r = guard(|| crate::media::frame_at(&m, t, PREVIEW_W, PREVIEW_H, &vf));
                    let _ = tx.send(Res::Frame(clip, key, r));
                    ctx.request_repaint();
                }
            });
        }
    }

    fn request_shape(&mut self, ctx: &Context, clip: u64, s: Shape, w: u32, h: u32, ph: u32) {
        self.shapes_inflight.insert(clip);
        let (tx, ctx) = (self.jobs().tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let f = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::title::render_shape(&s, w, h, ph))).ok();
            let _ = tx.send(Res::Shape(clip, s, w, h, f));
            ctx.request_repaint();
        });
    }

    /// Request what is missing for time `t`, pump playback streams, refresh transition composites.
    pub fn update(&mut self, ctx: &Context, p: &Project, t: f64, playing: bool, w: &mut Workers) {
        self.fps = p.fps.max(1) as f64;
        self.masked = p.tracks.iter().flat_map(|tr| &tr.clips)
            .filter(|c| c.mask.is_some() && c.start < t + KEEP_AROUND && c.end() > t - KEEP_AROUND).map(|c| (c.id, c.clone())).collect();
        self.drain(ctx);
        // Clips of transition windows around the playhead keep a CPU copy of their picture.
        self.want_cpu = p.transitions().iter()
            .filter(|s| !p.tracks[s.track].hidden && s.center + s.half > t - 0.5 && s.center - s.half < t + 2.0)
            .flat_map(|s| [s.a, s.b]).collect();
        // So do the layers under a blended one (and that one).
        let list = draw_list(p, t);
        if let Some(top) = blend_top(&list) {
            for it in &list[..=top] {
                match it { Item::Clip(c) => { self.want_cpu.insert(c.id); } Item::Span(s) => { self.want_cpu.insert(s.a); self.want_cpu.insert(s.b); } }
            }
        }
        let want = &self.want_cpu;
        self.cpu.retain(|id, _| want.contains(id));
        let layers: Vec<(usize, Clip)> = layers_at(p, t).into_iter().map(|(i, c)| (i, c.clone())).collect();
        let active: HashSet<u64> = layers.iter().map(|(_, c)| c.id).collect();
        self.streams.retain(|id, _| playing && active.contains(id));
        if !playing { self.stream_failed.clear(); }
        let (tw, th) = title_size(p);
        for (_, c) in &layers {
            let wants = self.want_cpu.contains(&c.id);
            if let Some(title) = &c.title {
                let title = &title.at(t - c.start, p.fps as f64);
                let ok = self.titles.get(&c.id).is_some_and(|e| &e.0 == title && e.1 == tw && e.2 == th) && (!wants || self.cpu.contains_key(&c.id));
                if !ok && !self.titles_inflight.contains(&c.id) {
                    self.titles_inflight.insert(c.id);
                    w.render_title(c.id, title.clone(), tw, th, p.height);
                }
                continue;
            }
            if let Some(shape) = &c.shape {
                let ok = self.shapes.get(&c.id).is_some_and(|e| &e.0 == shape && e.1 == tw && e.2 == th) && (!wants || self.cpu.contains_key(&c.id));
                if !ok && !self.shapes_inflight.contains(&c.id) { self.request_shape(ctx, c.id, shape.clone(), tw, th, p.height); }
                continue;
            }
            let Some(m) = c.media_id.and_then(|id| p.media(id)) else { continue };
            let m = &crate::media::preview_media(m);
            let key = frame_key(p, c, t);
            let vf = clip_vf(p, c);
            // Outside the media (transition window before B's source 0 / after A's media end) the
            // picture is a held still: decode it once instead of streaming from a wrong position.
            let raw = c.source_time(t);
            let in_media = raw >= 0.0 && raw < m.duration;
            // Reversed clips cannot stream (the decoder only goes forward): frame by frame, latest only.
            if m.kind == MediaType::Video && playing && in_media && !c.reverse && !self.stream_failed.contains(&c.id) {
                self.pump_stream(ctx, p, c, m, t, vf);
                continue;
            }
            let cpu_ok = !wants || self.cpu.get(&c.id).is_some_and(|e| e.0 == key);
            let have = self.tex.get(&c.id).is_some_and(|e| e.1 == key) && cpu_ok;
            if !have && !self.failed.contains(&(c.id, key)) {
                // The texture may already show this frame without a CPU copy: ask again.
                if !cpu_ok { if let Some(j) = &mut self.jobs { if j.slots.get(&c.id).is_none_or(|s| !s.busy.load(std::sync::atomic::Ordering::Acquire)) { j.last.remove(&c.id); } } }
                self.request_frame(ctx, c.id, m.clone(), src_time(p, c, t), key, vf);
            }
        }
        // Pictures of clips far from the playhead are dropped (deleted clips too); they come back when needed.
        let keep: HashSet<u64> = p.tracks.iter().flat_map(|tr| &tr.clips)
            .filter(|c| c.start < t + KEEP_AROUND && c.end() > t - KEEP_AROUND).map(|c| c.id).collect();
        self.tex.retain(|id, _| keep.contains(id));
        self.titles.retain(|id, _| keep.contains(id));
        self.shapes.retain(|id, _| keep.contains(id));
        self.failed.retain(|(id, _)| keep.contains(id));
        if let Some(j) = &mut self.jobs { j.last.retain(|id, _| keep.contains(id)); j.slots.retain(|id, _| keep.contains(id)); }
        self.compose(ctx, p, t);
    }

    /// Hash of everything a transition composite depends on, and whether every picture is there.
    fn trans_key(&self, p: &Project, s: &TransitionSpan, t: f64, cw: usize, ch: usize) -> (u64, bool) {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (s.kind as u32, xfade_p(p, s, t).to_bits(), cw, ch).hash(&mut h);
        let canvas = Rect::from_min_size(Pos2::ZERO, vec2(cw as f32, ch as f32));
        let mut complete = true;
        for id in [s.a, s.b] {
            let Some(c) = p.tracks[s.track].clips.iter().find(|c| c.id == id) else { continue };
            if !is_visual(p, c) { continue; }
            match self.cpu.get(&id) {
                Some((_, ver, f)) => {
                    let (sw, sh) = src_dims(p, c, f.cv.w as u32, f.cv.h as u32);
                    let (q, a) = place(p, c, t, canvas, sw, sh);
                    ver.hash(&mut h);
                    for pt in q { (pt.x.to_bits(), pt.y.to_bits()).hash(&mut h); }
                    a.to_bits().hash(&mut h);
                }
                None => { complete = false; u64::MAX.hash(&mut h); }
            }
        }
        (h.finish(), complete)
    }

    /// Composite of the layers up to the topmost blended one, recomputed when an input changed.
    fn compose_stack(&mut self, ctx: &Context, p: &Project, t: f64) {
        let list = draw_list(p, t);
        let Some(top) = blend_top(&list) else { self.stack = None; return };
        let (cw, ch) = title_size(p);
        let (cw, ch) = (cw as usize, ch as usize);
        let canvas = Rect::from_min_size(Pos2::ZERO, vec2(cw as f32, ch as f32));
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (cw, ch, top).hash(&mut h);
        for it in &list[..=top] {
            let ids: Vec<u64> = match it { Item::Clip(c) => vec![c.id], Item::Span(s) => { xfade_p(p, s, t).to_bits().hash(&mut h); vec![s.a, s.b] } };
            for id in ids {
                let Some(c) = p.tracks.iter().flat_map(|tr| &tr.clips).find(|c| c.id == id) else { continue };
                (c.blend as u8).hash(&mut h);
                if let Some((_, ver, f)) = self.cpu.get(&id) {
                    ver.hash(&mut h);
                    let (sw, sh) = src_dims(p, c, f.cv.w as u32, f.cv.h as u32);
                    let (q, a) = place(p, c, t, canvas, sw, sh);
                    for pt in q { (pt.x.to_bits(), pt.y.to_bits()).hash(&mut h); }
                    a.to_bits().hash(&mut h);
                } else { u64::MAX.hash(&mut h); }
            }
        }
        let hk = h.finish();
        if self.stack.as_ref().is_some_and(|s| s.0 == hk) { return; }
        let mut cv = Canvas::filled(cw, ch, [0, 0, 0, 255]);
        let pic = |id: u64| self.cpu.get(&id).map(|e| e.2.clone());
        for it in &list[..=top] {
            match it {
                Item::Clip(c) => {
                    let Some(f) = pic(c.id) else { continue };
                    if c.blend == BlendMode::Normal { draw_clip(&mut cv, p, c, t, &f); continue; }
                    let mut layer = Canvas::new(cw, ch);
                    draw_clip(&mut layer, p, c, t, &f);
                    blend_into(&mut cv, &layer, c.blend);
                }
                Item::Span(s) => {
                    let tc = transition_canvas(p, s, t, cw, ch, |id| self.cpu.get(&id).map(|e| &*e.2));
                    cv.over(&tc);
                }
            }
        }
        let img = ColorImage::from_rgba_premultiplied([cw, ch], cv.as_bytes());
        match &mut self.stack {
            Some(s) => { s.1.set(img, TextureOptions::LINEAR); s.0 = hk; s.2 = top + 1; }
            None => { let tex = ctx.load_texture("blend_stack", img, TextureOptions::LINEAR); self.stack = Some((hk, tex, top + 1)); }
        }
    }

    /// Recomputes the composite of each active transition window when one of its inputs changed.
    fn compose(&mut self, ctx: &Context, p: &Project, t: f64) {
        self.compose_stack(ctx, p, t);
        let spans = spans_at(p, t);
        self.trans.retain(|k, _| spans.iter().any(|s| (s.a, s.b) == *k));
        if spans.is_empty() { return; }
        let (cw, ch) = title_size(p);
        let (cw, ch) = (cw as usize, ch as usize);
        for s in &spans {
            let k = (s.a, s.b);
            let (hk, complete) = self.trans_key(p, s, t, cw, ch);
            if self.trans.get(&k).is_some_and(|e| e.0 == hk) { continue; }
            // A picture is still loading: keep the last composite rather than show a half-empty one.
            if !complete && self.trans.contains_key(&k) { continue; }
            let cv = transition_into(&mut self.bufs, p, s, t, cw, ch, |id| self.cpu.get(&id).map(|e| &*e.2));
            let img = ColorImage::from_rgba_premultiplied([cw, ch], cv.as_bytes());
            match self.trans.get_mut(&k) {
                Some(e) => { e.1.set(img, TextureOptions::LINEAR); e.0 = hk; }
                None => { let tex = ctx.load_texture(format!("trans{}_{}", s.a, s.b), img, TextureOptions::LINEAR); self.trans.insert(k, (hk, tex)); }
            }
        }
    }

    fn pump_stream(&mut self, ctx: &Context, p: &Project, c: &Clip, m: &Media, t: f64, vf: String) {
        let fps = p.fps.max(1) as f64;
        let need_open = match self.streams.get(&c.id) {
            None => true,
            // Reopen on a seek or when effects change. A decoder that is still starting or lagging
            // catches up below; reopening it would never let it deliver a frame.
            Some(s) => t < s.last - 0.1 || t > s.last + 1.0 || s.vf != vf,
        };
        if need_open {
            self.streams.remove(&c.id);
            // A speed ramp decodes the source at its own pace; frames are then picked by source time.
            let sp = if c.ramped() { 1.0 } else { c.speed };
            let (m2, st, f, vf2) = (m.clone(), src_time(p, c, t), p.fps, vf.clone());
            match guard(move || VideoStream::open(&m2, st, sp, f, PREVIEW_W, PREVIEW_H, &vf2)) {
                Ok(vs) => { self.streams.insert(c.id, Stream { vs, src0: st, sp, last: t, n: 0, pending: None, vf }); }
                Err(_) => { self.stream_failed.insert(c.id); return; }
            }
        }
        let want = src_time(p, c, t);
        let s = self.streams.get_mut(&c.id).unwrap();
        s.last = t;
        let mut latest = None;
        loop {
            if s.pending.is_none() {
                s.pending = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.vs.try_next())).ok().flatten();
            }
            if s.pending.is_none() { break; }
            if s.src0 + s.n as f64 * s.sp / fps <= want + 0.5 * s.sp / fps {
                latest = s.pending.take();
                s.n += 1;
            } else {
                break;
            }
        }
        if let Some(f) = latest {
            let key = frame_key(p, c, t);
            self.set_tex(ctx, c.id, key, f);
        }
    }

    /// True when every layer at `t` has its exact picture (or failed) and every transition window
    /// its up-to-date composite.
    pub fn ready(&self, p: &Project, t: f64) -> bool {
        let (tw, th) = title_size(p);
        let layers_ok = layers_at(p, t).into_iter().all(|(_, c)| {
            if let Some(title) = &c.title {
                let title = &title.at(t - c.start, p.fps as f64);
                return self.titles.get(&c.id).is_some_and(|e| &e.0 == title && e.1 == tw && e.2 == th);
            }
            if let Some(s) = &c.shape {
                return self.shapes.get(&c.id).is_some_and(|e| &e.0 == s && e.1 == tw && e.2 == th);
            }
            let key = frame_key(p, c, t);
            self.tex.get(&c.id).is_some_and(|e| e.1 == key) || self.failed.contains(&(c.id, key))
        });
        layers_ok && spans_at(p, t).iter().all(|s| {
            let (hk, complete) = self.trans_key(p, s, t, tw as usize, th as usize);
            complete && self.trans.get(&(s.a, s.b)).is_some_and(|e| e.0 == hk)
        })
    }

    /// Geometry of clip `c` at `t` (clamped inside the clip for poses and fades).
    fn layer(&self, p: &Project, c: &Clip, t: f64, canvas: Rect) -> Option<Layer> {
        let (tex, fw, fh) = if c.title.is_some() {
            self.titles.get(&c.id).map(|e| (e.3.id(), e.1, e.2))?
        } else if c.shape.is_some() {
            self.shapes.get(&c.id).map(|e| (e.3.id(), e.1, e.2))?
        } else {
            let (tex, _) = self.tex.get(&c.id)?;
            let [tw, th] = tex.size();
            (tex.id(), tw as u32, th as u32)
        };
        let (sw, sh) = src_dims(p, c, fw, fh);
        let (quad, alpha) = place(p, c, t, canvas, sw, sh);
        Some(Layer { tex, quad, alpha })
    }

    /// Paints the picture at `t`, fitted in the space left in `ui`; returns where (the canvas).
    pub fn paint(&self, ui: &mut Ui, p: &Project, t: f64) -> Rect {
        let avail = ui.available_rect_before_wrap();
        ui.allocate_rect(avail, eframe::egui::Sense::hover());
        let canvas = fit_canvas(avail, p.width as f32, p.height as f32);
        let painter = ui.painter().with_clip_rect(canvas);
        painter.rect_filled(canvas, 0.0, Color32::BLACK);
        let full = rect_poly(canvas);
        let list = draw_list(p, t);
        let mut skip = 0;
        if let (Some(top), Some((_, tex, n))) = (blend_top(&list), &self.stack) {
            if *n == top + 1 {
                let mut mesh = Mesh::with_texture(tex.id());
                mesh.add_rect_with_uv(canvas, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                painter.add(mesh);
                skip = *n;
            }
        }
        for item in list.into_iter().skip(skip) {
            match item {
                Item::Clip(c) => if let Some(l) = self.layer(p, c, t, canvas) { draw(&painter, &l, &full) },
                Item::Span(s) => {
                    if let Some((_, tex)) = self.trans.get(&(s.a, s.b)) {
                        let mut mesh = Mesh::with_texture(tex.id());
                        mesh.add_rect_with_uv(canvas, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                        painter.add(mesh);
                        continue;
                    }
                    // Composite not computed yet (first frame of the window): show A, else B, as is.
                    let clips = &p.tracks[s.track].clips;
                    if let Some(l) = [s.a, s.b].iter().filter_map(|id| clips.iter().find(|c| c.id == *id)).find_map(|c| self.layer(p, c, t, canvas)) {
                        draw(&painter, &l, &full);
                    }
                }
            }
        }
        canvas
    }
}

/// Index in `list` of the topmost clip drawn with a blend mode.
fn blend_top(list: &[Item]) -> Option<usize> {
    list.iter().rposition(|it| matches!(it, Item::Clip(c) if c.blend != BlendMode::Normal))
}

/// Mixes `layer` (premultiplied, transparent around the picture) into `base` with mode `m`: the
/// colour is the mode's mix of both, laid over `base` through the layer's alpha (like the export).
pub fn blend_into(base: &mut Canvas, layer: &Canvas, m: BlendMode) {
    use rayon::prelude::*;
    base.px.par_iter_mut().zip(layer.px.par_iter()).for_each(|(b, l)| {
        let la = l[3] as u32;
        if la == 0 { return; }
        let lc = compose::unpremul(*l);
        let bc = compose::unpremul(*b);
        let mut out = [0u8; 4];
        for i in 0..3 {
            let mixed = m.mix(bc[i], lc[i]) as u32;
            out[i] = ((bc[i] as u32 * (255 - la) + mixed * la + 127) / 255) as u8;
        }
        out[3] = (b[3] as u32 + la - (b[3] as u32 * la + 127) / 255).min(255) as u8;
        *b = compose::premul(out);
    });
}

/// Draw layer `l` clipped to the convex polygon `clip` (canvas coords).
fn draw(painter: &eframe::egui::Painter, l: &Layer, clip: &[Pos2]) {
    let a = l.alpha.clamp(0.0, 1.0);
    if a <= 0.0 { return; }
    let poly = clip_poly(&l.quad, clip);
    if poly.len() < 3 { return; }
    let mut mesh = Mesh::with_texture(l.tex);
    let col = Color32::WHITE.gamma_multiply(a);
    for &pt in &poly { mesh.vertices.push(epaint::Vertex { pos: pt, uv: quad_uv(&l.quad, pt), color: col }); }
    for i in 1..poly.len() as u32 - 1 { mesh.add_triangle(0, i, i + 1); }
    painter.add(mesh);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Transition, TransitionKind};

    /// Thirds at 1/3 and 2/3 of the picture, safe areas centred at 90 % and 80 %, whatever the canvas.
    #[test]
    fn framing_guides() {
        let canvas = Rect::from_min_size(pos2(100.0, 50.0), vec2(960.0, 540.0));
        let g = guides(canvas);
        assert_eq!(g.thirds[0], [pos2(420.0, 50.0), pos2(420.0, 590.0)]);
        assert_eq!(g.thirds[1][0].x, 740.0);
        assert_eq!(g.thirds[2], [pos2(100.0, 230.0), pos2(1060.0, 230.0)]);
        assert_eq!(g.thirds[3][0].y, 410.0);
        assert_eq!(g.centre, pos2(580.0, 320.0));
        assert_eq!(g.action, Rect::from_min_max(pos2(148.0, 77.0), pos2(1012.0, 563.0)));
        assert_eq!(g.title, Rect::from_min_max(pos2(196.0, 104.0), pos2(964.0, 536.0)));
        // Same guides in a fitted vertical (9:16) picture.
        let v = fit_canvas(Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 400.0)), 1080.0, 1920.0);
        let g = guides(v);
        assert!((g.title.width() - v.width() * 0.8).abs() < 1e-3 && (g.title.center() - v.center()).length() < 1e-3);
    }

    /// A click picks the topmost picture actually under the pointer: a title only on its text, a
    /// cropped picture only inside the crop, never a locked track.
    #[test]
    fn pick_under_pointer() {
        let mut p = Project::default();
        let canvas = Rect::from_min_size(pos2(0.0, 0.0), vec2(960.0, 540.0));
        p.media.push(Media { id: 9, name: "v".into(), path: "v.mp4".into(), kind: MediaType::Video, duration: 10.0, width: 1920, height: 1080, has_audio: false });
        p.tracks[1].clips.push(Clip { id: 1, media_id: Some(9), out: 10.0, ..Default::default() });
        let mut t = Title::new("Bonjour");
        t.size = 100.0;
        p.tracks[0].clips.push(Clip { id: 2, out: 10.0, title: Some(t), y: -300.0, ..Default::default() });
        // The text sits 150 points above the centre (300 project pixels at half size).
        assert_eq!(pick(&p, 1.0, canvas, pos2(480.0, 120.0)), Some(2));
        // Elsewhere the title's frame is transparent: the video below is picked.
        assert_eq!(pick(&p, 1.0, canvas, pos2(480.0, 400.0)), Some(1));
        assert_eq!(pick(&p, 1.0, canvas, pos2(100.0, 120.0)), Some(1));
        // Outside the picture (a 4:3 video pillarboxed in 16:9): nothing.
        p.media[0].width = 1440;
        assert_eq!(pick(&p, 1.0, canvas, pos2(40.0, 400.0)), None);
        // Cropped borders are transparent.
        p.media[0].width = 1920;
        p.tracks[1].clips[0].effects.crop = [0.25, 0.0, 0.0, 0.0];
        assert_eq!(pick(&p, 1.0, canvas, pos2(100.0, 400.0)), None);
        assert_eq!(pick(&p, 1.0, canvas, pos2(300.0, 400.0)), Some(1));
        let (q, centre) = outline(&p, &p.tracks[1].clips[0], 1.0, canvas);
        assert_eq!((q[0], q[2], centre), (pos2(240.0, 0.0), pos2(960.0, 540.0), pos2(480.0, 270.0)));
        // Locked: not picked; after the clip ends: nothing either.
        p.tracks[0].locked = true;
        assert_eq!(pick(&p, 1.0, canvas, pos2(480.0, 120.0)), Some(1));
        assert_eq!(pick(&p, 11.0, canvas, pos2(480.0, 270.0)), None);
        // A shape is picked inside its box only, scaled and moved with the clip.
        let mut s = Clip { id: 3, out: 10.0, shape: Some(Shape::new(crate::model::ShapeKind::Rectangle)), x: 400.0, scale: 0.5, ..Default::default() };
        s.shape.as_mut().unwrap().stroke = 0.0;
        p.tracks[0].locked = false;
        p.tracks[0].clips = vec![s];
        // Box 420 x 260 at half scale = 105 x 65 points, centred 200 points right of the centre.
        assert_eq!(pick(&p, 1.0, canvas, pos2(680.0 + 50.0, 270.0)), Some(3));
        assert_eq!(pick(&p, 1.0, canvas, pos2(680.0 + 56.0, 270.0)), Some(1));
    }

    #[test]
    fn drag_math() {
        // 2 project pixels per point; 100 points right, 3 down from (0, 0) sticks to the horizontal centre line.
        assert_eq!(drag_offset(0.0, 0.0, vec2(100.0, 3.0), 2.0, 6.0), (200.0, 0.0, [false, true]));
        assert_eq!(drag_offset(0.0, 0.0, vec2(100.0, 3.0), 2.0, 0.0), (200.0, 6.0, [false, false]));
        assert_eq!(drag_offset(50.0, 10.0, vec2(-24.0, 0.0), 2.0, 6.0), (0.0, 0.0, [true, true]));
        assert_eq!(drag_scale(1.0, 100.0, 150.0), 1.5);
        assert_eq!(drag_scale(1.0, 100.0, 0.0), 0.01);
    }

    #[test]
    fn contain_fit() {
        let canvas = Rect::from_min_size(pos2(0.0, 0.0), vec2(960.0, 540.0));
        // 4:3 source in 16:9 project: full height, pillarboxed.
        let r = layer_rect(canvas, 1920.0, 1080.0, 640.0, 480.0, 1.0, 0.0, 0.0);
        assert!((r.height() - 540.0).abs() < 1e-3 && (r.width() - 720.0).abs() < 1e-3);
        // Scale 0.5 and offset 200 project px = 100 canvas px.
        let r = layer_rect(canvas, 1920.0, 1080.0, 1920.0, 1080.0, 0.5, 200.0, 0.0);
        assert!((r.width() - 480.0).abs() < 1e-3 && (r.center().x - 580.0).abs() < 1e-3);
    }

    #[test]
    fn layer_order() {
        let mut p = Project::default();
        let mk = |id, title: bool| Clip { id, media_id: None, start: 0.0, input: 0.0, out: 5.0, volume: 1.0, fade_in: 0.0, fade_out: 0.0, speed: 1.0, scale: 1.0, x: 0.0, y: 0.0, opacity: 1.0,
            title: title.then(|| Title { outline: 0.0, outline_color: [0, 0, 0, 255], shadow: false, content: "a".into(), size: 10.0, color: [255; 4], background: [0; 4], font: "Arial".into(), ..Title::new("") }), ..Default::default() };
        p.tracks[0].clips.push(mk(1, true));
        p.tracks[1].clips.push(mk(2, true));
        let ids: Vec<u64> = layers_at(&p, 1.0).iter().map(|(_, c)| c.id).collect();
        assert_eq!(ids, vec![2, 1]); // V1 (bottom) first, V2 on top
        assert!(layers_at(&p, 5.0).is_empty());
        p.tracks[0].hidden = true;
        assert_eq!(layers_at(&p, 1.0).len(), 1);
    }

    #[test]
    fn transition_window_layers() {
        let mut p = Project::default();
        let mk = |id, start| Clip { id, start, out: 2.0, shape: Some(Shape::new(crate::model::ShapeKind::Rectangle)), ..Default::default() };
        let mut a = mk(1, 0.0);
        a.transition = Some(Transition { kind: TransitionKind::Fade, duration: 1.0 });
        p.tracks[1].clips = vec![a, mk(2, 2.0)];
        p.tracks[0].clips = vec![mk(3, 0.0)];
        let ids = |t| layers_at(&p, t).iter().map(|(_, c)| c.id).collect::<Vec<_>>();
        assert_eq!(ids(1.0), vec![1, 3]);
        assert_eq!(ids(1.7), vec![1, 2, 3]);
        assert_eq!(ids(2.3), vec![1, 2]);
        assert_eq!(ids(2.6), vec![2]);
        assert!(p.tracks[1].clips[1].contains(2.3) && !p.tracks[1].clips[0].contains(2.3));
        // The window is drawn once, below V2.
        let l = draw_list(&p, 1.7);
        assert!(l.len() == 2 && matches!(l[0], Item::Span(s) if s.a == 1 && s.b == 2) && matches!(l[1], Item::Clip(c) if c.id == 3));
        // Frame grid: 1 s window at 30 fps, A at 1.5..2.5.
        let s = p.transitions()[0];
        assert_eq!(xfade_p(&p, &s, 1.5), 1.0);
        assert_eq!(xfade_p(&p, &s, 2.0), 0.5);
        assert_eq!(xfade_p(&p, &s, 2.5), 0.0);
        assert_eq!(xfade_p(&p, &s, 1.5 + 3.0 / 30.0), 1.0 - 3.0f32 / 30.0);
    }

    #[test]
    fn geometry() {
        let r = Rect::from_min_max(pos2(0.0, 0.0), pos2(10.0, 10.0));
        let q = rotated_quad(r, 90.0);
        // Clockwise: top-left corner goes to top-right.
        assert!((q[0] - pos2(10.0, 0.0)).length() < 1e-4);
        assert!((quad_uv(&q, pos2(10.0, 0.0)) - pos2(0.0, 0.0)).length() < 1e-4);
        assert!((quad_uv(&q, pos2(5.0, 5.0)) - pos2(0.5, 0.5)).length() < 1e-4);
        let half = clip_poly(&rect_poly(r), &rect_poly(Rect::from_min_max(pos2(5.0, -5.0), pos2(20.0, 20.0))));
        let xs: Vec<f32> = half.iter().map(|p| p.x).collect();
        assert!(xs.iter().all(|&x| (5.0 - 1e-4..=10.0 + 1e-4).contains(&x)) && half.len() == 4);
        assert!(clip_poly(&rect_poly(r), &rect_poly(Rect::from_min_max(pos2(20.0, 20.0), pos2(30.0, 30.0)))).is_empty());
    }

    #[test]
    fn cpu_layer_matches_gpu_geometry() {
        // A 4x2 picture scaled 0.5 and moved right: CPU drawing lands where the GPU quad is.
        let mut p = Project::default();
        p.width = 16; p.height = 8;
        p.media.push(Media { id: 7, name: "i".into(), path: "i".into(), kind: MediaType::Image, duration: 0.0, width: 4, height: 2, has_audio: false });
        let c = Clip { id: 1, media_id: Some(7), out: 1.0, scale: 0.5, x: 4.0, ..Default::default() };
        let f = Pic::from_straight(4, 2, &[255u8, 0, 0, 255].repeat(8));
        let mut cv = Canvas::new(16, 8);
        draw_clip(&mut cv, &p, &c, 0.5, &f);
        let lit: Vec<(usize, usize)> = (0..8).flat_map(|y| (0..16).map(move |x| (x, y))).filter(|&(x, y)| cv.px[y * 16 + x][3] > 0).collect();
        let (q, _) = place(&p, &c, 0.5, Rect::from_min_size(Pos2::ZERO, vec2(16.0, 8.0)), 4.0, 2.0);
        assert_eq!((q[0], q[2]), (pos2(8.0, 2.0), pos2(16.0, 6.0)));
        assert_eq!(lit.len(), 8 * 4);
        assert!(lit.iter().all(|&(x, y)| (8..16).contains(&x) && (2..6).contains(&y)));
    }

    /// Time of one transition composite at preview size (cargo test --release -- bench_composite --ignored --nocapture).
    #[test]
    #[ignore]
    fn bench_composite() {
        let mut p = Project::default();
        p.media.push(Media { id: 7, name: "v".into(), path: "v".into(), kind: MediaType::Video, duration: 9.0, width: 1920, height: 1080, has_audio: false });
        let mk = |id, start, scale| Clip { id, media_id: Some(7), start, out: 4.0, scale, ..Default::default() };
        p.tracks[1].clips = vec![mk(1, 0.0, 1.0), mk(2, 4.0, 1.0)];
        p.tracks[1].clips[0].transition = Some(Transition { kind: TransitionKind::Fade, duration: 1.0 });
        let s = p.transitions()[0];
        let f = Frame { width: 960, height: 540, rgba: (0..960 * 540 * 4).map(|i| (i * 7 % 251) as u8 | 0).collect::<Vec<u8>>().chunks(4).flat_map(|c| [c[0], c[1], c[2], 255]).collect() };
        let pic = Pic::from_straight(960, 540, &f.rgba);
        let time = |label: &str, run: &mut dyn FnMut()| {
            run();
            let t0 = std::time::Instant::now();
            for _ in 0..20 { run(); }
            eprintln!("{label} : {:.2} ms", t0.elapsed().as_secs_f64() * 1000.0 / 20.0);
        };
        let mut bufs = TransBufs::default();
        for kind in [TransitionKind::Fade, TransitionKind::Dissolve, TransitionKind::Radial, TransitionKind::ZoomIn] {
            p.tracks[1].clips[0].transition = Some(Transition { kind, duration: 1.0 });
            let s = p.transitions()[0];
            time(&format!("{kind:?} 1:1"), &mut || { let _ = transition_into(&mut bufs, &p, &s, 3.9, 960, 540, |_| Some(&pic)); });
        }
        p.tracks[1].clips[0].scale = 0.7;
        p.tracks[1].clips[0].rotation = 10.0;
        time("Fade pivoté", &mut || { let _ = transition_into(&mut bufs, &p, &s, 3.9, 960, 540, |_| Some(&pic)); });
        time("frame_to_image", &mut || { let _ = crate::app::frame_to_image(&f); });
        time("Pic::from_straight", &mut || { let _ = Pic::from_straight(960, 540, &f.rgba); });
        let q = [[0.0, 0.0], [960.0, 0.0], [960.0, 540.0], [0.0, 540.0]];
        let mut cv = Canvas::new(960, 540);
        time("draw 1:1", &mut || compose::draw(&mut cv, &pic, q, 1.0));
        time("draw 1:1 alpha", &mut || compose::draw(&mut cv, &pic, q, 0.5));
        let (a, b) = (pic.cv.clone(), pic.cv.clone());
        time("xfade Fade", &mut || { let _ = compose::xfade(TransitionKind::Fade, 0.4, &a, &b); });
        time("xfade Dissolve", &mut || { let _ = compose::xfade(TransitionKind::Dissolve, 0.4, &a, &b); });
        time("xfade WipeLeft", &mut || { let _ = compose::xfade(TransitionKind::WipeLeft, 0.4, &a, &b); });
    }

    #[test]
    fn slot_keeps_latest_only() {
        let s = Slot::default();
        let m = Media { id: 1, name: "a".into(), path: "a".into(), kind: MediaType::Video, duration: 1.0, width: 1, height: 1, has_audio: false };
        assert!(s.put((m.clone(), 0.1, (1, 1), String::new())));
        assert!(!s.put((m.clone(), 0.2, (1, 2), String::new())));
        assert!(!s.put((m.clone(), 0.3, (1, 3), String::new())));
        assert_eq!(s.next().unwrap().2, (1, 3));
        assert!(s.next().is_none());
        assert!(s.put((m, 0.4, (1, 4), String::new())));
    }

    #[test]
    fn source_time_clamped() {
        let mut p = Project::default();
        p.media.push(Media { id: 7, name: "v".into(), path: "v".into(), kind: MediaType::Video, duration: 3.0, width: 10, height: 10, has_audio: false });
        let c = Clip { id: 1, media_id: Some(7), start: 1.0, input: 0.5, out: 2.9, ..Default::default() };
        assert_eq!(src_time(&p, &c, 0.0), 0.0);
        assert!(src_time(&p, &c, 10.0) < 3.0);
        assert_eq!(frame_key(&p, &c, 2.0).0, 7); // neutral effects keep the media id
    }
}
