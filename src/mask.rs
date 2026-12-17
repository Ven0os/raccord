//! Masks and object tracking. The coverage picture is computed here for both the preview (applied to
//! the decoded frame on the CPU) and the export (written as grey pictures that ffmpeg merges).
use crate::model::{Mask, MaskMode};
use rayon::prelude::*;

/// Coverage of mask `m` over a `w` x `h` picture at `tau` seconds from the clip start, 0..255 per pixel.
pub fn coverage(m: &Mask, w: usize, h: usize, tau: f64) -> Vec<u8> {
    let (cx, cy) = m.centre(tau);
    let mut out = vec![0u8; w * h];
    out.par_chunks_mut(w.max(1)).enumerate().for_each(|(y, row)| {
        let v = (y as f32 + 0.5) / h.max(1) as f32;
        for (x, px) in row.iter_mut().enumerate() {
            let u = (x as f32 + 0.5) / w.max(1) as f32;
            *px = (m.cover(u, v, cx, cy) * 255.0).round() as u8;
        }
    });
    out
}

/// Gaussian blur radius (pixels) of a blur mask on a picture `w` pixels wide.
pub fn sigma(amount: f32, w: usize) -> f32 { (amount.clamp(0.002, 0.2) * w as f32).max(0.5) }

/// Square size (pixels) of a pixelate mask on a picture `w` pixels wide.
pub fn block(amount: f32, w: usize) -> usize { ((amount.clamp(0.002, 0.2) * w as f32).round() as usize).max(2) }

/// Applies mask `m` to a straight RGBA picture (preview), the same way as the export.
pub fn apply(m: &Mask, rgba: &mut [u8], w: usize, h: usize, tau: f64) {
    if w == 0 || h == 0 || rgba.len() < w * h * 4 { return; }
    let cov = coverage(m, w, h, tau);
    match m.mode {
        MaskMode::Keep => {
            rgba.par_chunks_mut(4).zip(cov.par_iter()).for_each(|(p, c)| p[3] = ((p[3] as u32 * *c as u32 + 127) / 255) as u8);
        }
        MaskMode::Blur | MaskMode::Pixelate => {
            let fx = if m.mode == MaskMode::Blur { blur(rgba, w, h, sigma(m.amount, w)) } else { pixelate(rgba, w, h, block(m.amount, w)) };
            rgba.par_chunks_mut(4).zip(fx.par_chunks(4)).zip(cov.par_iter()).for_each(|((p, q), c)| {
                let a = *c as u32;
                for i in 0..3 { p[i] = ((p[i] as u32 * (255 - a) + q[i] as u32 * a + 127) / 255) as u8; }
            });
        }
    }
}

/// Approximate gaussian blur (three box passes each way).
fn blur(src: &[u8], w: usize, h: usize, sigma: f32) -> Vec<u8> {
    // Box radius whose three passes give about the same spread as the gaussian.
    let r = ((((12.0 * sigma * sigma / 3.0) + 1.0).sqrt() - 1.0) / 2.0).round().max(1.0) as usize;
    let mut a: Vec<f32> = src.iter().map(|v| *v as f32).collect();
    let mut b = vec![0f32; a.len()];
    for _ in 0..3 {
        box_rows(&a, &mut b, w, h, r);
        box_cols(&b, &mut a, w, h, r);
    }
    a.iter().map(|v| v.round().clamp(0.0, 255.0) as u8).collect()
}

fn box_rows(src: &[f32], dst: &mut [f32], w: usize, _h: usize, r: usize) {
    dst.par_chunks_mut(w * 4).zip(src.par_chunks(w * 4)).for_each(|(d, s)| {
        for c in 0..4 {
            let mut acc = 0f32;
            let px = |i: isize| s[(i.clamp(0, w as isize - 1) as usize) * 4 + c];
            for i in -(r as isize)..=(r as isize) { acc += px(i); }
            let n = (2 * r + 1) as f32;
            for x in 0..w {
                d[x * 4 + c] = acc / n;
                acc += px(x as isize + r as isize + 1) - px(x as isize - r as isize);
            }
        }
    });
}

