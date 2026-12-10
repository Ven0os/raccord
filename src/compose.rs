//! CPU compositing that reproduces ffmpeg's `xfade` pixel by pixel (the formulas of
//! libavfilter/vf_xfade.c). The preview draws transition windows with it, the library plays its
//! thumbnails with it, and the parity tests compare it with real exports.
//!
//! Pictures are premultiplied RGBA with 8 bits per channel, like the export's
//! `format=gbrap,premultiply` stream: a half-transparent layer fades without darkening.
use crate::model::TransitionKind;
use rayon::prelude::*;

/// Premultiplied RGBA picture, row-major, `w * h` pixels.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Canvas { pub w: usize, pub h: usize, pub px: Vec<[u8; 4]> }

/// A source picture ready to draw: premultiplied once, with a flag when every pixel is opaque
/// (then a 1:1 placement is a plain copy).
#[derive(Clone, Debug, Default)]
pub struct Pic { pub cv: Canvas, pub opaque: bool }

impl Pic {
    /// From straight RGBA bytes (missing bytes stay transparent). An opaque picture (most video
    /// frames) is already premultiplied: it is copied as is.
    pub fn from_straight(w: usize, h: usize, rgba: &[u8]) -> Self {
        let n = w * h;
        let (src, _) = rgba.as_chunks::<4>();
        let src = &src[..src.len().min(n)];
        let opaque = src.len() == n && src.iter().all(|p| p[3] == 255);
        let px = if opaque { src.to_vec() } else {
            let mut px = vec![[0u8; 4]; n];
            for (d, s) in px.iter_mut().zip(src) { *d = premul(*s); }
            px
        };
        Pic { cv: Canvas { w, h, px }, opaque }
    }
}

/// Colour of the background screen of a straight RGBA picture (green or blue screen): the most common
/// colour along the borders (outer 6 % of each side), where the screen usually shows. Colours are
/// counted in buckets of 16 levels per channel; the result averages the border pixels close to the
/// fullest bucket. None when there is nothing opaque on the borders.
pub fn dominant_border_color(w: usize, h: usize, rgba: &[u8]) -> Option<[u8; 3]> {
    if w == 0 || h == 0 || rgba.len() < w * h * 4 { return None; }
    let (bw, bh) = ((w * 6 / 100).max(1), (h * 6 / 100).max(1));
    let border: Vec<[u8; 3]> = (0..h).flat_map(|y| {
        let all = y < bh || y + bh >= h;
        let xs: Box<dyn Iterator<Item = usize>> = if all { Box::new(0..w) } else { Box::new((0..bw.min(w)).chain(w.saturating_sub(bw).max(bw)..w)) };
        xs.map(move |x| (y * w + x) * 4)
    }).filter(|&i| rgba[i + 3] >= 128).map(|i| [rgba[i], rgba[i + 1], rgba[i + 2]]).collect();
    let bucket = |p: &[u8; 3]| ((p[0] as usize >> 4) << 8) | ((p[1] as usize >> 4) << 4) | (p[2] as usize >> 4);
    let mut count = vec![0u32; 4096];
    for p in &border { count[bucket(p)] += 1; }
    let best = (0..4096).max_by_key(|&b| count[b]).filter(|&b| count[b] > 0)?;
    let centre = [(best >> 8) * 16 + 8, ((best >> 4) & 15) * 16 + 8, (best & 15) * 16 + 8].map(|v| v as i32);
    let near: Vec<&[u8; 3]> = border.iter().filter(|p| (0..3).map(|i| (p[i] as i32 - centre[i]).abs()).sum::<i32>() <= 48).collect();
    let n = near.len().max(1) as u32;
    Some([0, 1, 2].map(|i| (near.iter().map(|p| p[i] as u32).sum::<u32>() / n) as u8))
}

#[inline(always)]
fn div255(v: u32) -> u32 { (v + 127) / 255 }

/// Straight RGBA to premultiplied.
#[inline]
pub fn premul(p: [u8; 4]) -> [u8; 4] {
    let a = p[3] as u32;
    match a {
        255 => p,
        0 => [0; 4],
        _ => [div255(p[0] as u32 * a) as u8, div255(p[1] as u32 * a) as u8, div255(p[2] as u32 * a) as u8, p[3]],
    }
}

/// Premultiplied RGBA to straight (transparent pixels become transparent black).
#[inline]
pub fn unpremul(p: [u8; 4]) -> [u8; 4] {
    let a = p[3] as u32;
    match a {
        255 => p,
        0 => [0; 4],
        _ => {
            let f = |c: u8| ((c as u32 * 255 + a / 2) / a).min(255) as u8;
            [f(p[0]), f(p[1]), f(p[2]), p[3]]
        }
    }
}

/// `s` over `d`, both premultiplied.
#[inline(always)]
fn over_px(d: [u8; 4], s: [u8; 4]) -> [u8; 4] {
    let k = 255 - s[3] as u32;
    if k == 0 { return s; }
    if k == 255 { return d; }
    [0, 1, 2, 3].map(|i| (s[i] as u32 + div255(d[i] as u32 * k)).min(255) as u8)
}

