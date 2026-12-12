//! Title rendering, shared by preview and export.
use crate::media::Frame;
use crate::model::{AnimKind, TextAlign, Title};
use ab_glyph::{Font, FontArc, PxScale, ScaleFont, point};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// Font names offered in the UI (Windows fonts).
pub const FONTS: [&str; 5] = ["Arial", "Segoe UI", "Times New Roman", "Courier New", "Impact"];

/// Font file used when a family is missing.
#[cfg(not(target_os = "macos"))]
const FALLBACK: &str = "arial.ttf";
#[cfg(target_os = "macos")]
const FALLBACK: &str = "Arial.ttf";

/// macOS font file of family `name` in a style (Segoe UI does not exist there: Arial stands in).
#[cfg(target_os = "macos")]
fn font_file(name: &str, bold: bool, italic: bool) -> Option<&'static str> {
    let files: [&str; 4] = match name {
        "Times New Roman" => ["Times New Roman.ttf", "Times New Roman Bold.ttf", "Times New Roman Italic.ttf", "Times New Roman Bold Italic.ttf"],
        "Courier New" => ["Courier New.ttf", "Courier New Bold.ttf", "Courier New Italic.ttf", "Courier New Bold Italic.ttf"],
        "Impact" => ["Impact.ttf", "", "", ""],
        _ => ["Arial.ttf", "Arial Bold.ttf", "Arial Italic.ttf", "Arial Bold Italic.ttf"],
    };
    Some(files[bold as usize + 2 * italic as usize]).filter(|f| !f.is_empty())
}

/// Windows font file of family `name` in a style; None when the family has no such file (Impact is regular only).
#[cfg(not(target_os = "macos"))]
fn font_file(name: &str, bold: bool, italic: bool) -> Option<&'static str> {
    let files: [&str; 4] = match name {
        "Segoe UI" => ["segoeui.ttf", "segoeuib.ttf", "segoeuii.ttf", "segoeuiz.ttf"],
        "Times New Roman" => ["times.ttf", "timesbd.ttf", "timesi.ttf", "timesbi.ttf"],
        "Courier New" => ["cour.ttf", "courbd.ttf", "couri.ttf", "courbi.ttf"],
        "Impact" => ["impact.ttf", "", "", ""],
        _ => ["arial.ttf", "arialbd.ttf", "ariali.ttf", "arialbi.ttf"],
    };
    Some(files[bold as usize + 2 * italic as usize]).filter(|f| !f.is_empty())
}

fn load_file(file: &str) -> Option<FontArc> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<FontArc>>>> = OnceLock::new();
    let mut c = CACHE.get_or_init(Default::default).lock().ok()?;
    c.entry(file.to_string())
        .or_insert_with(|| {
            #[cfg(target_os = "macos")]
            let dirs = [std::path::PathBuf::from("/System/Library/Fonts/Supplemental"), std::path::PathBuf::from("/Library/Fonts")];
            #[cfg(not(target_os = "macos"))]
            let dirs = [std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into()).join("Fonts")];
            dirs.iter().find_map(|d| std::fs::read(d.join(file)).ok()).and_then(|d| FontArc::try_from_vec(d).ok())
        })
        .clone()
}

#[cfg(test)]
fn load_font(name: &str) -> Option<FontArc> { font_file(name, false, false).and_then(load_file) }

/// Font of a title: the styled file when Windows has it, else the regular file with the style
/// drawn by hand. Returns (font, synthetic bold, synthetic italic).
fn title_font(name: &str, bold: bool, italic: bool) -> Option<(FontArc, bool, bool)> {
    if let Some(f) = font_file(name, bold, italic).and_then(load_file) { return Some((f, false, false)); }
    let f = font_file(name, false, false).and_then(load_file).or_else(|| load_file(FALLBACK))?;
    Some((f, bold, italic))
}

/// Slant of hand-drawn italics: horizontal shift per pixel above the baseline.
const SLANT: f32 = 0.2;

fn blend(dst: &mut [u8], src: [u8; 4], cov: f32) {
    let sa = src[3] as f32 / 255.0 * cov.clamp(0.0, 1.0);
    if sa <= 0.0 { return; }
    let da = dst[3] as f32 / 255.0;
    let oa = sa + da * (1.0 - sa);
    for i in 0..3 {
        let c = (src[i] as f32 * sa + dst[i] as f32 * da * (1.0 - sa)) / oa;
        dst[i] = c.round().clamp(0.0, 255.0) as u8;
    }
    dst[3] = (oa * 255.0).round() as u8;
}