fn box_cols(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize) {
    let cols: Vec<Vec<f32>> = (0..w).into_par_iter().map(|x| {
        let mut col = vec![0f32; h * 4];
        for c in 0..4 {
            let px = |y: isize| src[((y.clamp(0, h as isize - 1) as usize) * w + x) * 4 + c];
            let mut acc = 0f32;
            for i in -(r as isize)..=(r as isize) { acc += px(i); }
            let n = (2 * r + 1) as f32;
            for y in 0..h {
                col[y * 4 + c] = acc / n;
                acc += px(y as isize + r as isize + 1) - px(y as isize - r as isize);
            }
        }
        col
    }).collect();
    for (x, col) in cols.iter().enumerate() {
        for y in 0..h { dst[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&col[y * 4..y * 4 + 4]); }
    }
}

/// Squares of `n` pixels from the top left corner, each filled with its average (ffmpeg pixelize, avg).
fn pixelate(src: &[u8], w: usize, _h: usize, n: usize) -> Vec<u8> {
    let mut out = src.to_vec();
    let n = n.max(1);
    out.par_chunks_mut(w * 4 * n).enumerate().for_each(|(by, band)| {
        let rows = band.len() / (w * 4);
        for bx in (0..w).step_by(n) {
            let x1 = (bx + n).min(w);
            let mut s = [0u32; 4];
            for y in 0..rows { for x in bx..x1 { for c in 0..4 { s[c] += src[((by * n + y) * w + x) * 4 + c] as u32; } } }
            let cnt = (rows * (x1 - bx)) as u32;
            for y in 0..rows { for x in bx..x1 { for c in 0..4 { band[(y * w + x) * 4 + c] = ((s[c] + cnt / 2) / cnt.max(1)) as u8; } } }
        }
    });
    out
}

/* ---------------- object tracking ---------------- */

/// Grey picture for tracking.
pub struct Gray { pub w: usize, pub h: usize, pub px: Vec<f32> }
impl Gray {
    #[cfg(test)]
    pub fn from_rgba(w: usize, h: usize, rgba: &[u8]) -> Self {
        Gray { w, h, px: rgba.chunks(4).map(|p| 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32).collect() }
    }
    fn at(&self, x: isize, y: isize) -> f32 { self.px[(y.clamp(0, self.h as isize - 1) as usize) * self.w + x.clamp(0, self.w as isize - 1) as usize] }
}