impl Canvas {
    /// Transparent picture.
    pub fn new(w: usize, h: usize) -> Self { Canvas { w, h, px: vec![[0; 4]; w * h] } }
    /// Picture of one straight colour.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn filled(w: usize, h: usize, c: [u8; 4]) -> Self { Canvas { w, h, px: vec![premul(c); w * h] } }
    /// Picture whose straight colour at (x, y) is `f(x, y)`.
    pub fn from_fn(w: usize, h: usize, f: impl Fn(usize, usize) -> [u8; 4]) -> Self {
        let mut px = Vec::with_capacity(w * h);
        for y in 0..h { for x in 0..w { px.push(premul(f(x, y))); } }
        Canvas { w, h, px }
    }
    /// From straight RGBA bytes (missing bytes stay transparent).
    pub fn from_straight(w: usize, h: usize, rgba: &[u8]) -> Self {
        let mut c = Canvas::new(w, h);
        for (d, s) in c.px.iter_mut().zip(rgba.chunks_exact(4)) { *d = premul([s[0], s[1], s[2], s[3]]); }
        c
    }
    /// Straight RGBA bytes.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn to_straight(&self) -> Vec<u8> { self.px.iter().flat_map(|&p| unpremul(p)).collect() }
    /// Premultiplied RGBA bytes.
    pub fn as_bytes(&self) -> &[u8] { self.px.as_flattened() }
    pub fn row(&self, y: usize) -> &[[u8; 4]] { &self.px[y * self.w..(y + 1) * self.w] }
    /// `top` (same size) composited over this picture.
    pub fn over(&mut self, top: &Canvas) {
        if top.w != self.w || top.h != self.h { return; }
        for (d, s) in self.px.iter_mut().zip(&top.px) { *d = over_px(*d, *s); }
    }
}

/* ---------------- threads ---------------- */

/// Calls `f(y, row)` for rows `y0..y1` of `c`; big pictures go to the thread pool in bands of rows.
fn rows_in(c: &mut Canvas, y0: usize, y1: usize, f: &(dyn Fn(usize, &mut [[u8; 4]]) + Sync)) {
    let (w, y1) = (c.w, y1.min(c.h));
    if w == 0 || y0 >= y1 { return; }
    let body = &mut c.px[y0 * w..y1 * w];
    if (y1 - y0) * w < 40_000 {
        for (i, row) in body.chunks_mut(w).enumerate() { f(y0 + i, row); }
        return;
    }
    // About 16k pixels per task: enough work per task, enough tasks to balance the threads.
    let band = (16_384 / w).max(1);
    body.par_chunks_mut(band * w).enumerate().for_each(|(bi, chunk)| {
        for (i, row) in chunk.chunks_mut(w).enumerate() { f(y0 + bi * band + i, row); }
    });
}

fn rows(c: &mut Canvas, f: impl Fn(usize, &mut [[u8; 4]]) + Sync) {
    let h = c.h;
    rows_in(c, 0, h, &f);
}

/* ---------------- layers ---------------- */

/// Draws picture `src` over `dst`, mapped onto the parallelogram `q` (top-left, top-right,
/// bottom-right, bottom-left corners in `dst` pixels), bilinear, alpha times `k`.
/// Same mapping as the GPU preview (a textured quad sampled with linear filtering).
pub fn draw(dst: &mut Canvas, src: &Pic, q: [[f32; 2]; 4], k: f32) {
    let (sw, sh) = (src.cv.w, src.cv.h);
    let k = if k.is_finite() { k.clamp(0.0, 1.0) } else { 0.0 };
    if k <= 0.0 || sw == 0 || sh == 0 || src.cv.px.len() < sw * sh || dst.w == 0 || dst.h == 0 { return; }
    let (ex, ey) = ([q[1][0] - q[0][0], q[1][1] - q[0][1]], [q[3][0] - q[0][0], q[3][1] - q[0][1]]);
    let det = ex[0] * ey[1] - ex[1] * ey[0];
    if !det.is_finite() || det.abs() < 1e-6 { return; }
    let lo = |v: [f32; 4]| v.iter().copied().fold(f32::INFINITY, f32::min);
    let hi = |v: [f32; 4]| v.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let (xs, ys) = (q.map(|c| c[0]), q.map(|c| c[1]));
    let x0 = lo(xs).floor().clamp(0.0, dst.w as f32) as usize;
    let x1 = hi(xs).ceil().clamp(0.0, dst.w as f32) as usize;
    let y0 = lo(ys).floor().clamp(0.0, dst.h as f32) as usize;
    let y1 = hi(ys).ceil().clamp(0.0, dst.h as f32) as usize;
    if x0 >= x1 || y0 >= y1 { return; }
    let pm = &src.cv.px;
    // Same size, no rotation, whole pixels: a copy (opaque, full alpha) or a per-pixel `over`.
    let (ox, oy) = (q[0][0], q[0][1]);
    if ex[1] == 0.0 && ey[0] == 0.0 && ex[0] == sw as f32 && ey[1] == sh as f32 && ox.fract() == 0.0 && oy.fract() == 0.0 {
        let (oxi, oyi) = (ox as i64, oy as i64);
        // Columns of `dst` the picture covers, and the matching first source column.
        let (cx0, cx1) = ((oxi.max(x0 as i64)) as usize, ((oxi + sw as i64).min(x1 as i64)).max(0) as usize);
        if cx0 >= cx1 { return; }
        let sx0 = (cx0 as i64 - oxi) as usize;
        let copy = src.opaque && k >= 1.0;
        rows_in(dst, y0, y1, &|y, row| {
            let sy = y as i64 - oyi;
            if sy < 0 || sy >= sh as i64 { return; }
            let srow = &pm[sy as usize * sw + sx0..sy as usize * sw + sx0 + (cx1 - cx0)];
            let drow = &mut row[cx0..cx1];
            if copy { drow.copy_from_slice(srow); return; }
            for (d, &s) in drow.iter_mut().zip(srow) {
                let s = if k >= 1.0 { s } else { s.map(|c| (c as f32 * k + 0.5) as u8) };
                *d = over_px(*d, s);
            }
        });
        return;
    }
    let (swf, shf) = (sw as f32, sh as f32);
    rows_in(dst, y0, y1, &|y, row| {
        let py = y as f32 + 0.5 - q[0][1];
        for x in x0..x1 {
            let px = x as f32 + 0.5 - q[0][0];
            let u = (px * ey[1] - py * ey[0]) / det;
            let v = (ex[0] * py - ex[1] * px) / det;
            if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) { continue; }
            let (fx, fy) = (u * swf - 0.5, v * shf - 0.5);
            let (ix, iy) = (fx.floor(), fy.floor());
            let (tx, ty) = (fx - ix, fy - iy);
            let cx = |i: f32| (i.max(0.0) as usize).min(sw - 1);
            let cy = |i: f32| (i.max(0.0) as usize).min(sh - 1);
            let (xa, xb, ya, yb) = (cx(ix), cx(ix + 1.0), cy(iy), cy(iy + 1.0));
            let (p00, p10, p01, p11) = (pm[ya * sw + xa], pm[ya * sw + xb], pm[yb * sw + xa], pm[yb * sw + xb]);
            let mut s = [0u8; 4];
            for i in 0..4 {
                let top = p00[i] as f32 + (p10[i] as f32 - p00[i] as f32) * tx;
                let bot = p01[i] as f32 + (p11[i] as f32 - p01[i] as f32) * tx;
                s[i] = ((top + (bot - top) * ty) * k + 0.5) as u8;
            }
            row[x] = over_px(row[x], s);
        }
    });
}