/// Annotation shape on a transparent w x h frame, centered. Sizes scale by h / project_h.
pub fn render_shape(s: &crate::model::Shape, w: u32, h: u32, project_h: u32) -> Frame {
    use crate::model::ShapeKind;
    let (w, h) = (w.max(1), h.max(1));
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let k = h as f32 / project_h.max(1) as f32;
    let (hw, hh) = ((s.w * k / 2.0).max(0.5), (s.h * k / 2.0).max(0.5));
    let st = (s.stroke * k).max(0.0);
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let sd_box = |px: f32, py: f32, bx: f32, by: f32, r: f32| {
        let (qx, qy) = (px.abs() - bx + r, py.abs() - by + r);
        (qx.max(0.0).hypot(qy.max(0.0))) + qx.max(qy).min(0.0) - r
    };
    // Arrow: shaft from the left edge, head (full height) on the right.
    let head = (hh * 2.0).min(hw * 2.0 * 0.45);
    let tri = [(hw, 0.0f32), (hw - head, -hh), (hw - head, hh)];
    let edge = |px: f32, py: f32, a: (f32, f32), b: (f32, f32)| {
        let (ex, ey) = (b.0 - a.0, b.1 - a.1);
        let l = ex.hypot(ey).max(1e-6);
        ((px - a.0) * ey - (py - a.1) * ex) / l
    };
    let pad = st + 2.0;
    let x0 = (cx - hw - pad).floor().max(0.0) as u32;
    let x1 = ((cx + hw + pad).ceil().max(0.0) as u32).min(w);
    let y0 = (cy - hh - pad).floor().max(0.0) as u32;
    let y1 = ((cy + hh + pad).ceil().max(0.0) as u32).min(h);
    for y in y0..y1 {
        for x in x0..x1 {
            let (px, py) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let i = ((y * w + x) * 4) as usize;
            let (fill_sd, stroke_sd) = match s.kind {
                ShapeKind::Rectangle | ShapeKind::Highlight => {
                    let r = if s.kind == ShapeKind::Highlight { hw.min(hh) * 0.25 } else { 0.0 };
                    let d = sd_box(px, py, hw, hh, r);
                    (d, d.abs() - st / 2.0)
                }
                ShapeKind::Ellipse => {
                    let k0 = (px / hw).hypot(py / hh);
                    let k1 = (px / (hw * hw)).hypot(py / (hh * hh)).max(1e-6);
                    let d = k0 * (k0 - 1.0) / k1;
                    (d, d.abs() - st / 2.0)
                }
                ShapeKind::Arrow => {
                    // Head (convex triangle) union shaft (round-capped segment).
                    let ctr = ((tri[0].0 + tri[1].0 + tri[2].0) / 3.0, 0.0);
                    let sg = if edge(ctr.0, ctr.1, tri[0], tri[1]) > 0.0 { -1.0 } else { 1.0 };
                    let t = (sg * edge(px, py, tri[0], tri[1])).max(sg * edge(px, py, tri[1], tri[2])).max(sg * edge(px, py, tri[2], tri[0]));
                    let (ax, bx) = (-hw + st / 2.0, hw - head + 1.0);
                    let qx = px.clamp(ax.min(bx), bx.max(ax));
                    let shaft = (px - qx).hypot(py) - st.max(1.0) / 2.0;
                    (f32::INFINITY, t.min(shaft))
                }
            };
            let cov = |d: f32| (0.5 - d).clamp(0.0, 1.0);
            if s.fill[3] > 0 && fill_sd.is_finite() { blend(&mut rgba[i..i + 4], s.fill, cov(fill_sd)); }
            if st > 0.0 || s.kind == ShapeKind::Arrow { blend(&mut rgba[i..i + 4], s.color, cov(stroke_sd)); }
        }
    }
    Frame { width: w, height: h, rgba }
}

/// Transparent frame of w x h with the text block centered (lines aligned left, center or right
/// inside it). `title.size` is in pixels of a frame `project_h` high.
/// Width of one line of text, kerning included.
fn line_width<F: Font, S: ScaleFont<F>>(sf: &S, line: &str) -> f32 { line_width_sp(sf, line, 0.0) }

fn line_width_sp<F: Font, S: ScaleFont<F>>(sf: &S, line: &str, sp: f32) -> f32 {
    let mut x = sp * line.chars().count().saturating_sub(1) as f32;
    let mut prev = None;
    for ch in line.chars() {
        let id = sf.glyph_id(ch);
        if let Some(p) = prev { x += sf.kern(p, id); }
        x += sf.h_advance(id);
        prev = Some(id);
    }
    x
}