/// Follows a patch from picture to picture by block matching (sum of absolute differences, mean removed
/// so a change of light does not lose it). Positions are fractions of the picture.
pub struct Tracker { tw: usize, th: usize, tpl: Vec<f32>, cx: f32, cy: f32 }
impl Tracker {
    /// Patch of size (w, h) (fractions, at most a third of the picture) around (cx, cy) in `g`.
    pub fn new(g: &Gray, cx: f32, cy: f32, w: f32, h: f32) -> Self {
        let tw = ((w.clamp(0.02, 0.33) * g.w as f32) as usize).clamp(6, 64);
        let th = ((h.clamp(0.02, 0.33) * g.h as f32) as usize).clamp(6, 64);
        let mut t = Tracker { tw, th, tpl: vec![], cx, cy };
        t.tpl = t.patch(g, cx * g.w as f32, cy * g.h as f32);
        t
    }
    fn patch(&self, g: &Gray, x: f32, y: f32) -> Vec<f32> {
        let (x0, y0) = (x as isize - self.tw as isize / 2, y as isize - self.th as isize / 2);
        let mut v: Vec<f32> = (0..self.th).flat_map(|j| (0..self.tw).map(move |i| (i, j))).map(|(i, j)| g.at(x0 + i as isize, y0 + j as isize)).collect();
        let m = v.iter().sum::<f32>() / v.len().max(1) as f32;
        v.iter_mut().for_each(|p| *p -= m);
        v
    }
    /// New centre in `g` (searched around the last one), then the patch adapts slowly to the new look.
    pub fn step(&mut self, g: &Gray) -> (f32, f32) {
        let (px, py) = (self.cx * g.w as f32, self.cy * g.h as f32);
        let r = (self.tw.max(self.th) as isize).max(8);
        let score = |x: isize, y: isize| -> f32 {
            let p = self.patch(g, x as f32, y as f32);
            p.iter().zip(&self.tpl).map(|(a, b)| (a - b).abs()).sum()
        };
        // Coarse pass every 2 pixels, then the 3x3 around the best.
        let cands: Vec<(isize, isize)> = (-r..=r).step_by(2).flat_map(|dy| (-r..=r).step_by(2).map(move |dx| (dx, dy))).collect();
        let best = cands.par_iter().map(|&(dx, dy)| (score(px as isize + dx, py as isize + dy), dx, dy))
            .min_by(|a, b| a.0.total_cmp(&b.0)).unwrap_or((0.0, 0, 0));
        let mut b = best;
        for dy in -1..=1 { for dx in -1..=1 {
            let s = score(px as isize + best.1 + dx, py as isize + best.2 + dy);
            if s < b.0 { b = (s, best.1 + dx, best.2 + dy); }
        } }
        let (nx, ny) = (px + b.1 as f32, py + b.2 as f32);
        let fresh = self.patch(g, nx, ny);
        self.tpl.iter_mut().zip(fresh).for_each(|(t, f)| *t = *t * 0.85 + f * 0.15);
        self.cx = (nx / g.w as f32).clamp(0.0, 1.0);
        self.cy = (ny / g.h as f32).clamp(0.0, 1.0);
        (self.cx, self.cy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::MaskKind;

    #[test]
    fn coverage_shapes() {
        let m = Mask { kind: MaskKind::Rectangle, feather: 0.0, cx: 0.5, cy: 0.5, w: 0.5, h: 0.5, ..Default::default() };
        let c = coverage(&m, 8, 8, 0.0);
        assert_eq!(c[0], 0);
        assert_eq!(c[3 * 8 + 3], 255);
        let inv = Mask { invert: true, ..m.clone() };
        assert_eq!(coverage(&inv, 8, 8, 0.0)[0], 255);
        let e = Mask { kind: MaskKind::Ellipse, feather: 0.5, ..m };
        let c = coverage(&e, 32, 32, 0.0);
        assert_eq!(c[16 * 32 + 16], 255);
        assert!(c[16 * 32 + 23] > 0 && c[16 * 32 + 23] < 255);
    }

    #[test]
    fn tracked_centre_moves() {
        let m = Mask { track: vec![[0.0, 0.2, 0.5], [1.0, 0.8, 0.5]], ..Default::default() };
        assert_eq!(m.centre(-1.0), (0.2, 0.5));
        assert!((m.centre(0.5).0 - 0.5).abs() < 1e-6);
        assert_eq!(m.centre(5.0), (0.8, 0.5));
    }

    #[test]
    fn keep_blur_pixelate() {
        let (w, h) = (16, 16);
        let mut px: Vec<u8> = (0..w * h).flat_map(|i| { let v = if (i % w + i / w) % 2 == 0 { 255 } else { 0 }; [v, v, v, 255] }).collect();
        let m = Mask { kind: MaskKind::Rectangle, feather: 0.0, w: 0.5, h: 0.5, mode: MaskMode::Pixelate, amount: 0.125, ..Default::default() };
        apply(&m, &mut px, w, h, 0.0);
        // Inside: averaged checkerboard; outside: unchanged.
        let at = |x: usize, y: usize| px[(y * w + x) * 4];
        assert!((at(7, 7) as i32 - 128).abs() < 3);
        assert!(at(0, 0) == 255 || at(0, 0) == 0);
        let mut px2 = vec![200u8; w * h * 4];
        apply(&Mask { mode: MaskMode::Keep, ..m }, &mut px2, w, h, 0.0);
        assert_eq!(px2[3], 0);
        assert_eq!(px2[(8 * w + 8) * 4 + 3], 200);
    }

    #[test]
    fn tracker_follows_a_square() {
        let frame = |x0: usize| {
            let (w, h) = (80, 60);
            let px: Vec<u8> = (0..w * h).flat_map(|i| { let (x, y) = (i % w, i / w); let on = x >= x0 && x < x0 + 10 && (25..35).contains(&y); let v = if on { 250 } else { 20 }; [v, v, v, 255] }).collect();
            Gray::from_rgba(w, h, &px)
        };
        let g0 = frame(20);
        let mut t = Tracker::new(&g0, 25.0 / 80.0, 30.0 / 60.0, 0.2, 0.25);
        let mut last = (0.0, 0.0);
        for k in 1..6 { last = t.step(&frame(20 + k * 3)); }
        assert!((last.0 * 80.0 - 40.0).abs() < 2.0, "{last:?}");
    }
}