/* ---------------- xfade ---------------- */

#[inline(always)]
fn mix(a: f32, b: f32, m: f32) -> f32 { a * m + b * (1.0 - m) }

#[inline(always)]
fn mix4(a: [u8; 4], b: [u8; 4], m: f32) -> [u8; 4] {
    [mix(a[0] as f32, b[0] as f32, m) as u8, mix(a[1] as f32, b[1] as f32, m) as u8, mix(a[2] as f32, b[2] as f32, m) as u8, mix(a[3] as f32, b[3] as f32, m) as u8]
}

#[inline(always)]
fn ss(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline(always)]
fn fract(x: f32) -> f32 { x - x.floor() }

#[inline(always)]
fn frand(x: f32, y: f32) -> f32 {
    let r = (x * 12.9898 + y * 78.233).sin() * 43758.545;
    r - r.floor()
}

/// Index after one wrap into 0..n.
#[inline(always)]
fn wrap(i: i32, n: i32) -> usize { (if i < 0 { i + n } else if i >= n { i - n } else { i }).clamp(0, n - 1) as usize }

/// Fade through black / white of one pixel: the straight colour goes through `bg`, the alpha fades linearly
/// (the export takes the colour from xfade and the alpha from a plain fade, so lower tracks stay visible).
#[inline]
fn through(pa: [u8; 4], pb: [u8; 4], bg: f32, p: f32, s1: f32, s2: f32) -> [u8; 4] {
    let (ca, cb) = (unpremul(pa), unpremul(pb));
    let mut c = [0u8; 4];
    for i in 0..3 { c[i] = mix(mix(ca[i] as f32, bg, s1), mix(bg, cb[i] as f32, s2), p) as u8; }
    c[3] = mix(pa[3] as f32, pb[3] as f32, p) as u8;
    premul(c)
}

/// xfade's progress at output frame `k` of a window of `n` frames: 1 = all A, 0 = all B (same float maths).
pub fn progress(k: i64, n: i64) -> f32 {
    (1.0 - (k.max(0) as f32) / (n.max(1) as f32)).clamp(0.0, 1.0)
}

/// `xfade=transition=<kind>` from `a` to `b` (same size) at xfade progress `p` (1 = all `a`, 0 = all `b`).
pub fn xfade(kind: TransitionKind, p: f32, a: &Canvas, b: &Canvas) -> Canvas {
    xfade_reuse(kind, p, a, b, Canvas::default())
}