/// Size in project pixels of the text block `render` draws centred on the frame: the background box
/// when there is one, else the lines with the outline and a small margin. None without a font.
pub fn text_box(title: &Title) -> Option<(f32, f32)> {
    let (font, _, fake_italic) = title_font(&title.font, title.bold, title.italic)?;
    let em = title.size.max(1.0);
    let upem = font.units_per_em().unwrap_or(1000.0);
    let sf = font.as_scaled(PxScale::from(em * font.height_unscaled() / upem));
    let lines: Vec<&str> = title.content.split('\n').map(|l| l.trim_end_matches('\r')).collect();
    let indent = if title.bullets { em * 1.3 } else { 0.0 };
    let label_w = if title.label.is_empty() { 0.0 } else { line_width(&font.as_scaled(PxScale::from(em * 0.62 * font.height_unscaled() / upem)), &title.label) };
    let block_w = (lines.iter().map(|l| line_width_sp(&sf, l, title.spacing)).fold(0.0, f32::max) + indent).max(label_w);
    let block_h = em * if title.bullets { 1.45 } else { 1.2 } * lines.len() as f32 + if title.label.is_empty() { 0.0 } else { em * 1.05 };
    let boxed = title.background[3] > 0 || (title.border[3] > 0 && title.border_width > 0.0);
    let pad = if boxed { if title.radius > 0.0 { em * 0.55 } else { em * 0.3 } } else { title.outline.max(0.0) + em * 0.1 };
    let lean = if fake_italic { block_h * SLANT } else { 0.0 };
    Some((block_w + lean + 2.0 * pad, block_h + 2.0 * pad))
}

/// Coverage of a rounded rectangle (centre, half size, radius) at pixel centre (x, y), antialiased.
fn round_rect_cov(x: f32, y: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let r = r.min(hw).min(hh).max(0.0);
    let qx = (x - cx).abs() - (hw - r);
    let qy = (y - cy).abs() - (hh - r);
    let out = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r;
    (0.5 - out).clamp(0.0, 1.0)
}

/// Distance from p to the segment a-b.
fn seg_dist(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (vx, vy, wx, wy) = (b.0 - a.0, b.1 - a.1, p.0 - a.0, p.1 - a.1);
    let k = ((wx * vx + wy * vy) / (vx * vx + vy * vy).max(1e-6)).clamp(0.0, 1.0);
    ((wx - vx * k).powi(2) + (wy - vy * k).powi(2)).sqrt()
}

/// Draws a line of text straight into the picture (label lines: no outline or shadow).
fn draw_line(rgba: &mut [u8], w: u32, h: u32, font: &FontArc, scale: PxScale, x: f32, base: f32, text: &str, color: [u8; 4], alpha: f32) {
    let sf = font.as_scaled(scale);
    let (mut x, mut prev) = (x, None);
    for ch in text.chars() {
        let id = sf.glyph_id(ch);
        if let Some(p) = prev { x += sf.kern(p, id); }
        let g = id.with_scale_and_position(scale, point(x, base));
        x += sf.h_advance(id);
        prev = Some(id);
        if let Some(o) = font.outline_glyph(g) {
            let b = o.px_bounds();
            o.draw(|gx, gy, c| {
                let (px, py) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
                if px >= 0 && py >= 0 && (px as u32) < w && (py as u32) < h && c > 0.0 {
                    let i = ((py as u32 * w + px as u32) * 4) as usize;
                    blend(&mut rgba[i..i + 4], color, c * alpha);
                }
            });
        }
    }
}

/// What the animation shows at its moment: letters typed (all lines together), or for each line its opacity.
struct Reveal { chars: usize, line_alpha: Vec<f32>, cursor: bool }

/// Letters animation: opacity of letter number i (counted over all lines).
fn letter_alpha(title: &Title, i: usize) -> f32 {
    match title.anim {
        Some(a) if a.kind == AnimKind::Letters => match a.at {
            Some(t) => ((t - a.start - i as f32 * a.duration.max(0.0)) / 0.25).clamp(0.0, 1.0),
            None => 1.0,
        },
        _ => 1.0,
    }
}

fn reveal(title: &Title, lines: &[&str]) -> Reveal {
    let total: usize = lines.iter().map(|l| l.chars().count()).sum();
    let full = Reveal { chars: total, line_alpha: vec![1.0; lines.len()], cursor: false };
    let Some(a) = title.anim else { return full };
    let Some(t) = a.at else { return full };
    let u = t - a.start;
    match a.kind {
        AnimKind::Typewriter => {
            let k = if a.duration > 0.0 { (u / a.duration).clamp(0.0, 1.0) } else if u >= 0.0 { 1.0 } else { 0.0 };
            let blink = (t * 4.0).floor() as i64 % 2 == 0;
            Reveal { chars: (total as f32 * k).floor() as usize, line_alpha: vec![1.0; lines.len()], cursor: a.cursor && blink && u < a.duration + 0.4 }
        }
        AnimKind::Letters | AnimKind::Counter => full,
        AnimKind::Lines => Reveal {
            chars: total,
            line_alpha: (0..lines.len()).map(|i| ((u - i as f32 * a.duration.max(0.0)) / 0.2).clamp(0.0, 1.0)).collect(),
            cursor: false,
        },
    }
}