/// [`xfade`] written into the pixels of `out` when it has the right size (every pixel is overwritten),
/// so a preview playing a transition allocates nothing per frame.
pub fn xfade_reuse(kind: TransitionKind, p: f32, a: &Canvas, b: &Canvas, out: Canvas) -> Canvas {
    use TransitionKind::*;
    assert!(a.w == b.w && a.h == b.h, "xfade : images de tailles différentes");
    let (w, h) = (a.w, a.h);
    let mut out = if out.w == w && out.h == h && out.px.len() == w * h { out } else { Canvas::new(w, h) };
    if w == 0 || h == 0 { return out; }
    let p = if p.is_finite() { p.clamp(0.0, 1.0) } else { 0.0 };
    let (wf, hf, wi, hi) = (w as f32, h as f32, w as i32, h as i32);
    // Soft edge: out = mix(b, a, smoothstep(0, 1, v(x, y))).
    let soft = |out: &mut Canvas, v: &(dyn Fn(usize, usize) -> f32 + Sync)| rows(out, |y, o| {
        let (ra, rb) = (a.row(y), b.row(y));
        for x in 0..w { o[x] = mix4(rb[x], ra[x], ss(0.0, 1.0, v(x, y))); }
    });
    // Hard edge: B where `use_b(x, y)`.
    let pick = |out: &mut Canvas, use_b: &(dyn Fn(usize, usize) -> bool + Sync)| rows(out, |y, o| {
        let (ra, rb) = (a.row(y), b.row(y));
        for x in 0..w { o[x] = if use_b(x, y) { rb[x] } else { ra[x] }; }
    });
    match kind {
        Fade => rows(&mut out, |y, o| {
            let (ra, rb) = (a.row(y), b.row(y));
            for x in 0..w { o[x] = mix4(ra[x], rb[x], p); }
        }),
        FadeBlack | FadeWhite => {
            let bg = if kind == FadeBlack { 0.0 } else { 255.0 };
            let (s1, s2) = (ss(1.0 - 0.2, 1.0, p), ss(0.2, 1.0, p));
            rows(&mut out, |y, o| {
                let (ra, rb) = (a.row(y), b.row(y));
                for x in 0..w { o[x] = through(ra[x], rb[x], bg, p, s1, s2); }
            })
        }
        FadeGrays => {
            let (s1, s2) = (ss(1.0 - 0.2, 1.0, p), ss(0.2, 1.0, p));
            rows(&mut out, |y, o| {
                let (ra, rb) = (a.row(y), b.row(y));
                for x in 0..w {
                    let (pa, pb) = (ra[x], rb[x]);
                    let ga = ((pa[0] as i32 + pa[1] as i32 + pa[2] as i32) / 3) as f32;
                    let gb = ((pb[0] as i32 + pb[1] as i32 + pb[2] as i32) / 3) as f32;
                    let mut q = [0u8; 4];
                    for i in 0..4 {
                        let (ka, kb) = if i < 3 { (ga, gb) } else { (pa[3] as f32, pb[3] as f32) };
                        q[i] = mix(mix(pa[i] as f32, ka, s1), mix(kb, pb[i] as f32, s2), p) as u8;
                    }
                    o[x] = q;
                }
            })
        }
        FadeFast | FadeSlow => {
            let fast = kind == FadeFast;
            let imax = 1.0f32 / 255.0;
            rows(&mut out, |y, o| {
                let (ra, rb) = (a.row(y), b.row(y));
                for x in 0..w {
                    let (pa, pb) = (ra[x], rb[x]);
                    let mut q = [0u8; 4];
                    for i in 0..4 {
                        let d = (pa[i] as i32 - pb[i] as i32).abs() as f32;
                        let e = if fast { 1.0 + (1.0 + d * imax).ln() } else { 1.0 + (2.0 - d * imax).ln() };
                        q[i] = mix(pa[i] as f32, pb[i] as f32, p.powf(e)) as u8;
                    }
                    o[x] = q;
                }
            })
        }
        Dissolve => pick(&mut out, &|x, y| !(frand(x as f32, y as f32) * 2.0 + p * 2.0 - 1.5 >= 0.5)),
        Pixelize => {
            let d = p.min(1.0 - p);
            let dist = (d * 50.0).ceil() / 50.0;
            let sq = 2.0 * dist * (w.min(h) as f32) / 20.0;
            let cell = |i: usize, n: usize| if dist > 0.0 { ((((i as f32) / sq).floor() + 0.5) * sq).min((n - 1) as f32) as usize } else { i };
            rows(&mut out, |y, o| {
                let sy = cell(y, h).min(h - 1);
                let (ra, rb) = (a.row(sy), b.row(sy));
                for x in 0..w { let sx = cell(x, w).min(w - 1); o[x] = mix4(ra[sx], rb[sx], p); }
            })
        }
        HBlur => {
            let prog = if p <= 0.5 { p * 2.0 } else { (1.0 - p) * 2.0 };
            let size = (1.0 + ((w / 2) as f32) * prog) as usize;
            rows(&mut out, |y, o| {
                let (ra, rb) = (a.row(y), b.row(y));
                for c in 0..4 {
                    let (mut s0, mut s1, mut cnt) = (0.0f32, 0.0f32, size as f32);
                    for x in 0..size.min(w) { s0 += ra[x][c] as f32; s1 += rb[x][c] as f32; }
                    for x in 0..w {
                        o[x][c] = mix(s0 / cnt, s1 / cnt, p) as u8;
                        if x + size < w {
                            s0 += ra[x + size][c] as f32 - ra[x][c] as f32;
                            s1 += rb[x + size][c] as f32 - rb[x][c] as f32;
                        } else {
                            s0 -= ra[x][c] as f32;
                            s1 -= rb[x][c] as f32;
                            cnt -= 1.0;
                        }
                    }
                }
            })
        }
        WipeLeft => { let z = (wf * p) as i32; pick(&mut out, &|x, _| x as i32 > z) }
        WipeRight => { let z = (wf * (1.0 - p)) as i32; pick(&mut out, &|x, _| x as i32 <= z) }
        WipeUp => { let z = (hf * p) as i32; pick(&mut out, &|_, y| y as i32 > z) }
        WipeDown => { let z = (hf * (1.0 - p)) as i32; pick(&mut out, &|_, y| y as i32 <= z) }
        WipeTL => { let (zw, zh) = ((wf * p) as i32, (hf * p) as i32); pick(&mut out, &|x, y| !(y as i32 <= zh && x as i32 <= zw)) }
        WipeTR => { let (zw, zh) = ((wf * (1.0 - p)) as i32, (hf * p) as i32); pick(&mut out, &|x, y| !(y as i32 <= zh && x as i32 > zw)) }
        WipeBL => { let (zw, zh) = ((wf * p) as i32, (hf * (1.0 - p)) as i32); pick(&mut out, &|x, y| !(y as i32 > zh && x as i32 <= zw)) }
        WipeBR => { let (zw, zh) = ((wf * (1.0 - p)) as i32, (hf * (1.0 - p)) as i32); pick(&mut out, &|x, y| !(y as i32 > zh && x as i32 > zw)) }
        SlideLeft | SlideRight => {
            let z = if kind == SlideLeft { (-p * wf) as i32 } else { (p * wf) as i32 };
            rows(&mut out, |y, o| {
                let (ra, rb) = (a.row(y), b.row(y));
                for x in 0..w {
                    let zx = z + x as i32;
                    let zz = zx.rem_euclid(wi) as usize;
                    o[x] = if (0..wi).contains(&zx) { rb[zz] } else { ra[zz] };
                }
            })
        }
        SlideUp | SlideDown => {
            let z = if kind == SlideUp { (-p * hf) as i32 } else { (p * hf) as i32 };
            rows(&mut out, |y, o| {
                let zy = z + y as i32;
                let zz = zy.rem_euclid(hi) as usize;
                o.copy_from_slice(if (0..hi).contains(&zy) { b.row(zz) } else { a.row(zz) });
            })
        }
        CoverLeft | CoverRight => {
            let z = if kind == CoverLeft { (-p * wf) as i32 } else { (p * wf) as i32 };
            rows(&mut out, |y, o| {
                let (ra, rb) = (a.row(y), b.row(y));
                for x in 0..w { let zx = z + x as i32; o[x] = if (0..wi).contains(&zx) { rb[zx as usize] } else { ra[x] }; }
            })
        }
        CoverUp | CoverDown => {
            let z = if kind == CoverUp { (-p * hf) as i32 } else { (p * hf) as i32 };
            rows(&mut out, |y, o| {
                let zy = z + y as i32;
                o.copy_from_slice(if (0..hi).contains(&zy) { b.row(zy as usize) } else { a.row(y) });
            })
        }
        RevealLeft | RevealRight => {
            let z = if kind == RevealLeft { (-p * wf) as i32 } else { (p * wf) as i32 };
            rows(&mut out, |y, o| {
                let (ra, rb) = (a.row(y), b.row(y));
                for x in 0..w { let zx = z + x as i32; o[x] = if (0..wi).contains(&zx) { rb[x] } else { ra[wrap(zx, wi)] }; }
            })
        }
        RevealUp | RevealDown => {
            let z = if kind == RevealUp { (-p * hf) as i32 } else { (p * hf) as i32 };
            rows(&mut out, |y, o| {
                let zy = z + y as i32;
                o.copy_from_slice(if (0..hi).contains(&zy) { b.row(y) } else { a.row(wrap(zy, hi)) });
            })
        }
        CircleOpen | CircleClose => {
            let z = ((w / 2) as f32).hypot((h / 2) as f32);
            let open = kind == CircleOpen;
            let pc = if open { (p - 0.5) * 3.0 } else { ((1.0 - p) - 0.5) * 3.0 };
            rows(&mut out, |y, o| {
                let (ra, rb) = (a.row(y), b.row(y));
                let dy = (y as i32 - hi / 2) as f32;
                for x in 0..w {
                    let s = ss(0.0, 1.0, ((x as i32 - wi / 2) as f32).hypot(dy) / z + pc);
                    o[x] = if open { mix4(ra[x], rb[x], s) } else { mix4(rb[x], ra[x], s) };
                }
            })
        }
        Radial => soft(&mut out, &|x, y| {
            let ang = ((x as i32 - wi / 2) as f32).atan2((y as i32 - hi / 2) as f32);
            (ang as f64 - (p - 0.5) as f64 * (std::f64::consts::PI * 2.5)) as f32
        }),
        SmoothLeft => soft(&mut out, &|x, _| 1.0 + x as f32 / wf - p * 2.0),
        SmoothRight => soft(&mut out, &|x, _| 1.0 + (wf - 1.0 - x as f32) / wf - p * 2.0),
        SmoothUp => soft(&mut out, &|_, y| 1.0 + y as f32 / hf - p * 2.0),
        SmoothDown => soft(&mut out, &|_, y| 1.0 + (hf - 1.0 - y as f32) / hf - p * 2.0),
        VertOpen | VertClose => {
            let w2 = (w as f64 / 2.0) as f32;
            let open = kind == VertOpen;
            soft(&mut out, &|x, _| {
                let d = ((x as f32 - w2) / w2).abs();
                if open { 2.0 - d - p * 2.0 } else { 1.0 + d - p * 2.0 }
            })
        }
        HorzOpen | HorzClose => {
            let h2 = (h as f64 / 2.0) as f32;
            let open = kind == HorzOpen;
            soft(&mut out, &|_, y| {
                let d = ((y as f32 - h2) / h2).abs();
                if open { 2.0 - d - p * 2.0 } else { 1.0 + d - p * 2.0 }
            })
        }
        DiagTL => soft(&mut out, &|x, y| 1.0 + x as f32 / wf * y as f32 / hf - p * 2.0),
        DiagTR => soft(&mut out, &|x, y| 1.0 + (wf - 1.0 - x as f32) / wf * y as f32 / hf - p * 2.0),
        DiagBL => soft(&mut out, &|x, y| 1.0 + x as f32 / wf * (hf - 1.0 - y as f32) / hf - p * 2.0),
        DiagBR => soft(&mut out, &|x, y| 1.0 + (wf - 1.0 - x as f32) / wf * (hf - 1.0 - y as f32) / hf - p * 2.0),
        HLSlice => pick(&mut out, &|x, _| !(ss(-0.5, 0.0, x as f32 / wf - p * 1.5) <= fract(10.0 * x as f32 / wf))),
        HRSlice => pick(&mut out, &|x, _| { let xx = (wf - 1.0 - x as f32) / wf; !(ss(-0.5, 0.0, xx - p * 1.5) <= fract(10.0 * xx)) }),
        VUSlice => pick(&mut out, &|_, y| !(ss(-0.5, 0.0, y as f32 / hf - p * 1.5) <= fract(10.0 * y as f32 / hf))),
        VDSlice => pick(&mut out, &|_, y| { let yy = (hf - 1.0 - y as f32) / hf; !(ss(-0.5, 0.0, yy - p * 1.5) <= fract(10.0 * yy)) }),
        HLWind | HRWind => {
            let left = kind == HLWind;
            rows(&mut out, |y, o| {
                let (ra, rb) = (a.row(y), b.row(y));
                let r = frand(0.0, y as f32);
                for x in 0..w {
                    let fx = if left { 1.0 - x as f32 / wf } else { x as f32 / wf };
                    let s = ss(0.0, -0.2, fx * (1.0 - 0.2) + 0.2 * r - (1.0 - p) * (1.0 + 0.2));
                    o[x] = mix4(rb[x], ra[x], s);
                }
            })
        }
        VUWind | VDWind => {
            let up = kind == VUWind;
            rows(&mut out, |y, o| {
                let (ra, rb) = (a.row(y), b.row(y));
                let fy = if up { 1.0 - y as f32 / hf } else { y as f32 / hf };
                for x in 0..w {
                    let r = frand(x as f32, 0.0);
                    let s = ss(0.0, -0.2, fy * (1.0 - 0.2) + 0.2 * r - (1.0 - p) * (1.0 + 0.2));
                    o[x] = mix4(rb[x], ra[x], s);
                }
            })
        }
        SqueezeH => rows(&mut out, |y, o| {
            let z = if p > 0.0 { 0.5 + ((y as f32) / hf - 0.5) / p } else { -1.0 };
            if !(0.0..=1.0).contains(&z) { o.copy_from_slice(b.row(y)); }
            else { o.copy_from_slice(a.row(((z * (hf - 1.0)).round_ties_even() as usize).min(h - 1))); }
        }),
        SqueezeV => rows(&mut out, |y, o| {
            let (ra, rb) = (a.row(y), b.row(y));
            for x in 0..w {
                let z = if p > 0.0 { 0.5 + ((x as f32) / wf - 0.5) / p } else { -1.0 };
                o[x] = if !(0.0..=1.0).contains(&z) { rb[x] } else { ra[((z * (wf - 1.0)).round_ties_even() as usize).min(w - 1)] };
            }
        }),
        ZoomIn => {
            let (zf, zs) = (ss(0.5, 1.0, p), ss(0.0, 0.5, p));
            rows(&mut out, |y, o| {
                let rb = b.row(y);
                let v = 0.5 + ((y as f32) / hf - 0.5) * zf;
                let ra = a.row(((v * (hf - 1.0)).ceil() as usize).min(h - 1));
                for x in 0..w {
                    let u = 0.5 + ((x as f32) / wf - 0.5) * zf;
                    o[x] = mix4(ra[((u * (wf - 1.0)).ceil() as usize).min(w - 1)], rb[x], zs);
                }
            })
        }
    }
    out
}