/// Counter animation: the first number of the text counts up from 0 (same decimals).
fn counter_text(title: &Title) -> Option<String> {
    let a = title.anim.filter(|a| a.kind == AnimKind::Counter)?;
    let t = a.at?;
    let s = &title.content;
    let start = s.find(|c: char| c.is_ascii_digit())?;
    let len = s[start..].find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).unwrap_or(s.len() - start);
    let num = &s[start..start + len];
    let dec = num.rfind(['.', ',']).map_or(0, |p| num.len() - p - 1);
    let target: f64 = num.replace(',', ".").parse().ok()?;
    let k = if a.duration > 0.0 { ((t - a.start) / a.duration).clamp(0.0, 1.0) } else if t >= a.start { 1.0 } else { 0.0 };
    let k = 1.0 - (1.0 - k as f64).powi(3);
    let mut v = format!("{:.*}", dec, target * k);
    if num.contains(',') { v = v.replace('.', ","); }
    Some(format!("{}{}{}", &s[..start], v, &s[start + len..]))
}

/// Box blur (3 passes, radius r) of a mask region, returned with its bounds.
fn blur_region(src: &[f32], wi: i32, hi: i32, (sx0, sy0, sx1, sy1): (i32, i32, i32, i32), off: i32, br: i32) -> (Vec<f32>, (i32, i32, i32, i32)) {
    let m = br * 3 + off.abs();
    let (x0, y0, x1, y1) = ((sx0 - m).max(0), (sy0 - m).max(0), (sx1 + m).min(wi - 1), (sy1 + m).min(hi - 1));
    let (rw, rh) = ((x1 - x0 + 1) as usize, (y1 - y0 + 1) as usize);
    let mut buf = vec![0f32; rw * rh];
    for y in y0..=y1 { for x in x0..=x1 {
        let (ox, oy) = (x - off, y - off);
        if ox >= 0 && oy >= 0 && ox < wi && oy < hi { buf[(y - y0) as usize * rw + (x - x0) as usize] = src[(oy * wi + ox) as usize]; }
    }}
    let mut tmp = vec![0f32; rw * rh];
    let n = (2 * br + 1) as f32;
    for _ in 0..3 {
        for y in 0..rh { let mut acc = 0.0;
            for x in 0..(rw as i32 + br) {
                if (x as usize) < rw { acc += buf[y * rw + x as usize]; }
                let o = x - 2 * br - 1; if o >= 0 && (o as usize) < rw { acc -= buf[y * rw + o as usize]; }
                let c = x - br; if c >= 0 && (c as usize) < rw { tmp[y * rw + c as usize] = acc / n; }
            }
        }
        for x in 0..rw { let mut acc = 0.0;
            for y in 0..(rh as i32 + br) {
                if (y as usize) < rh { acc += tmp[y as usize * rw + x]; }
                let o = y - 2 * br - 1; if o >= 0 && (o as usize) < rh { acc -= tmp[o as usize * rw + x]; }
                let c = y - br; if c >= 0 && (c as usize) < rh { buf[c as usize * rw + x] = acc / n; }
            }
        }
    }
    (buf, (x0, y0, x1, y1))
}