/* ---------------- demo pictures ---------------- */

/// The two pictures the library thumbnails play: A (night blue, moon, bands) and B (sunset, sun, hills),
/// with a big "A" / "B" so every move reads at a glance.
pub fn demo_pair(w: usize, h: usize) -> (Canvas, Canvas) {
    let (wf, hf) = (w as f32, h as f32);
    let cover = |d: f32| (0.5 - d).clamp(0.0, 1.0); // antialiased edge at distance 0
    let lerp = |a: [f32; 3], b: [f32; 3], t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
    let px = |c: [f32; 3]| [c[0].clamp(0.0, 255.0) as u8, c[1].clamp(0.0, 255.0) as u8, c[2].clamp(0.0, 255.0) as u8, 255];
    let mut a = Canvas::from_fn(w, h, |x, y| {
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        let mut c = lerp([36.0, 64.0, 140.0], [12.0, 22.0, 56.0], fy / hf);
        let band = ((fx / wf * 3.0 + fy / hf * 1.2).fract() - 0.5).abs();
        c = lerp(c, [70.0, 110.0, 200.0], cover((band - 0.22) * wf / 6.0) * 0.35);
        let moon = (fx - wf * 0.24).hypot(fy - hf * 0.32) - hf * 0.16;
        px(lerp(c, [236.0, 242.0, 255.0], cover(moon)))
    });
    let mut b = Canvas::from_fn(w, h, |x, y| {
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        let mut c = lerp([255.0, 196.0, 92.0], [232.0, 84.0, 98.0], fy / hf);
        let sun = (fx - wf * 0.74).hypot(fy - hf * 0.42) - hf * 0.2;
        c = lerp(c, [255.0, 244.0, 180.0], cover(sun));
        let hill = fy - (hf * 0.78 - (fx / wf * 6.0).sin() * hf * 0.07);
        c = lerp(c, [86.0, 38.0, 86.0], cover(-hill));
        px(c)
    });
    // Big letters (skipped when no font is installed).
    for (cv, txt) in [(&mut a, "A"), (&mut b, "B")] {
        let mut t = crate::model::Title::new(txt);
        t.size = hf * 0.62;
        t.font = "Segoe UI".into();
        t.color = [255, 255, 255, 230];
        t.shadow = true;
        let f = std::panic::catch_unwind(|| crate::title::render(&t, w as u32, h as u32, h as u32));
        if let Ok(f) = f { cv.over(&Canvas::from_straight(w, h, &f.rgba)); }
    }
    (a, b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::TransitionKind as K;

    fn solid(w: usize, h: usize, c: [u8; 4]) -> Canvas { Canvas::filled(w, h, c) }

    /// A noisy green screen with a grey subject standing on the bottom edge and a red object in the
    /// middle: the detected colour is the screen's.
    #[test]
    fn screen_colour() {
        let (w, h) = (200, 120);
        let mut px = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                // Deterministic noise of +-12 levels around (24, 176, 70).
                let n = ((x * 7 + y * 13) % 25) as i32 - 12;
                let mut c = [(24 + n / 2) as u8, (176 + n) as u8, (70 - n / 3) as u8, 255];
                if (60..140).contains(&x) && y >= 40 { c = [120, 118, 125, 255]; }
                if (80..120).contains(&x) && (10..30).contains(&y) { c = [230, 20, 20, 255]; }
                px[(y * w + x) * 4..][..4].copy_from_slice(&c);
            }
        }
        let c = dominant_border_color(w, h, &px).unwrap();
        assert!((c[0] as i32 - 24).abs() <= 4 && (c[1] as i32 - 176).abs() <= 4 && (c[2] as i32 - 70).abs() <= 4, "{c:?}");
        // Transparent borders: nothing to detect. Empty picture: none.
        let clear = vec![0u8; 8 * 8 * 4];
        assert_eq!(dominant_border_color(8, 8, &clear), None);
        assert_eq!(dominant_border_color(0, 0, &[]), None);
        // A tiny picture is all border.
        assert_eq!(dominant_border_color(2, 2, &[0, 0, 255, 255].repeat(4)), Some([0, 0, 255]));
    }

    /// Tool: every transition at 3 points (rows of 8 kinds) in `RACCORD_SHEET`, to review the thumbnails.
    #[test]
    #[ignore]
    fn sheet_tool() {
        let Ok(out) = std::env::var("RACCORD_SHEET") else { return };
        let (w, h) = (192, 108);
        let (a, b) = demo_pair(w, h);
        let ps = [0.75f32, 0.58, 0.3];
        let cols = 8;
        let rows = K::ALL.len().div_ceil(cols);
        let (sw, sh) = (cols * (w + 4), rows * ps.len() * (h + 4) + rows * 8);
        let mut img = image::RgbaImage::from_pixel(sw as u32, sh as u32, image::Rgba([20, 24, 32, 255]));
        for (i, k) in K::ALL.into_iter().enumerate() {
            for (j, p) in ps.iter().enumerate() {
                let c = xfade(k, *p, &a, &b);
                let (ox, oy) = ((i % cols) * (w + 4), (i / cols) * (ps.len() * (h + 4) + 8) + j * (h + 4));
                for y in 0..h { for x in 0..w { let s = unpremul(c.px[y * w + x]); img.put_pixel((ox + x) as u32, (oy + y) as u32, image::Rgba(s)); } }
            }
        }
        img.save(out).unwrap();
    }

    #[test]
    fn premultiplied_round_trip() {
        for c in [[200u8, 100, 50, 255], [200, 100, 50, 128], [10, 20, 30, 0], [255, 255, 255, 1]] {
            let back = unpremul(premul(c));
            if c[3] == 0 { assert_eq!(back, [0; 4]); continue; }
            for i in 0..3 { assert!((back[i] as i32 - c[i] as i32).abs() <= (255 / c[3] as i32).max(1), "{c:?} {back:?}"); }
        }
        let mut d = solid(2, 1, [0, 0, 255, 255]);
        d.over(&Canvas::from_straight(2, 1, &[255, 0, 0, 128, 0, 0, 0, 0]));
        assert_eq!(unpremul(d.px[0])[3], 255);
        assert!(d.px[0][0] > 120 && d.px[0][2] > 120 && d.px[1] == [0, 0, 255, 255]);
    }

    #[test]
    fn partial_layer_fade_keeps_its_colour() {
        // Opaque red over transparent: half way, half-transparent RED (not dark red).
        let (a, b) = (solid(4, 2, [255, 0, 0, 255]), Canvas::new(4, 2));
        let x = xfade(K::Fade, 0.5, &a, &b);
        let s = unpremul(x.px[0]);
        assert!(s[0] >= 250 && s[3] == 127, "{s:?}");
        // Fade to black of a partial layer: colour through black, alpha linear, nothing outside the layers.
        let x = xfade(K::FadeBlack, 0.5, &a, &b);
        assert!(x.px[0][3] == 127 && x.px[0][0] < 40, "{:?}", x.px[0]);
        let x = xfade(K::FadeBlack, 0.5, &Canvas::new(4, 2), &Canvas::new(4, 2));
        assert!(x.px.iter().all(|p| *p == [0; 4]));
    }

    #[test]
    fn hard_edges_follow_ffmpeg() {
        let (a, b) = (solid(10, 4, [255, 0, 0, 255]), solid(10, 4, [0, 0, 255, 255]));
        // wipeleft at 0.5: columns > 5 show B.
        let x = xfade(K::WipeLeft, 0.5, &a, &b);
        assert_eq!(x.row(0).iter().filter(|p| p[2] == 255).count(), 4);
        assert!(x.row(0)[9][2] == 255 && x.row(0)[5][0] == 255);
        // Ends of the window: all A at progress 1, all B at 0. ffmpeg's hard edges compare strictly, so
        // one row and one column (13 pixels here) can show the other picture at the very ends.
        for k in K::ALL {
            let start = xfade(k, 1.0, &a, &b);
            let end = xfade(k, 0.0, &a, &b);
            let reds = |c: &Canvas| c.px.iter().filter(|p| p[0] > 200 && p[2] < 50).count();
            assert!(reds(&start) >= 27, "{k:?} début : {}", reds(&start));
            assert!(reds(&end) <= 10, "{k:?} fin : {}", reds(&end));
        }
    }

    #[test]
    fn every_kind_moves_from_a_to_b() {
        let (a, b) = demo_pair(96, 54);
        let d = |x: &Canvas, y: &Canvas| x.px.iter().zip(&y.px).map(|(p, q)| (0..3).map(|i| (p[i] as i32 - q[i] as i32).abs()).sum::<i32>() as f64).sum::<f64>() / x.px.len() as f64;
        for k in K::ALL {
            // Fades through black / white go away from both pictures first.
            if matches!(k, K::FadeBlack | K::FadeWhite) { continue; }
            let early = xfade(k, 0.8, &a, &b);
            let late = xfade(k, 0.2, &a, &b);
            assert!(d(&early, &a) < d(&late, &a) && d(&late, &b) < d(&early, &b), "{k:?}");
        }
    }

    #[test]
    fn draw_maps_and_rotates() {
        // 2x1 source: red | green. Identity placement copies it.
        let src = Pic::from_straight(2, 1, &[255, 0, 0, 255, 0, 255, 0, 255]);
        assert!(src.opaque);
        let mut d = Canvas::new(2, 1);
        draw(&mut d, &src, [[0.0, 0.0], [2.0, 0.0], [2.0, 1.0], [0.0, 1.0]], 1.0);
        assert_eq!(d.px, vec![[255, 0, 0, 255], [0, 255, 0, 255]]);
        // Rotated 90 degrees clockwise into a 1x2 column: red on top.
        let mut d = Canvas::new(1, 2);
        draw(&mut d, &src, [[1.0, 0.0], [1.0, 2.0], [0.0, 2.0], [0.0, 0.0]], 1.0);
        assert!(d.px[0][0] > 200 && d.px[1][1] > 200, "{:?}", d.px);
        // Half alpha over transparent.
        let mut d = Canvas::new(2, 1);
        draw(&mut d, &src, [[0.0, 0.0], [2.0, 0.0], [2.0, 1.0], [0.0, 1.0]], 0.5);
        assert_eq!(d.px[0], [128, 0, 0, 128]);
        // Scaled down 2x: one pixel, average colour.
        let mut d = Canvas::new(1, 1);
        draw(&mut d, &src, [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], 1.0);
        assert!((d.px[0][0] as i32 - 128).abs() <= 1 && (d.px[0][1] as i32 - 128).abs() <= 1);
        // 1:1 copy shifted out of the frame on the left and on the right keeps the right columns.
        let row = Pic::from_straight(4, 1, &[10, 0, 0, 255, 20, 0, 0, 255, 30, 0, 0, 255, 40, 0, 0, 255]);
        let mut d = Canvas::new(3, 1);
        draw(&mut d, &row, [[-2.0, 0.0], [2.0, 0.0], [2.0, 1.0], [-2.0, 1.0]], 1.0);
        assert_eq!(d.px.iter().map(|p| p[0]).collect::<Vec<_>>(), vec![30, 40, 0]);
        let mut d = Canvas::new(3, 1);
        draw(&mut d, &row, [[1.0, 0.0], [5.0, 0.0], [5.0, 1.0], [1.0, 1.0]], 1.0);
        assert_eq!(d.px.iter().map(|p| p[0]).collect::<Vec<_>>(), vec![0, 10, 20]);
        // A half-transparent picture is composited, not copied.
        let half = Pic::from_straight(1, 1, &[255, 0, 0, 128]);
        assert!(!half.opaque);
        let mut d = Canvas::filled(1, 1, [0, 0, 255, 255]);
        draw(&mut d, &half, [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], 1.0);
        assert!(d.px[0][0] > 120 && d.px[0][2] > 120 && d.px[0][3] == 255, "{:?}", d.px[0]);
    }

    #[test]
    fn xfade_reuses_its_buffer() {
        let (a, b) = (solid(8, 4, [255, 0, 0, 255]), solid(8, 4, [0, 0, 255, 255]));
        let first = xfade(K::WipeLeft, 0.5, &a, &b);
        // A buffer full of garbage of the right size gives the same picture; a wrong size is replaced.
        let garbage = Canvas { w: 8, h: 4, px: vec![[7, 7, 7, 7]; 32] };
        for k in K::ALL {
            assert_eq!(xfade_reuse(k, 0.37, &a, &b, garbage.clone()), xfade(k, 0.37, &a, &b), "{k:?}");
        }
        assert_eq!(xfade_reuse(K::WipeLeft, 0.5, &a, &b, Canvas::new(3, 3)), first);
    }

    #[test]
    fn threaded_rows_get_their_own_index() {
        // Big enough to be split over threads: every row must be called once, with its own y.
        let mut c = Canvas::new(400, 333);
        rows(&mut c, |y, o| for p in o.iter_mut() { p[0] = (y % 251) as u8; p[1] = p[1].wrapping_add(1); p[2] = (y / 251) as u8; });
        for y in 0..333 { assert!(c.row(y).iter().all(|p| p[0] as usize + 251 * p[2] as usize == y && p[1] == 1), "rang {y}"); }
        let mut c = Canvas::new(400, 333);
        rows_in(&mut c, 100, 300, &|y, o| for p in o.iter_mut() { p[3] = (y - 99) as u8; });
        assert!(c.row(99)[0][3] == 0 && c.row(100)[0][3] == 1 && c.row(299)[399][3] == 200 && c.row(300)[0][3] == 0);
    }
}