pub fn render(title: &Title, w: u32, h: u32, project_h: u32) -> Frame {
    let counted = counter_text(title);
    let shown;
    let title = if let Some(c) = counted { shown = Title { content: c, ..title.clone() }; &shown } else { title };
    let (w, h) = (w.max(1), h.max(1));
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let k = h as f32 / project_h.max(1) as f32;
    let em = (title.size * k).max(1.0);
    let Some((font, fake_bold, fake_italic)) = title_font(&title.font, title.bold, title.italic) else { return Frame { width: w, height: h, rgba } };
    // ab_glyph scales by ascent-descent; convert the em size (CSS px) into that.
    let upem = font.units_per_em().unwrap_or(1000.0);
    let scale = PxScale::from(em * font.height_unscaled() / upem);
    let sf = font.as_scaled(scale);
    let lines: Vec<&str> = title.content.split('\n').map(|l| l.trim_end_matches('\r')).collect();
    let line_h = if title.bullets { em * 1.45 } else { em * 1.2 };
    let indent = if title.bullets { em * 1.3 } else { 0.0 };
    let label_scale = PxScale::from(em * 0.62 * font.height_unscaled() / upem);
    let label_w = if title.label.is_empty() { 0.0 } else { line_width(&font.as_scaled(label_scale), &title.label) };
    let label_h = if title.label.is_empty() { 0.0 } else { em * 1.05 };
    let sp = title.spacing * k;
    let widths: Vec<f32> = lines.iter().map(|l| line_width_sp(&sf, l, sp)).collect();
    let block_w = (widths.iter().cloned().fold(0.0, f32::max) + indent).max(label_w);
    let block_h = line_h * lines.len() as f32 + label_h;
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let top = cy - block_h / 2.0 + label_h;
    let rv = reveal(title, &lines);
    let boxed = title.background[3] > 0 || (title.border[3] > 0 && title.border_width > 0.0);
    if boxed && !title.content.trim().is_empty() {
        let pad = if title.radius > 0.0 { em * 0.55 } else { em * 0.3 };
        let (hw, hh) = (block_w / 2.0 + pad, block_h / 2.0 + pad);
        let r = title.radius * k;
        let bw = (title.border_width * k).max(0.0);
        let x0 = (cx - hw - 1.0).floor().max(0.0) as u32;
        let x1 = (cx + hw + 1.0).ceil().min(w as f32) as u32;
        let y0 = (cy - hh - 1.0).floor().max(0.0) as u32;
        let y1 = (cy + hh + 1.0).ceil().min(h as f32) as u32;
        for y in y0..y1 {
            for x in x0..x1 {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let outer = round_rect_cov(px, py, cx, cy, hw, hh, r);
                if outer <= 0.0 { continue; }
                let i = ((y * w + x) * 4) as usize;
                let inner = if bw > 0.0 && title.border[3] > 0 { round_rect_cov(px, py, cx, cy, hw - bw, hh - bw, (r - bw).max(0.0)) } else { outer };
                if title.background[3] > 0 { blend(&mut rgba[i..i + 4], title.background, inner); }
                if outer > inner { blend(&mut rgba[i..i + 4], title.border, outer - inner); }
            }
        }
    }
    let left = cx - block_w / 2.0;
    if !title.label.is_empty() {
        let lsf = font.as_scaled(label_scale);
        let base = top - label_h + (label_h - (lsf.ascent() - lsf.descent())) / 2.0 + lsf.ascent();
        draw_line(&mut rgba, w, h, &font, label_scale, left, base, &title.label, title.label_color, 1.0);
        if fake_bold { draw_line(&mut rgba, w, h, &font, label_scale, left + em * 0.02, base, &title.label, title.label_color, 1.0); }
    }
    if title.bullets {
        // Green disc with a dark check, on its own before the text so a line fades in as one.
        let rr = em * 0.42;
        for (li, a) in rv.line_alpha.iter().enumerate() {
            if *a <= 0.0 { continue; }
            let (bx, by) = (left + rr, top + line_h * (li as f32 + 0.5));
            let pop = rr * (0.6 + 0.4 * a);
            for y in ((by - rr - 1.0).max(0.0) as u32)..((by + rr + 1.0).min(h as f32) as u32) {
                for x in ((bx - rr - 1.0).max(0.0) as u32)..((bx + rr + 1.0).min(w as f32) as u32) {
                    let p = (x as f32 + 0.5, y as f32 + 0.5);
                    let d = ((p.0 - bx).powi(2) + (p.1 - by).powi(2)).sqrt();
                    let disc = (pop + 0.5 - d).clamp(0.0, 1.0);
                    if disc <= 0.0 { continue; }
                    let i = ((y * w + x) * 4) as usize;
                    blend(&mut rgba[i..i + 4], [60, 215, 140, 255], disc * a);
                    let s = pop / rr;
                    let (c1, c2, c3) = ((bx - 0.42 * rr * s, by), (bx - 0.1 * rr * s, by + 0.33 * rr * s), (bx + 0.45 * rr * s, by - 0.36 * rr * s));
                    let dd = seg_dist(p, c1, c2).min(seg_dist(p, c2, c3));
                    let check = (em * 0.065 + 0.5 - dd).clamp(0.0, 1.0);
                    if check > 0.0 { blend(&mut rgba[i..i + 4], [8, 30, 22, 255], check * disc * a); }
                }
            }
        }
    }
    let mut typed = 0usize;
    let mut cursor_at: Option<(f32, f32)> = None;
    // Glyph coverage mask, then shadow, outline and text are composited from it.
    let mut mask = vec![0f32; (w * h) as usize];
    let (mut bx0, mut by0, mut bx1, mut by1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    // Baseline of each line: vertically centered in its line box (like canvas textBaseline=middle).
    let text_h = sf.ascent() - sf.descent();
    for (li, line) in lines.iter().enumerate() {
        let base = top + line_h * li as f32 + (line_h - text_h) / 2.0 + sf.ascent();
        let mut x = match title.align {
            TextAlign::Left => cx - block_w / 2.0 + indent,
            TextAlign::Center => cx - widths[li] / 2.0 + indent / 2.0,
            TextAlign::Right => cx + block_w / 2.0 - widths[li],
        };
        let alpha = rv.line_alpha[li];
        let mut prev = None;
        if typed <= rv.chars && rv.chars <= typed + line.chars().count() { cursor_at = Some((x, base)); }
        for ch in line.chars() {
            if typed >= rv.chars || alpha <= 0.0 { typed += 1; continue; }
            typed += 1;
            let la = letter_alpha(title, typed - 1);
            let id = sf.glyph_id(ch);
            if let Some(p) = prev { x += sf.kern(p, id); }
            let drop = (1.0 - la) * em * 0.45;
            let g = id.with_scale_and_position(scale, point(x, base - drop));
            x += sf.h_advance(id) + sp;
            prev = Some(id);
            if typed == rv.chars { cursor_at = Some((x, base)); }
            if let Some(o) = font.outline_glyph(g) {
                let b = o.px_bounds();
                let c_alpha = alpha * la;
                o.draw(|gx, gy, c| {
                    let c = c * c_alpha;
                    let py = b.min.y as i32 + gy as i32;
                    // Hand-drawn italics: shift each row right in proportion to its height above the baseline.
                    let lean = if fake_italic { ((base - drop - py as f32) * SLANT).round() as i32 } else { 0 };
                    let px = b.min.x as i32 + gx as i32 + lean;
                    if px >= 0 && py >= 0 && (px as u32) < w && (py as u32) < h && c > 0.0 {
                        let m = &mut mask[(py as u32 * w + px as u32) as usize];
                        *m = (*m + c).min(1.0);
                        bx0 = bx0.min(px); by0 = by0.min(py); bx1 = bx1.max(px); by1 = by1.max(py);
                    }
                });
            }
        }
    }
    if rv.cursor {
        if let Some((x, base)) = cursor_at {
            let (x0, y0) = ((x + em * 0.06) as i32, (base - sf.ascent() * 0.95) as i32);
            let (x1, y1) = (x0 + (em * 0.07).max(1.0) as i32, (base - sf.descent() * 0.3) as i32);
            let col = if title.border[3] > 0 { title.border } else { title.label_color };
            for y in y0.max(0)..y1.min(h as i32) { for x in x0.max(0)..x1.min(w as i32) {
                let i = ((y as u32 * w + x as u32) * 4) as usize;
                blend(&mut rgba[i..i + 4], col, 1.0);
            }}
        }
    }
    if bx0 > bx1 { return Frame { width: w, height: h, rgba }; }
    let (wi, hi) = (w as i32, h as i32);
    let outline = (title.outline * k).max(0.0);
    let grow = |m: &[f32], r: f32, (bx0, by0, bx1, by1): (i32, i32, i32, i32)| -> (Vec<f32>, i32) {
        // Max-stamp of an antialiased disk of radius r around every inked pixel.
        let ri = r.ceil() as i32 + 1;
        let mut out = m.to_vec();
        for y in by0..=by1 {
            for x in bx0..=bx1 {
                let c = m[(y * wi + x) as usize];
                if c <= 0.0 { continue; }
                for dy in -ri..=ri {
                    let yy = y + dy;
                    if yy < 0 || yy >= hi { continue; }
                    for dx in -ri..=ri {
                        let xx = x + dx;
                        if xx < 0 || xx >= wi { continue; }
                        let v = c * (r + 0.5 - ((dx * dx + dy * dy) as f32).sqrt()).clamp(0.0, 1.0);
                        let o = &mut out[(yy * wi + xx) as usize];
                        if v > *o { *o = v; }
                    }
                }
            }
        }
        (out, ri)
    };
    // Hand-drawn bold: thicken the strokes by a few percent of the size.
    let mask = if fake_bold {
        let (m, r) = grow(&mask, (em * 0.035).max(0.5), (bx0, by0, bx1, by1));
        (bx0, by0, bx1, by1) = ((bx0 - r).max(0), (by0 - r).max(0), (bx1 + r).min(wi - 1), (by1 + r).min(hi - 1));
        m
    } else { mask };
    let (shape, ri) = if outline > 0.0 && title.outline_color[3] > 0 { grow(&mask, outline, (bx0, by0, bx1, by1)) } else { (mask.clone(), 0) };
    let (sx0, sy0, sx1, sy1) = ((bx0 - ri).max(0), (by0 - ri).max(0), (bx1 + ri).min(wi - 1), (by1 + ri).min(hi - 1));
    if title.glow > 0.0 {
        let br = (em * 0.12).max(1.0).round() as i32;
        let (buf, (x0, y0, x1, y1)) = blur_region(&shape, wi, hi, (sx0, sy0, sx1, sy1), 0, br);
        let rw = (x1 - x0 + 1) as usize;
        let col = [title.color[0], title.color[1], title.color[2], 255];
        let g = title.glow.clamp(0.0, 1.0) * 1.6;
        for y in y0..=y1 { for x in x0..=x1 {
            let v = buf[(y - y0) as usize * rw + (x - x0) as usize] * g;
            if v > 0.003 { let i = ((y * wi + x) * 4) as usize; blend(&mut rgba[i..i + 4], col, v.min(1.0)); }
        }}
    }
    if title.shadow {
        // Soft shadow: the text+outline shape offset down-right, box-blurred 3 times.
        let off = (em * 0.06).max(1.0).round() as i32;
        let br = (em * 0.05).max(1.0).round() as i32;
        let (buf, (x0, y0, x1, y1)) = blur_region(&shape, wi, hi, (sx0, sy0, sx1, sy1), off, br);
        let rw = (x1 - x0 + 1) as usize;
        for y in y0..=y1 { for x in x0..=x1 {
            let v = buf[(y - y0) as usize * rw + (x - x0) as usize];
            if v > 0.003 { let i = ((y * wi + x) * 4) as usize; blend(&mut rgba[i..i + 4], [0, 0, 0, 160], v); }
        }}
    }
    for y in sy0..=sy1 { for x in sx0..=sx1 {
        let j = (y * wi + x) as usize;
        let i = j * 4;
        if ri > 0 && shape[j] > 0.0 { blend(&mut rgba[i..i + 4], title.outline_color, shape[j]); }
        if mask[j] > 0.0 { blend(&mut rgba[i..i + 4], title.color, mask[j]); }
    }}
    Frame { width: w, height: h, rgba }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn renders_centered_and_scaled() {
        let t = Title { outline: 0.0, outline_color: [0, 0, 0, 255], shadow: false, content: "Titre é\nDeux".into(), size: 96.0, color: [255, 255, 0, 255], background: [0, 0, 0, 0], font: "Impact".into(), ..Title::new("") };
        let f = render(&t, 1920, 1080, 1080);
        let bbox = |f: &Frame| {
            let (mut x0, mut x1, mut y0, mut y1) = (u32::MAX, 0, u32::MAX, 0);
            for y in 0..f.height { for x in 0..f.width {
                if f.rgba[((y * f.width + x) * 4 + 3) as usize] > 128 { x0 = x0.min(x); x1 = x1.max(x); y0 = y0.min(y); y1 = y1.max(y); }
            }}
            (x0, x1, y0, y1)
        };
        let (x0, x1, y0, y1) = bbox(&f);
        assert!(((x0 + x1) as i32 / 2 - 960).abs() < 20 && ((y0 + y1) as i32 / 2 - 540).abs() < 30, "{x0} {x1} {y0} {y1}");
        assert!(y1 - y0 > 150 && y1 - y0 < 260);
        let small = render(&t, 960, 540, 1080);
        let (_, _, a, b) = bbox(&small);
        assert!(((b - a) as f32 - (y1 - y0) as f32 / 2.0).abs() < 6.0);
        let bg = Title { background: [0, 0, 255, 128], ..t.clone() };
        let f = render(&bg, 640, 360, 1080);
        assert_eq!(&f.rgba[((180 * 640 + 300) * 4) as usize..][..4], &[0, 0, 255, 128]);
        assert_eq!(f.rgba[3], 0);
        for name in FONTS { assert!(load_font(name).is_some(), "{name}"); }
        image::RgbaImage::from_raw(1920, 1080, render(&t, 1920, 1080, 1080).rgba).unwrap()
            .save(crate::media::app_dir("tests").join("title.png")).unwrap();
    }

    /// Inked pixels of each row band: (left, right) of the pixels with alpha > 128 between rows y0 and y1.
    fn span(f: &Frame, y0: u32, y1: u32) -> (u32, u32) {
        let (mut a, mut b) = (u32::MAX, 0);
        for y in y0..y1 { for x in 0..f.width {
            if f.rgba[((y * f.width + x) * 4 + 3) as usize] > 128 { a = a.min(x); b = b.max(x); }
        }}
        (a, b)
    }
    fn ink(f: &Frame) -> usize { f.rgba.chunks(4).filter(|p| p[3] > 128).count() }

    #[test]
    fn animated_text_and_box() {
        use crate::model::{AnimKind, TextAnim};
        let (w, h) = (640, 360);
        let mut t = Title { content: "Bonjour tout\nle monde".into(), size: 40.0, background: [10, 18, 40, 220], border: [96, 205, 255, 255],
            border_width: 3.0, radius: 20.0, label: "VOUS".into(), ..Title::new("") };
        t.anim = Some(TextAnim { kind: AnimKind::Typewriter, start: 0.0, duration: 2.0, cursor: false, at: None });
        let white = |f: &Frame| f.rgba.chunks(4).filter(|p| p[0] > 200 && p[3] > 128).count();
        let full = white(&render(&t, w, h, 360));
        let half = white(&render(&t.at(1.0, 30.0), w, h, 360));
        let none = white(&render(&t.at(0.0, 30.0), w, h, 360));
        assert!(none < half && half < full, "{none} {half} {full}");
        // The box is drawn even before the first letter, with rounded corners: the corner pixel stays empty.
        let f = render(&t.at(0.0, 30.0), w, h, 360);
        let first = f.rgba.chunks(4).position(|p| p[3] > 0).unwrap() as u32;
        assert!(first % w as u32 > 0);
        t.anim = Some(TextAnim { kind: AnimKind::Lines, start: 0.0, duration: 1.0, cursor: false, at: None });
        t.bullets = true;
        let one = white(&render(&t.at(0.5, 30.0), w, h, 360));
        let two = white(&render(&t.at(1.5, 30.0), w, h, 360));
        assert!(one < two);
        // Counter: "98 %" shows 0 at the start and 98 at the end.
        let c = Title { content: "98 %".into(), anim: Some(TextAnim { kind: AnimKind::Counter, start: 0.0, duration: 1.0, cursor: false, at: Some(0.0) }), ..Title::new("") };
        assert_eq!(counter_text(&c).as_deref(), Some("0 %"));
        let end = Title { anim: Some(TextAnim { at: Some(2.0), ..c.anim.unwrap() }), ..c.clone() };
        assert_eq!(counter_text(&end).as_deref(), Some("98 %"));
        // Letters, glow and spacing draw more ink as they come in / grow.
        let l = Title { content: "RACCORD".into(), size: 60.0, anim: Some(TextAnim { kind: AnimKind::Letters, start: 0.0, duration: 0.1, cursor: false, at: None }), ..Title::new("") };
        assert!(ink(&render(&l.at(0.2, 30.0), w, h, 360)) < ink(&render(&l.at(1.5, 30.0), w, h, 360)));
        let plain = Title { anim: None, ..l.clone() };
        assert!(ink(&render(&Title { glow: 1.0, ..plain.clone() }, w, h, 360)) > ink(&render(&plain, w, h, 360)));
        assert!(text_box(&Title { spacing: 20.0, ..plain.clone() }).unwrap().0 > text_box(&plain).unwrap().0 + 100.0);
    }

    #[test]
    fn styles_and_alignment() {
        // Two lines of different widths: the short one moves with the alignment, the block stays centered.
        let base = Title { content: "Une ligne longue\nCourt".into(), size: 80.0, ..Title::new("") };
        let (w, h) = (1280, 720);
        let short = |f: &Frame| span(f, 360, 720);
        let long = |f: &Frame| span(f, 0, 360);
        let c = render(&base, w, h, 720);
        let l = render(&Title { align: TextAlign::Left, ..base.clone() }, w, h, 720);
        let r = render(&Title { align: TextAlign::Right, ..base.clone() }, w, h, 720);
        // The long line does not move; the short one hugs its left / right edge.
        assert_eq!(long(&c), long(&l));
        assert_eq!(long(&c), long(&r));
        assert!(short(&l).0.abs_diff(long(&l).0) <= 8, "{:?} {:?}", short(&l), long(&l));
        assert!(short(&r).1.abs_diff(long(&r).1) <= 8, "{:?} {:?}", short(&r), long(&r));
        let mid = |s: (u32, u32)| (s.0 + s.1) as i32 / 2;
        assert!((mid(short(&c)) - 640).abs() <= 6 && short(&l).0 < short(&c).0 && short(&r).1 > short(&c).1);
        // Real bold and italic files (Arial): heavier ink, and a slanted stroke.
        let bold = render(&Title { bold: true, ..base.clone() }, w, h, 720);
        assert!(ink(&bold) as f32 > ink(&c) as f32 * 1.15, "{} {}", ink(&bold), ink(&c));
        let it = render(&Title { content: "l".into(), italic: true, ..base.clone() }, w, h, 720);
        let up = render(&Title { content: "l".into(), ..base.clone() }, w, h, 720);
        // Lean of a single stroke: left edge of its top rows minus left edge of its bottom rows.
        let lean = |f: &Frame| {
            let rows: Vec<u32> = (0..f.height).filter(|&y| span(f, y, y + 1).0 != u32::MAX).collect();
            let (y0, y1) = (rows[0], *rows.last().unwrap());
            span(f, y0, y0 + 8).0 as i32 - span(f, y1 - 8, y1 + 1).0 as i32
        };
        assert!(lean(&it) >= 6 && lean(&up).abs() <= 1, "{} {}", lean(&it), lean(&up));
        // Impact has no bold or italic file: both are drawn by hand.
        let imp = Title { content: "l".into(), font: "Impact".into(), ..base.clone() };
        assert!(title_font("Impact", true, true).is_some_and(|(_, b, i)| b && i));
        assert!(title_font("Arial", true, true).is_some_and(|(_, b, i)| !b && !i));
        let plain = render(&imp, w, h, 720);
        assert!(ink(&render(&Title { bold: true, ..imp.clone() }, w, h, 720)) > ink(&plain) + 200);
        assert!(lean(&render(&Title { italic: true, ..imp.clone() }, w, h, 720)) >= 6);
        for f in FONTS { for (b, i) in [(true, false), (false, true), (true, true)] { assert!(title_font(f, b, i).is_some(), "{f} {b} {i}"); } }
    }
}
