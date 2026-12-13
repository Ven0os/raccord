//! Export (MP4 / GIF / MP3) and still capture with ffmpeg. The same graph feeds playback audio.
use crate::media::{ChildGuard, app_dir, command, fs as f};
use crate::model::{BlendMode, Clip, Ease, MaskMode, MediaType, Pose, Project, TrackKind, TransitionKind};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq)]
pub enum ExportState { Running(f32), Done, Failed(String) }

fn speed_of(c: &Clip) -> f64 {
    if c.speed.is_finite() { c.speed.clamp(0.25, 4.0) } else { 1.0 }
}
fn dur_of(c: &Clip) -> f64 {
    let sp = if c.ramped() { c.mean_speed().clamp(0.1, 10.0) } else { speed_of(c) };
    let d = (c.out - c.input) / sp;
    if d.is_finite() { d.max(0.0) } else { 0.0 }
}
pub(crate) fn timeline_end(p: &Project) -> f64 {
    p.tracks.iter().flat_map(|t| &t.clips).filter(|c| dur_of(c) > 0.0).map(|c| c.start.max(0.0) + dur_of(c)).fold(0.0, f64::max)
}
fn even(n: f64) -> u32 { (((n / 2.0).round() * 2.0) as i64).max(2) as u32 }

/// Splits a tempo factor into atempo steps each within 0.5..2.
fn atempo_chain(speed: f64) -> Vec<String> {
    let mut parts = vec![];
    let mut s = speed;
    while s > 2.0 { parts.push(2.0); s /= 2.0; }
    while s < 0.5 { parts.push(0.5); s /= 0.5; }
    if (s - 1.0).abs() > 1e-9 || parts.is_empty() { parts.push(s); }
    parts.into_iter().map(|p| format!("atempo={}", f(p))).collect()
}

/// Tone filters of a clip's sound: bass and treble shelves (gains in dB, clamped to -12..12).
fn eq_filters(c: &Clip) -> Vec<String> {
    let g = |v: f32| if v.is_finite() { v.clamp(-12.0, 12.0) as f64 } else { 0.0 };
    let mut out = vec![];
    if g(c.bass).abs() >= 0.05 { out.push(format!("bass=g={}", f(g(c.bass)))); }
    if g(c.treble).abs() >= 0.05 { out.push(format!("treble=g={}", f(g(c.treble)))); }
    out
}

/// Inputs + filter graph shared by export (from = 0, with video) and playback audio (from >= 0, audio only).
pub(crate) struct Graph { pub args: Vec<String>, pub filters: Vec<String>, pub vout: Option<String>, pub aout: Option<String>, pub duration: f64 }

/// Rendering options of the graph.
#[derive(Clone, Copy)]
pub(crate) struct Opts {
    /// Output frame size (even).
    pub w: u32,
    pub h: u32,
    pub fps: f64,
    pub video: bool,
    pub audio: bool,
    /// Limits the rendered duration (still frames).
    pub max_dur: Option<f64>,
}

pub(crate) fn build_graph(p: &Project, titles: &HashMap<u64, PathBuf>, from: f64, with_video: bool) -> Result<Graph, String> {
    let o = Opts { w: even(p.width as f64), h: even(p.height as f64), fps: p.fps.clamp(1, 120) as f64, video: with_video, audio: true, max_dur: None };
    build(p, titles, from, &o)
}

/// What a video-track clip draws.
enum Src { Media { path: PathBuf, image: bool, sw: f64, sh: f64, dur: f64 }, Overlay(PathBuf) }

fn picture(p: &Project, overlays: &HashMap<u64, PathBuf>, c: &Clip) -> Result<Option<Src>, String> {
    match c.media_id {
        None => {
            if c.title.is_none() && c.shape.is_none() { return Ok(None); }
            let path = overlays.get(&c.id).cloned().ok_or_else(|| if crate::i18n::english() { format!("Title picture missing for clip {}.", c.id) } else { format!("Image du titre manquante pour le clip {}.", c.id) })?;
            Ok(Some(Src::Overlay(path)))
        }
        Some(id) => {
            let m = p.media(id).ok_or_else(|| if crate::i18n::english() { format!("Media not found: {id}.") } else { format!("Média introuvable : {id}.") })?;
            if m.kind == MediaType::Audio { return Ok(None); }
            if !m.path.is_file() { return Err(if crate::i18n::english() { format!("File not found: {}", m.path.display()) } else { format!("Fichier introuvable : {}", m.path.display()) }); }
            Ok(Some(Src::Media { path: m.path.clone(), image: m.kind == MediaType::Image, sw: m.width.max(1) as f64, sh: m.height.max(1) as f64,
                dur: if m.duration > 0.0 { m.duration } else { f64::INFINITY } }))
        }
    }
}

/// `e` applied to the progress expression `u` (0..1).
fn ease_of(e: Ease, u: &str) -> String {
    match e {
        Ease::Linear => u.to_string(),
        Ease::In => format!("({u})*({u})"),
        Ease::Out => format!("(1-(1-{u})*(1-{u}))"),
        Ease::InOut => format!("({u})*({u})*(3-2*({u}))"),
    }
}
/// Eased motion progress 0..1 as an ffmpeg expression of `t` (clip-local time = t + toff).
fn ease_expr(c: &Clip, toff: f64) -> String {
    let u = format!("clip((t+{})/{},0,1)", f(toff), f(dur_of(c).max(1e-6)));
    ease_of(c.motion.map(|m| m.ease).unwrap_or_default(), &u)
}
/// Keyframed value `val` along the clip as an ffmpeg expression of `var` (clip-local time = var + toff):
/// the first value plus each step between two keyframes, eased. A flat sum, so long lists stay shallow.
fn key_expr(c: &Clip, var: &str, toff: f64, val: impl Fn(&Pose) -> f64) -> String {
    let k = &c.keys;
    let mut s = f(val(&k[0].pose()));
    for w in k.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        let dv = val(&b.pose()) - val(&a.pose());
        if dv.abs() < 1e-9 { continue; }
        let u = format!("clip(({var}+{})/{},0,1)", f(toff - a.t), f((b.t - a.t).max(1e-6)));
        s.push_str(&format!("+({})*{}", f(dv), ease_of(a.ease, &u)));
    }
    s
}
/// Value of `val` when it does not change along the clip (keyframes: the first one).
fn cval(c: &Clip, val: impl Fn(&Pose) -> f32) -> f32 {
    match c.keys.first() { Some(k) => val(&k.pose()), None => val(&c.base_pose()) }
}
/// Overlay x/y (centered on the clip pose; `k` = output px per project px).
fn pos_expr(c: &Clip, toff: f64, k: f64) -> (String, String) {
    if !c.keys.is_empty() {
        let ex = key_expr(c, "t", toff, |p| p.x as f64 * k);
        let ey = key_expr(c, "t", toff, |p| p.y as f64 * k);
        return (format!("'(W-w)/2+{ex}'"), format!("'(H-h)/2+{ey}'"));
    }
    match c.motion {
        None => (format!("(W-w)/2+{}", f(c.x as f64 * k)), format!("(H-h)/2+{}", f(c.y as f64 * k))),
        Some(m) => {
            let e = ease_expr(c, toff);
            (format!("'(W-w)/2+{}+{}*{e}'", f(c.x as f64 * k), f((m.end_x - c.x) as f64 * k)),
             format!("'(H-h)/2+{}+{}*{e}'", f(c.y as f64 * k), f((m.end_y - c.y) as f64 * k)))
        }
    }
}

struct Ctx { args: Vec<String>, filters: Vec<String>, n_in: usize, n_lbl: usize, wf: f64, hf: f64, k: f64, fps: f64, masks: HashMap<u64, PathBuf> }
impl Ctx {
    fn input(&mut self, a: Vec<String>, path: &Path) -> usize {
        self.args.extend(a);
        self.args.push("-i".into());
        self.args.push(path.to_string_lossy().into_owned());
        self.n_in += 1;
        self.n_in - 1
    }
    fn label(&mut self, p: &str) -> String { self.n_lbl += 1; format!("{p}{}", self.n_lbl) }

    /// Forward source frames over source [s_a, s_b] (may reach outside the media: edge frames are cloned),
    /// played at `sp`, at fps. Returns the chain (starting with the input pad) and the lead to trim.
    fn source_part(&mut self, path: &Path, dur: f64, sp: f64, s_a: f64, s_b: f64) -> (Vec<String>, f64) {
        let mut ch = vec![];
        let mut ca = s_a.max(0.0);
        let mut cb = s_b.min(dur);
        let pad_start = (ca - s_a) / sp;
        let mut lead = 0.0;
        if cb - ca < 0.1 {
            if ca > 0.0 { let na = (cb - 0.1).max(0.0); lead = (ca - na) / sp; ca = na; } else { cb = (ca + 0.1).min(dur); }
        }
        let pad_stop = (s_b - cb).max(0.0) / sp + 0.5;
        let i = self.input(vec!["-ss".into(), f(ca), "-t".into(), f((cb - ca).max(0.04))], path);
        ch.push(format!("[{i}:v]setpts=(PTS-STARTPTS)/{}", f(sp)));
        ch.push(format!("fps={}", f(self.fps)));
        ch.push(format!("tpad=start_duration={}:stop_duration={}:start_mode=clone:stop_mode=clone", f(pad_start), f(pad_stop)));
        (ch, lead)
    }

    /// Speed-ramped clip over timeline [a, b]: like `source_part`, with each frame placed where the ramp
    /// shows it (the inverse of the clip's source mapping, as a setpts expression).
    fn ramp_part(&mut self, c: &Clip, path: &Path, dur: f64, a: f64, b: f64) -> (Vec<String>, f64) {
        let (ta, tb) = (a - c.start, b - c.start);
        let (s_a, s_b) = (c.source_time(a), c.source_time(b));
        let mut ca = s_a.max(0.0);
        let mut cb = s_b.min(dur);
        if cb - ca < 0.1 { if ca > 0.0 { ca = (cb - 0.1).max(0.0); } else { cb = (ca + 0.1).min(dur); } }
        let o = c.local_of_source(ca) - ta;
        let (s0, s1, d) = (c.speed, c.end_speed(), c.duration());
        let total = c.out - c.input;
        let kk = (s1 - s0) / d.max(1e-9);
        let sv = format!("({}+(PTS-STARTPTS)*TB)", f(ca - c.input));
        let inv = format!("if(lt({sv},0),{sv}/{s0},if(gt({sv},{tot}),{d}+({sv}-{tot})/{s1},(-{s0}+sqrt({s0}*{s0}+2*{kk}*{sv}))/{kk}))",
            s0 = f(s0), s1 = f(s1), tot = f(total), d = f(d), kk = f(kk));
        let base = c.local_of_source(ca);
        let i = self.input(vec!["-ss".into(), f(ca), "-t".into(), f((cb - ca).max(0.04))], path);
        let pad_stop = (tb - c.local_of_source(cb)).max(0.0) + 0.5;
        (vec![
            format!("[{i}:v]setpts='({inv}-{})/TB'", f(base)),
            format!("fps={}", f(self.fps)),
            format!("tpad=start_duration={}:stop_duration={}:start_mode=clone:stop_mode=clone", f(o.max(0.0)), f(pad_stop)),
        ], (-o).max(0.0))
    }

    /// Mask of clip `c` over timeline [a, b] applied to the picture (`fw` wide, as fitted): the
    /// coverage pictures come from `render_overlays` (one, or one per frame for a tracked mask).
    fn mask_chain(&mut self, c: &Clip, a: f64, len: f64, fw: u32) -> Option<String> {
        let m = c.mask.as_ref()?;
        let path = self.masks.get(&c.id)?.clone();
        let fps = self.fps;
        let j = if path.is_dir() {
            let first = ((a - c.start) * fps).round().max(0.0) as i64;
            self.input(vec!["-framerate".into(), f(fps), "-start_number".into(), first.to_string()], &path.join("%05d.png"))
        } else {
            self.input(vec!["-loop".into(), "1".into(), "-framerate".into(), f(fps), "-t".into(), f(len + 1.0)], &path)
        };
        let t = self.label("mk");
        let mk = format!("[{j}:v]format=gray,setpts=PTS-STARTPTS,tpad=stop_mode=clone:stop_duration={}[{t}m]", f(len + 1.0));
        Some(match m.mode {
            MaskMode::Keep => format!("format=rgba,split[{t}a][{t}b];[{t}b]alphaextract[{t}c];{mk};[{t}c][{t}m]blend=all_mode=multiply:shortest=1[{t}d];[{t}a][{t}d]alphamerge"),
            MaskMode::Blur | MaskMode::Pixelate => {
                let fx = if m.mode == MaskMode::Blur {
                    format!("gblur=sigma={}", f(crate::mask::sigma(m.amount, fw as usize) as f64))
                } else {
                    let n = crate::mask::block(m.amount, fw as usize);
                    format!("pixelize=w={n}:h={n}:m=avg")
                };
                format!("format=rgba,split[{t}a][{t}b];[{t}b]{fx},format=rgba[{t}e];{mk};[{t}e][{t}m]alphamerge[{t}f];[{t}a][{t}f]overlay=shortest=1:format=auto")
            }
        })
    }

    /// Reversed clip over timeline [a, b], already fitted to `fw x fh`. Read in pieces of about 5 s, each
    /// reversed on its own (the reverse filter buffers every frame), then joined: memory stays bounded.
    fn reversed_part(&mut self, c: &Clip, path: &Path, dur: f64, a: f64, b: f64, fw: u32, fh: u32) -> Vec<String> {
        let sp = speed_of(c);
        let piece = ((5.0 * self.fps).round() / self.fps).max(1.0);
        let mut labels = String::new();
        let mut n = 0;
        let mut t = a;
        while t < b - 1e-6 {
            let e = (t + piece).min(b);
            let (r_lo, r_hi) = (c.out - (e - c.start) * sp, c.out - (t - c.start) * sp);
            let (parts, lead) = self.source_part(path, dur, sp, r_lo, r_hi);
            let l = self.label("rev");
            self.filters.push(format!("{},trim=start={}:end={},setpts=PTS-STARTPTS,scale={fw}:{fh},setsar=1,reverse,setpts=PTS-STARTPTS[{l}]",
                parts.join(","), f(lead), f(lead + (e - t))));
            labels.push_str(&format!("[{l}]"));
            n += 1;
            t = e;
        }
        vec![
            format!("{labels}concat=n={n}:v=1:a=0"),
            "tpad=stop_mode=clone:stop_duration=0.5".into(),
            format!("trim=duration={}", f(b - a)),
            "setpts=PTS-STARTPTS".into(),
        ]
    }

    /// Picture of clip `c` over timeline [a, b] (may reach outside the clip: edge frames are frozen).
    /// Returns a label whose stream starts at pts 0, at fps, exactly b - a long, positioned later by overlay.
    fn segment(&mut self, c: &Clip, src: &Src, a: f64, b: f64) -> String {
        let len = b - a;
        let fps = self.fps;
        let mut ch: Vec<String> = vec![];
        // Fit (contain) at the largest scale the clip reaches; motion scales down from there.
        let s0 = (cval(c, |p| p.scale) as f64).max(0.01);
        let s1 = if c.keys.is_empty() { c.motion.map(|m| (m.end_scale as f64).max(0.01)).unwrap_or(s0) } else { s0 };
        let smax = s0.max(s1).max(c.pose_max(|p| p.scale) as f64);
        let (wf, hf) = (self.wf, self.hf);
        let fit_dims = |sw: f64, sh: f64| { let fit = (wf / sw).min(hf / sh) * smax; (even(sw * fit), even(sh * fit)) };
        let mut prescaled = false;
        let (sw, sh, is_media_image, has_fx, lead) = match src {
            Src::Overlay(path) if path.is_dir() => {
                // Animated title: frame k of the sequence is clip time k / fps.
                let first = ((a - c.start) * fps).round().max(0.0) as i64;
                let i = self.input(vec!["-framerate".into(), f(fps), "-start_number".into(), first.to_string()], &path.join("%05d.png"));
                ch.push(format!("[{i}:v]setpts=PTS-STARTPTS,tpad=stop_mode=clone:stop_duration={}", f(len + 1.0)));
                (self.wf, self.hf, false, false, 0.0)
            }
            Src::Overlay(path) => {
                let i = self.input(vec!["-loop".into(), "1".into(), "-framerate".into(), f(fps), "-t".into(), f(len + 1.0)], path);
                ch.push(format!("[{i}:v]setpts=PTS-STARTPTS"));
                (self.wf, self.hf, false, false, 0.0)
            }
            Src::Media { path, image: true, sw, sh, .. } => {
                let i = self.input(vec!["-loop".into(), "1".into(), "-framerate".into(), f(fps), "-t".into(), f(len + 1.0)], path);
                ch.push(format!("[{i}:v]setpts=PTS-STARTPTS"));
                (*sw, *sh, true, true, 0.0)
            }
            Src::Media { path, image: false, sw, sh, dur } if c.reverse => {
                let (fw, fh) = fit_dims(*sw, *sh);
                ch = self.reversed_part(c, path, *dur, a, b, fw, fh);
                prescaled = true;
                (*sw, *sh, false, true, 0.0)
            }
            Src::Media { path, image: false, sw, sh, dur } if c.ramped() => {
                let (parts, lead) = self.ramp_part(c, path, *dur, a, b);
                ch = parts;
                (*sw, *sh, false, true, lead)
            }
            Src::Media { path, image: false, sw, sh, dur } => {
                let sp = speed_of(c);
                let cin = c.input.max(0.0);
                let s_a = cin + (a - c.start) * sp;
                let s_b = cin + (b - c.start) * sp;
                let (parts, lead) = self.source_part(path, *dur, sp, s_a, s_b);
                ch = parts;
                (*sw, *sh, false, true, lead)
            }
        };
        if !prescaled {
            ch.push(format!("trim=start={}:end={}", f(lead), f(lead + len)));
            ch.push("setpts=PTS-STARTPTS".into());
            let (fw, fh) = fit_dims(sw, sh);
            ch.push(format!("scale={fw}:{fh}"));
            ch.push("setsar=1".into());
        }
        if has_fx {
            let fx = clip_filters(c, self.k);
            if !fx.is_empty() {
                let tag = self.label("fx");
                ch.push(if is_media_image || needs_alpha(&fx) { alpha_safe(&fx, &tag, is_media_image) } else { fx });
            }
            if let Some(mc) = self.mask_chain(c, a, len, fit_dims(sw, sh).0) { ch.push(mc); }
        }
        ch.push("format=yuva420p".into());
        let dur = dur_of(c);
        let fi = c.fade_in.clamp(0.0, dur);
        let fo = c.fade_out.clamp(0.0, dur);
        if fi > 0.0 {
            let st = c.start - a;
            if st >= 0.0 { if st < len { ch.push(format!("fade=t=in:st={}:d={}:alpha=1", f(st), f(fi))); } }
            else if st + fi > 0.0 { ch.push(format!("fade=t=in:st=0:d={}:alpha=1", f(st + fi))); }
        }
        if fo > 0.0 {
            let st = c.start + dur - fo - a;
            if st >= 0.0 { if st < len { ch.push(format!("fade=t=out:st={}:d={}:alpha=1", f(st), f(fo))); } }
            else if st + fo > 0.0 { ch.push(format!("fade=t=out:st=0:d={}:alpha=1", f(st + fo))); }
        }
        let toff = a - c.start;
        if c.animates(|p| p.opacity) {
            // One alpha factor per frame, sent to colorchannelmixer: far faster than a per-pixel geq.
            static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let name = format!("colorchannelmixer@op{}", N.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
            let (mut cmds, mut last) = (vec![], -1.0f64);
            let frames = (len * fps).ceil().max(1.0) as i64;
            for k in 0..=frames {
                let tt = k as f64 / fps;
                let v = (c.pose_at(c.start + toff + tt).opacity.clamp(0.0, 1.0) as f64 * 1000.0).round() / 1000.0;
                if v != last { cmds.push(format!("{} {name} aa {}", f(tt), f(v))); last = v; }
            }
            ch.push(format!("sendcmd=c='{}'", cmds.join(";")));
            ch.push(format!("{name}=aa={}", f(c.pose_at(c.start + toff).opacity.clamp(0.0, 1.0) as f64)));
        } else {
            let opacity = (cval(c, |p| p.opacity) as f64).clamp(0.0, 1.0);
            if opacity < 1.0 { ch.push(format!("colorchannelmixer=aa={}", f(opacity))); }
        }
        if c.animates(|p| p.rotation) {
            let e = key_expr(c, "t", toff, |p| (p.rotation as f64).to_radians());
            ch.push(format!("rotate=a='{e}':ow='ceil(hypot(iw,ih)/2)*2':oh='ceil(hypot(iw,ih)/2)*2':c=black@0"));
        } else {
            let rot = cval(c, |p| p.rotation) as f64;
            if rot.is_finite() && rot.rem_euclid(360.0).min(360.0 - rot.rem_euclid(360.0)) > 0.01 {
                let r = f(rot.to_radians());
                ch.push(format!("rotate=a={r}:ow='ceil(rotw({r})/2)*2':oh='ceil(roth({r})/2)*2':c=none"));
            }
        }
        if !c.keys.is_empty() {
            if c.animates(|p| p.scale) {
                let kk = format!("(({})/{})", key_expr(c, "t", toff, |p| (p.scale as f64).max(0.01)), f(smax));
                ch.push(format!("scale=w='max(2,trunc(iw*{kk}/2)*2)':h='max(2,trunc(ih*{kk}/2)*2)':eval=frame"));
            } else if (s0 / smax - 1.0).abs() > 1e-6 {
                let k0 = s0 / smax;
                ch.push(format!("scale=w='max(2,trunc(iw*{}/2)*2)':h='max(2,trunc(ih*{}/2)*2)'", f(k0), f(k0)));
            }
        } else if let Some(m) = c.motion {
            let k0 = s0 / smax;
            let k1 = (m.end_scale as f64).max(0.01) / smax;
            if (k0 - k1).abs() > 1e-6 {
                let kk = format!("({}+{}*{})", f(k0), f(k1 - k0), ease_expr(c, a - c.start));
                ch.push(format!("scale=w='max(2,trunc(iw*{kk}/2)*2)':h='max(2,trunc(ih*{kk}/2)*2)':eval=frame", ));
            } else if (k0 - 1.0).abs() > 1e-6 {
                ch.push(format!("scale=w='max(2,trunc(iw*{}/2)*2)':h='max(2,trunc(ih*{}/2)*2)'", f(k0), f(k0)));
            }
        }
        let out = self.label("seg");
        self.filters.push(format!("{}[{out}]", ch.join(",")));
        out
    }
}

/// Shortest run of plain overlays batched into one input (imported subtitles). Below it, each clip keeps
/// its own input, so ordinary projects build exactly the same graph as before.
const RUN_MIN: usize = 16;

/// A title / shape clip drawn as is: no motion, rotation, opacity, fades or transition.
fn plain_overlay(c: &Clip, overlays: &HashMap<u64, PathBuf>) -> bool {
    c.media_id.is_none() && (c.title.is_some() || c.shape.is_some()) && overlays.contains_key(&c.id) && c.motion.is_none()
        && c.rotation.rem_euclid(360.0).min(360.0 - c.rotation.rem_euclid(360.0)) <= 0.01
        && c.opacity >= 1.0 && c.fade_in <= 0.0 && c.fade_out <= 0.0 && c.keys.is_empty() && c.blend == BlendMode::Normal
}

/// Length of the run of plain overlays at the head of `items` sharing the same scale and position.
fn plain_run_len(items: &[(&Clip, f64, f64)], overlays: &HashMap<u64, PathBuf>, in_span: &dyn Fn(u64) -> bool) -> usize {
    let ok = |c: &Clip| plain_overlay(c, overlays) && !in_span(c.id);
    let Some((first, _, _)) = items.first() else { return 0 };
    if !ok(first) { return 0; }
    let same = |c: &Clip| c.scale == first.scale && c.x == first.x && c.y == first.y;
    let mut n = 1;
    while n < items.len() && ok(items[n].0) && same(items[n].0) && items[n].1 >= items[n - 1].2 - 1e-6 { n += 1; }
    n
}

/// ffconcat script showing each overlay over its [a, b] and a transparent frame in the gaps.
fn concat_script(run: &[(String, f64, f64)], blank: &str) -> String {
    let mut s = String::from("ffconcat version 1.0\n");
    for (i, (file, a, b)) in run.iter().enumerate() {
        s.push_str(&format!("file '{file}'\nduration {}\n", f(b - a)));
        if let Some((_, na, _)) = run.get(i + 1) {
            if na - b > 1e-4 { s.push_str(&format!("file '{blank}'\nduration {}\n", f(na - b))); }
        }
    }
    // The concat demuxer ignores the duration of the last entry: repeat it.
    if let Some((file, _, _)) = run.last() { s.push_str(&format!("file '{file}'\n")); }
    s
}

impl Ctx {
    /// One input (ffconcat slideshow) for a run of plain overlays. Returns (label, x, y, ga, gb).
    fn title_run(&mut self, run: &[(&Clip, f64, f64)], overlays: &HashMap<u64, PathBuf>, from: f64, k: f64, w: u32, h: u32) -> Result<(String, String, String, f64, f64), String> {
        let first = run[0].0;
        let dir = overlays.get(&first.id).and_then(|p| p.parent()).map(Path::to_path_buf).ok_or(crate::i18n::t("Dossier des titres introuvable.", "Titles folder not found."))?;
        let blank = dir.join("blank.png");
        if !blank.is_file() {
            image::RgbaImage::new(w.max(2), h.max(2)).save(&blank).map_err(|e| if crate::i18n::english() { format!("Cannot write the title: {e}") } else { format!("Impossible d'écrire le titre : {e}") })?;
        }
        let entries: Vec<(String, f64, f64)> = run.iter().map(|(c, a, b)| {
            let name = overlays[&c.id].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            (name, *a, *b)
        }).collect();
        let tag = self.label("run");
        let script = dir.join(format!("{tag}.ffconcat"));
        std::fs::write(&script, concat_script(&entries, "blank.png")).map_err(|e| if crate::i18n::english() { format!("Cannot write the title: {e}") } else { format!("Impossible d'écrire le titre : {e}") })?;
        let (a0, b1) = (run[0].1, run[run.len() - 1].2);
        let i = self.input(vec!["-f".into(), "concat".into(), "-safe".into(), "0".into()], &script);
        let s = (first.scale as f64).max(0.01);
        let (fw, fh) = (even(self.wf * s), even(self.hf * s));
        let (ga, gb) = (a0 - from, b1 - from);
        let sh = self.label("sh");
        self.filters.push(format!("[{i}:v]fps={},format=yuva420p,tpad=stop_mode=clone:stop_duration=1,trim=duration={},setpts=PTS-STARTPTS,scale={fw}:{fh},setsar=1,setpts=PTS+{}/TB[{sh}]",
            f(self.fps), f(b1 - a0), f(ga)));
        let (x, y) = pos_expr(first, from - first.start, k);
        Ok((sh, x, y, ga, gb))
    }
}

pub(crate) fn build(p: &Project, overlays: &HashMap<u64, PathBuf>, from: f64, o: &Opts) -> Result<Graph, String> {
    let (w_, h_) = (o.w.max(2), o.h.max(2));
    let (wf, hf) = (w_ as f64, h_ as f64);
    let fps = o.fps.clamp(1.0, 120.0);
    let total = timeline_end(p);
    let from = from.max(0.0);
    let mut d = total - from;
    if let Some(m) = o.max_dur { d = d.min(m); }
    if !(d > 0.0) { return Err(crate::i18n::t("La timeline est vide.", "The timeline is empty.").into()); }
    let k = hf / (p.height.max(1) as f64);
    let masks = overlays.iter().filter(|(id, _)| **id & MASK_BIT != 0).map(|(id, p)| (*id & !MASK_BIT, p.clone())).collect();
    let mut cx = Ctx { args: vec![], filters: vec![], n_in: 0, n_lbl: 0, wf, hf, k, fps, masks };
    let spans = p.transitions();
    let mut vout = None;
    if o.video {
        cx.filters.push(format!("color=c=black:s={w_}x{h_}:r={}:d={},format=yuv420p[base0]", f(fps), f(d)));
        let mut base = "base0".to_string();
        let g1 = from + d;
        // First video track is drawn on top, so overlay bottom track first.
        for (ti, track) in p.tracks.iter().enumerate().rev() {
            if track.kind != TrackKind::Video || track.hidden { continue; }
            let find = |id: u64| track.clips.iter().find(|c| c.id == id);
            let mut tspans = vec![];
            for s in spans.iter().filter(|s| s.track == ti) {
                let (Some(a), Some(b)) = (find(s.a), find(s.b)) else { continue };
                if dur_of(a) <= 0.0 || dur_of(b) <= 0.0 { continue; }
                // A window already started before `from` cannot be rendered from its middle: cut instead.
                if s.center - s.half < from - 1e-9 || s.center - s.half >= g1 { continue; }
                let (Some(sa), Some(sb)) = (picture(p, overlays, a)?, picture(p, overlays, b)?) else { continue };
                tspans.push((*s, a, sa, b, sb));
            }
            // Visible part [a, b] of each clip. The window is checked BEFORE `picture`: a still capture only
            // renders the overlays near its time, and clips far before it must not ask for theirs.
            let mut items: Vec<(&Clip, f64, f64)> = vec![];
            for clip in &track.clips {
                let dur = dur_of(clip);
                if !(dur > 0.0) { continue; }
                let head = tspans.iter().find(|t| t.0.b == clip.id).map(|t| t.0.half).unwrap_or(0.0);
                let tail = tspans.iter().find(|t| t.0.a == clip.id).map(|t| t.0.half).unwrap_or(0.0);
                let start = clip.start.max(0.0);
                let a = (start + head).max(from);
                let b = (start + dur - tail).min(g1);
                if b - a < 1e-3 { continue; }
                items.push((clip, a, b));
            }
            let in_span = |id: u64| tspans.iter().any(|t| t.0.a == id || t.0.b == id);
            let mut i = 0;
            while i < items.len() {
                let n = plain_run_len(&items[i..], overlays, &in_span);
                if n >= RUN_MIN {
                    // Many plain titles in a row (imported subtitles): one input for the whole run.
                    let run = &items[i..i + n];
                    let (sh, x, y, ga, gb) = cx.title_run(run, overlays, from, k, w_, h_)?;
                    let next = cx.label("base");
                    cx.filters.push(format!("[{base}][{sh}]overlay=x={x}:y={y}:eof_action=pass:enable='between(t,{},{})'[{next}]", f(ga), f(gb)));
                    base = next;
                    i += n;
                    continue;
                }
                let (clip, a, b) = items[i];
                i += 1;
                let Some(src) = picture(p, overlays, clip)? else { continue };
                let seg = cx.segment(clip, &src, a, b);
                let (x, y) = pos_expr(clip, from - clip.start, k);
                let (ga, gb) = (a - from, b - from);
                let sh = cx.label("sh");
                cx.filters.push(format!("[{seg}]setpts=PTS+{}/TB[{sh}]", f(ga)));
                let next = cx.label("base");
                if clip.blend != BlendMode::Normal {
                    // The layer alone on a transparent frame, mixed with the picture below by the blend
                    // mode, then laid over it through its own alpha.
                    let (can, b1, b2, l1, l2, la, bl, lc, bm) = (cx.label("bc"), cx.label("bb"), cx.label("bb"), cx.label("bl"), cx.label("bl"), cx.label("ba"), cx.label("bx"), cx.label("bl"), cx.label("bm"));
                    cx.filters.push(format!("color=c=black@0:s={w_}x{h_}:r={}:d={},format=yuva420p[{can}]", f(fps), f(d)));
                    cx.filters.push(format!("[{can}][{sh}]overlay=x={x}:y={y}:eof_action=pass:format=yuv420:enable='between(t,{},{})',format=gbrap,split[{l1}][{l2}]", f(ga), f(gb)));
                    cx.filters.push(format!("[{base}]format=gbrp,split[{b1}][{b2}]"));
                    cx.filters.push(format!("[{l2}]alphaextract[{la}]"));
                    cx.filters.push(format!("[{l1}]format=gbrp[{lc}]"));
                    cx.filters.push(format!("[{b1}][{lc}]blend=all_mode={}[{bl}]", clip.blend.ffmpeg()));
                    cx.filters.push(format!("[{bl}][{la}]alphamerge[{bm}]"));
                    cx.filters.push(format!("[{b2}][{bm}]overlay=format=auto,format=yuv420p[{next}]"));
                } else {
                    cx.filters.push(format!("[{base}][{sh}]overlay=x={x}:y={y}:eof_action=pass:enable='between(t,{},{})'[{next}]", f(ga), f(gb)));
                }
                base = next;
            }
            for (s, a, sa, b, sb) in &tspans {
                let (wa, wb) = (s.center - s.half, s.center + s.half);
                if wa >= g1 { continue; }
                let len = wb - wa;
                let layer = |cx: &mut Ctx, c: &Clip, src: &Src| -> String {
                    let seg = cx.segment(c, src, wa, wb);
                    let can = cx.label("can");
                    cx.filters.push(format!("color=c=black@0:s={w_}x{h_}:r={}:d={},format=yuva420p[{can}]", f(fps), f(len)));
                    let (x, y) = pos_expr(c, wa - c.start, k);
                    let l = cx.label("lay");
                    cx.filters.push(format!("[{can}][{seg}]overlay=x={x}:y={y}:eof_action=pass:format=yuv420,setsar=1[{l}]"));
                    l
                };
                let la = layer(&mut cx, a, sa);
                let lb = layer(&mut cx, b, sb);
                let xf = cx.label("xf");
                let name = s.kind.xfade();
                let len_s = f(len);
                // xfade runs plane by plane. In gbrap every plane has the full size and black is 0, so the
                // result is exactly the preview's (compose.rs), which applies the same formulas in RGB.
                if matches!(s.kind, TransitionKind::FadeBlack | TransitionKind::FadeWhite) {
                    // xfade would also fade the alpha towards opaque black/white and darken the tracks below:
                    // the colour goes through black/white, the alpha is a plain cross-fade.
                    let (a1, a2, b1, b2, aa, ab, xc, xa) = (cx.label("t"), cx.label("t"), cx.label("t"), cx.label("t"), cx.label("t"), cx.label("t"), cx.label("t"), cx.label("t"));
                    cx.filters.push(format!("[{la}]format=gbrap,split[{a1}][{a2}]"));
                    cx.filters.push(format!("[{lb}]format=gbrap,split[{b1}][{b2}]"));
                    cx.filters.push(format!("[{a1}][{b1}]xfade=transition={name}:duration={len_s}:offset=0[{xc}]"));
                    cx.filters.push(format!("[{a2}]alphaextract[{aa}]"));
                    cx.filters.push(format!("[{b2}]alphaextract[{ab}]"));
                    cx.filters.push(format!("[{aa}][{ab}]xfade=transition=fade:duration={len_s}:offset=0[{xa}]"));
                    cx.filters.push(format!("[{xc}][{xa}]alphamerge,format=yuva420p[{xf}]"));
                } else {
                    // A layer that covers only part of the frame (picture in picture, title, opacity) is mixed
                    // premultiplied: with straight colour it would fade through black.
                    let (pa, pb) = (cx.label("pm"), cx.label("pm"));
                    cx.filters.push(format!("[{la}]format=gbrap,premultiply=inplace=1[{pa}]"));
                    cx.filters.push(format!("[{lb}]format=gbrap,premultiply=inplace=1[{pb}]"));
                    cx.filters.push(format!("[{pa}][{pb}]xfade=transition={name}:duration={len_s}:offset=0,unpremultiply=inplace=1,format=yuva420p[{xf}]"));
                }
                let (ga, gb) = (wa - from, wb - from);
                let sh = cx.label("sh");
                cx.filters.push(format!("[{xf}]trim=duration={},setpts=PTS-STARTPTS+{}/TB[{sh}]", f(len), f(ga)));
                let next = cx.label("base");
                cx.filters.push(format!("[{base}][{sh}]overlay=x=0:y=0:eof_action=pass:enable='between(t,{},{})'[{next}]", f(ga), f(gb)));
                base = next;
            }
        }
        cx.filters.push(format!("[{base}]format=yuv420p[vout]"));
        vout = Some("[vout]".to_string());
    }
    let mut aout = None;
    if o.audio {
        let mut audio = vec!["[abase]".to_string()];
        cx.filters.push(format!("anullsrc=r=48000:cl=stereo,atrim=0:{}[abase]", f(d)));
        // One bus per track (its clips at the track's level); ducked buses go down under the others.
        let mut buses: Vec<(String, bool)> = vec![];
        for track in &p.tracks {
            if track.muted { continue; }
            let tvol = if track.volume.is_finite() { track.volume.clamp(0.0, 4.0) as f64 } else { 1.0 };
            if tvol <= 0.0 { continue; }
            let first_clip = audio.len();
            let is_video_track = track.kind == TrackKind::Video;
            for clip in &track.clips {
                let dur = dur_of(clip);
                if !(dur > 0.0) { continue; }
                let Some(mid) = clip.media_id else { continue };
                let m = p.media(mid).ok_or_else(|| if crate::i18n::english() { format!("Media not found: {mid}.") } else { format!("Média introuvable : {mid}.") })?;
                let volume = if clip.volume.is_finite() { cval(clip, |p| p.volume).max(0.0) as f64 } else { 1.0 };
                let vol_keyed = clip.animates(|p| p.volume);
                if !((volume > 0.0 || vol_keyed) && m.has_audio && m.kind != MediaType::Image && (!is_video_track || m.kind == MediaType::Video)) { continue; }
                if !m.path.is_file() { return Err(if crate::i18n::english() { format!("File not found: {}", m.path.display()) } else { format!("Fichier introuvable : {}", m.path.display()) }); }
                let head = spans.iter().find(|s| s.b == clip.id).map(|s| s.half).unwrap_or(0.0);
                let tail = spans.iter().find(|s| s.a == clip.id).map(|s| s.half).unwrap_or(0.0);
                let start = clip.start.max(0.0);
                let ea = start - head;
                let elen = head + dur + tail;
                if ea + elen <= from + 1e-9 || ea >= from + d { continue; }
                let sp = speed_of(clip);
                let s0 = clip.input.max(0.0) - head * sp;
                let mdur = if m.duration > 0.0 { m.duration } else { f64::INFINITY };
                // Reversed: source at ext-local l is rv - l * sp.
                let rev = clip.reverse;
                let rv = clip.out + head * sp;
                let ramp = clip.ramped() && !rev;
                // Source at ext-local l of a ramped clip.
                let rsrc = |l: f64| clip.input + clip.source_offset(l - head);
                // Source available over ext-local [la, lb] (timeline seconds from ea).
                let (la, lb) = if ramp {
                    ((head + clip.local_of_offset(-clip.input)).max(0.0), elen.min(head + clip.local_of_offset(mdur - clip.input)))
                } else if rev {
                    (((rv - mdur) / sp).max(0.0), (rv / sp).min(elen))
                } else {
                    ((0.0f64.max(s0) - s0) / sp, ((mdur.min(s0 + elen * sp)) - s0) / sp)
                };
                let fi = clip.fade_in.clamp(0.0, dur);
                let fo = clip.fade_out.clamp(0.0, dur);
                // (start, duration, fade in?) in ext-local time.
                let mut fades: Vec<(f64, f64, bool)> = vec![];
                if head > 0.0 { fades.push((0.0, 2.0 * head, true)); }
                if fi > 0.0 { fades.push((head, fi, true)); }
                if fo > 0.0 { fades.push((head + dur - fo, fo, false)); }
                if tail > 0.0 { fades.push((elen - 2.0 * tail, 2.0 * tail, false)); }
                // Playback starting inside: skip what we will not hear, but never into a running fade.
                let o_ = from - ea;
                let mut l0 = o_.max(0.0);
                for &(fs_, fd, _) in &fades { if fs_ < l0 && l0 < fs_ + fd { l0 = l0.min(fs_); } }
                let l0 = l0.max(la);
                if lb - l0 <= 0.01 { continue; }
                let ss = if ramp { rsrc(l0).max(0.0) } else if rev { rv - lb * sp } else { s0 + l0 * sp };
                let slen = if ramp { (rsrc(lb) - ss).max(0.04) } else { (lb - l0) * sp };
                let i = cx.input(vec!["-ss".into(), f(ss), "-t".into(), f(slen)], &m.path);
                let mut c = vec![];
                c.push("asetpts=PTS-STARTPTS".to_string());
                c.push("aformat=sample_rates=48000:channel_layouts=stereo".into());
                if rev { c.push("areverse".into()); c.push("asetpts=PTS-STARTPTS".into()); }
                if ramp {
                    // Pieces of about half a second, each at its own tempo, joined again.
                    let n = (((lb - l0) / 0.5).ceil() as usize).clamp(1, 64);
                    let at = |i: usize| l0 + (lb - l0) * i as f64 / n as f64;
                    let tag = cx.label("rp");
                    let mut g = format!("asplit={n}{}", (0..n).map(|i| format!("[{tag}p{i}]")).collect::<String>());
                    for i in 0..n {
                        let (sa, sb) = ((rsrc(at(i)) - ss).max(0.0), rsrc(at(i + 1)) - ss);
                        let len_i = at(i + 1) - at(i);
                        let rate = ((sb - sa) / len_i.max(1e-6)).clamp(0.1, 10.0);
                        g.push_str(&format!(";[{tag}p{i}]atrim=start={}:end={},asetpts=PTS-STARTPTS,{},apad,atrim=0:{}[{tag}q{i}]",
                            f(sa), f(sb.max(sa + 1e-3)), atempo_chain(rate).join(","), f(len_i)));
                    }
                    g.push_str(&format!(";{}concat=n={n}:v=0:a=1", (0..n).map(|i| format!("[{tag}q{i}]")).collect::<String>()));
                    c.push(g);
                } else if (sp - 1.0).abs() > 1e-9 { c.extend(atempo_chain(sp)); }
                c.push(format!("atrim=0:{}", f(lb - l0)));
                if clip.denoise { c.push("afftdn=nf=-25".into()); }
                if clip.normalize { c.push("dynaudnorm=f=250:g=15".into()); }
                c.extend(eq_filters(clip));
                if vol_keyed {
                    // t is ext-local time from l0; clip-local time = t + l0 - head.
                    c.push(format!("volume='{}':eval=frame", key_expr(clip, "t", l0 - head, |p| p.volume.max(0.0) as f64)));
                } else if volume != 1.0 { c.push(format!("volume={}", f(volume))); }
                for &(fs_, fd, fin) in &fades {
                    if fs_ + fd <= l0 { continue; }
                    let (st, dd) = if fs_ >= l0 { (fs_ - l0, fd) } else { (0.0, fs_ + fd - l0) };
                    c.push(format!("afade=t={}:st={}:d={}", if fin { "in" } else { "out" }, f(st), f(dd)));
                }
                let cut = o_ - l0;
                if cut > 0.0 { c.push(format!("atrim=start={},asetpts=PTS-STARTPTS", f(cut))); }
                let ms = ((ea + l0 - from).max(0.0) * 1000.0).round() as i64;
                if ms > 0 { c.push(format!("adelay={ms}:all=1")); }
                let l = cx.label("a");
                cx.filters.push(format!("[{i}:a]{}[{l}]", c.join(",")));
                audio.push(format!("[{l}]"));
            }
            let mine: Vec<String> = audio.drain(first_clip..).collect();
            if mine.is_empty() { continue; }
            let bus = cx.label("bus");
            let lvl = if (tvol - 1.0).abs() > 1e-6 { format!("volume={}", f(tvol)) } else { "anull".into() };
            if mine.len() == 1 {
                cx.filters.push(format!("{}{lvl}[{bus}]", mine[0]));
            } else {
                cx.filters.push(format!("{}amix=inputs={}:duration=longest:dropout_transition=0:normalize=0,{lvl}[{bus}]", mine.join(""), mine.len()));
            }
            buses.push((bus, track.duck));
        }
        let ducked: Vec<String> = buses.iter().filter(|b| b.1).map(|b| b.0.clone()).collect();
        let keys: Vec<String> = buses.iter().filter(|b| !b.1).map(|b| b.0.clone()).collect();
        if !ducked.is_empty() && !keys.is_empty() {
            // The other tracks drive a compressor on the ducked ones (sidechain).
            let mut key_in = String::new();
            for kb in &keys {
                let (m_, k_) = (format!("{kb}m"), format!("{kb}k"));
                cx.filters.push(format!("[{kb}]asplit[{m_}][{k_}]"));
                audio.push(format!("[{m_}]"));
                key_in.push_str(&format!("[{k_}]"));
            }
            let key = cx.label("key");
            let outs: String = (0..ducked.len()).map(|i| format!("[{key}{i}]")).collect();
            cx.filters.push(format!("{key_in}amix=inputs={}:duration=longest:dropout_transition=0:normalize=0,apad,asplit={}{outs}", keys.len(), ducked.len()));
            for (i, db) in ducked.iter().enumerate() {
                let dd = cx.label("duck");
                cx.filters.push(format!("[{db}][{key}{i}]sidechaincompress=threshold=0.015:ratio=8:attack=20:release=400:makeup=1[{dd}]"));
                audio.push(format!("[{dd}]"));
            }
        } else {
            for b in &buses { audio.push(format!("[{}]", b.0)); }
        }
        cx.filters.push(format!("{}amix=inputs={}:duration=first:dropout_transition=0:normalize=0,atrim=0:{}[aout]", audio.join(""), audio.len(), f(d)));
        aout = Some("[aout]".to_string());
    }
    Ok(Graph { args: cx.args, filters: cx.filters, vout, aout, duration: d })
}

/// Graphs longer than this are passed to ffmpeg in a file.
const LONG_GRAPH: usize = 24_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Quality { Rapide, #[default] Standard, Haute }
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Format { #[default] Mp4, Gif, Mp3 }
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ExportSettings {
    /// Output height in pixels; 0 = project size. Width follows the project aspect ratio.
    pub height: u32,
    pub quality: Quality,
    pub format: Format,
    /// Part of the montage to export (start, end in seconds); None = all of it.
    pub range: Option<(f64, f64)>,
    /// Brings the whole sound to the streaming level (EBU R128, `LOUDNESS_TARGET`): measured first,
    /// then one gain for the whole file. MP4 and MP3 only.
    pub loudness: bool,
    /// Encodes the MP4 picture on the graphics card when one can (falls back to the processor).
    pub gpu: bool,
}
impl Default for ExportSettings { fn default() -> Self { ExportSettings { height: 0, quality: Quality::Standard, format: Format::Mp4, range: None, loudness: false, gpu: true } } }

static GPU_FOUND: std::sync::OnceLock<Option<&'static str>> = std::sync::OnceLock::new();
/// The graphics card's encoder if the test already ran (never waits): None = not known yet.
pub fn gpu_encoder_known() -> Option<Option<&'static str>> { GPU_FOUND.get().copied() }
/// H.264 encoder of the graphics card that really works here (tested once, on a tiny clip), if any.
pub fn gpu_encoder() -> Option<&'static str> {
    *GPU_FOUND.get_or_init(|| {
        let list: &[&'static str] = if cfg!(target_os = "macos") { &["h264_videotoolbox"] } else { &["h264_nvenc", "h264_amf", "h264_qsv"] };
        list.iter().copied().find(|enc| {
            command("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-nostdin", "-f", "lavfi", "-i", "color=c=black:s=320x240:r=30:d=0.3", "-c:v", enc, "-pix_fmt", "yuv420p", "-f", "null", "-"])
                .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
        })
    })
}

/// Name shown for an encoder.
pub fn encoder_label(enc: &str) -> &'static str {
    match enc { "h264_nvenc" => "NVIDIA", "h264_amf" => "AMD", "h264_qsv" => "Intel", "h264_videotoolbox" => "Apple", _ => "processeur" }
}

/// Video encoder options for `enc` at `q`.
fn video_args(enc: &str, q: Quality) -> Vec<String> {
    let i = match q { Quality::Rapide => 0, Quality::Standard => 1, Quality::Haute => 2 };
    let v: Vec<&str> = match enc {
        "h264_nvenc" => vec!["-preset", ["p3", "p5", "p7"][i], "-rc", "vbr", "-cq", ["26", "21", "17"][i], "-b:v", "0"],
        "h264_amf" => vec!["-quality", ["speed", "balanced", "quality"][i], "-rc", "cqp", "-qp_i", ["26", "21", "17"][i], "-qp_p", ["28", "23", "19"][i]],
        "h264_qsv" => vec!["-preset", ["veryfast", "medium", "slow"][i], "-global_quality", ["26", "21", "17"][i]],
        "h264_videotoolbox" => vec!["-q:v", ["50", "65", "80"][i]],
        _ => vec!["-preset", ["veryfast", "medium", "slow"][i], "-crf", ["26", "21", "17"][i]],
    };
    let mut out = vec!["-c:v".to_string(), enc.to_string()];
    out.extend(v.into_iter().map(String::from));
    out
}

/// Integrated loudness of a normalised export (LUFS), its true peak ceiling (dBTP) and loudness range.
pub const LOUDNESS_TARGET: f64 = -14.0;
const LOUDNESS_PEAK: f64 = -1.5;
const LOUDNESS_RANGE: f64 = 11.0;

/// Measured values of the first loudnorm pass, None when the sound is silent (nothing to bring up).
fn loudnorm_measure(stderr: &[String]) -> Option<String> {
    let text = stderr.join("\n");
    let json = &text[text.rfind('{')?..=text.rfind('}')?];
    let v: HashMap<String, String> = serde_json::from_str(json).ok()?;
    let num = |k: &str| v.get(k).and_then(|s| s.trim().parse::<f64>().ok()).filter(|x| x.is_finite());
    let (i, tp, lra, th, off) = (num("input_i")?, num("input_tp")?, num("input_lra")?, num("input_thresh")?, num("target_offset")?);
    Some(format!("measured_I={}:measured_TP={}:measured_LRA={}:measured_thresh={}:offset={}:linear=true", f(i), f(tp), f(lra), f(th), f(off)))
}

/// Loudnorm settings shared by both passes.
fn loudnorm_target() -> String { format!("loudnorm=I={}:TP={}:LRA={}", f(LOUDNESS_TARGET), f(LOUDNESS_PEAK), f(LOUDNESS_RANGE)) }

/// Graph text as an ffmpeg option: on the command line, or in a file when long (Windows limits a command
/// line to 32 767 characters; `-/option file` reads the value from a file, ffmpeg 7 and later).
fn graph_option(graph: String, file: &Path) -> Result<(&'static str, String, bool), String> {
    if graph.len() > LONG_GRAPH {
        std::fs::write(file, &graph).map_err(|e| if crate::i18n::english() { format!("Cannot write the filter graph: {e}") } else { format!("Impossible d'écrire le graphe de filtres : {e}") })?;
        Ok(("-/filter_complex", file.to_string_lossy().into_owned(), true))
    } else {
        Ok(("-filter_complex", graph, false))
    }
}

/// Waits for the child in `g` to end without holding the lock (so cancel can kill it meanwhile).
fn wait_child(g: &ChildGuard) -> Option<std::process::ExitStatus> {
    loop {
        let r = match g.0.lock() {
            Ok(mut c) => match c.as_mut() { Some(c) => c.try_wait(), None => Ok(None) },
            Err(_) => Ok(None),
        };
        match r {
            Ok(Some(s)) => break Some(s),
            Ok(None) if g.0.lock().map(|c| c.is_some()).unwrap_or(false) => std::thread::sleep(std::time::Duration::from_millis(20)),
            _ => break None,
        }
    }
}

/// First pass of the loudness normalisation: measures the sound of [a, b) with the export's own audio
/// graph. Returns the loudnorm options of the second pass, None for a silent sound.
fn measure_loudness(project: &Project, a: f64, b: f64, o: &Opts, work: &Path, child: &ChildGuard, cancelled: &AtomicBool) -> Result<Option<String>, String> {
    let (mut g, _, alab, dur) = range_graph(project, &HashMap::new(), a, b, &Opts { video: false, audio: true, ..*o })?;
    g.filters.push(format!("{alab}{}:print_format=json[lnm]", loudnorm_target()));
    let (gopt, gval, _) = graph_option(g.filters.join(";"), &work.join("graph_volume.txt"))?;
    let mut cmd = command("ffmpeg");
    cmd.args(["-hide_banner", "-nostdin", "-nostats"]).args(&g.args).args([gopt, &gval, "-map", "[lnm]", "-t", &f(dur), "-f", "null", "-"])
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut stderr = {
        let mut slot = child.0.lock().map_err(|_| crate::i18n::t("Erreur interne.", "Internal error.").to_string())?;
        if cancelled.load(Ordering::SeqCst) { return Err(CANCELLED.into()); }
        let mut c = cmd.spawn().map_err(spawn_msg)?;
        let e = c.stderr.take().unwrap();
        *slot = Some(c);
        e
    };
    let mut raw = Vec::new();
    let _ = stderr.read_to_end(&mut raw);
    let code = wait_child(child);
    if cancelled.load(Ordering::SeqCst) { return Err(CANCELLED.into()); }
    let lines: Vec<String> = String::from_utf8_lossy(&raw).lines().map(str::to_owned).collect();
    if !code.is_some_and(|c| c.success()) {
        let tail: Vec<&String> = lines.iter().filter(|l| !l.trim().is_empty()).collect();
        return Err(if crate::i18n::english() { format!("Loudness analysis failed: {}", tail[tail.len().saturating_sub(3)..].iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" | ")) } else { format!("Échec de l'analyse du volume : {}", tail[tail.len().saturating_sub(3)..].iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" | ")) });
    }
    Ok(loudnorm_measure(&lines))
}

/// Where a render that must show time `a` starts: inside a transition window, at the window's start
/// (xfade needs the whole window), else at `a`.
fn render_from(p: &Project, a: f64) -> f64 {
    p.transitions().iter().filter(|s| s.contains(a)).map(|s| s.center - s.half).fold(a, f64::min)
}

/// Graph of the part [a, b) of the montage. It renders from [`render_from`] and drops what comes
/// before `a`. Returns the graph, its video and audio output labels, and the output duration.
fn range_graph(p: &Project, overlays: &HashMap<u64, PathBuf>, a: f64, b: f64, o: &Opts) -> Result<(Graph, String, String, f64), String> {
    let from = render_from(p, a);
    let skip = a - from;
    let mut g = build(p, overlays, from, &Opts { max_dur: Some(b - from), ..*o })?;
    let (mut v, mut au) = ("[vout]".to_string(), "[aout]".to_string());
    if skip > 1e-6 {
        if g.vout.is_some() { g.filters.push(format!("[vout]trim=start={},setpts=PTS-STARTPTS[vcut]", f(skip))); v = "[vcut]".into(); }
        if g.aout.is_some() { g.filters.push(format!("[aout]atrim=start={},asetpts=PTS-STARTPTS[acut]", f(skip))); au = "[acut]".into(); }
    }
    let d = g.duration - skip;
    if !(d > 1e-3) { return Err(crate::i18n::t("La plage à exporter est vide.", "The range to export is empty.").into()); }
    Ok((g, v, au, d))
}

/// Effect filters split into colour filters (no alpha) and geometric ones (also applied to alpha).
fn effect_parts(c: &Clip, px_scale: f64) -> (Vec<String>, Vec<String>) {
    let e = &c.effects;
    let (mut col, mut geo) = (vec![], vec![]);
    let fin = |v: f32, d: f32| if v.is_finite() { v } else { d };
    let (br, co, sa) = (fin(e.brightness, 0.0).clamp(-1.0, 1.0), fin(e.contrast, 1.0).clamp(0.0, 2.0), fin(e.saturation, 1.0).clamp(0.0, 3.0));
    let ga = fin(e.gamma, 1.0).clamp(0.2, 3.0);
    if br != 0.0 || co != 1.0 || sa != 1.0 {
        if ga != 1.0 {
            col.push(format!("eq=brightness={}:contrast={}:saturation={}:gamma={}", f(br as f64), f(co as f64), f(sa as f64), f(ga as f64)));
        } else {
            col.push(format!("eq=brightness={}:contrast={}:saturation={}", f(br as f64), f(co as f64), f(sa as f64)));
        }
    } else if ga != 1.0 {
        col.push(format!("eq=gamma={}", f(ga as f64)));
    }
    // White balance and tint: per-channel gains (no comma: alpha_safe splits the chain on commas).
    let (te, ti) = (fin(e.temperature, 0.0).clamp(-1.0, 1.0) as f64, fin(e.tint, 0.0).clamp(-1.0, 1.0) as f64);
    if te != 0.0 || ti != 0.0 {
        let (rr, gg, bb) = (1.0 + 0.18 * te + 0.06 * ti, 1.0 + 0.02 * te - 0.14 * ti, 1.0 - 0.18 * te + 0.06 * ti);
        col.push(format!("colorchannelmixer=rr={}:gg={}:bb={}", f(rr), f(gg), f(bb)));
    }
    if let Some(cv) = &c.curves { let s = cv.ffmpeg(); if !s.is_empty() { col.push(s); } }
    if let Some(l) = c.lut.as_ref().and_then(|p| lut_arg(p)) { col.push(l); }
    let hue = fin(e.hue, 0.0).clamp(-180.0, 180.0);
    if hue != 0.0 { col.push(format!("hue=h={}", f(hue as f64))); }
    if e.grayscale { col.push("hue=s=0".into()); }
    if e.sepia { col.push("colorchannelmixer=.393:.769:.189:0:.349:.686:.168:0:.272:.534:.131".into()); }
    let v = fin(e.vignette, 0.0).clamp(0.0, 1.0);
    if v > 0.0 { col.push(format!("vignette=a=PI/5*{}", f(v as f64))); }
    let ps = if px_scale.is_finite() { px_scale.max(0.0) } else { 1.0 };
    let sh = fin(e.sharpen, 0.0).clamp(0.0, 1.5) as f64;
    if sh >= 0.01 {
        // 5x5 kernel at export size, scaled with the picture (odd, 3..=23) so preview and export look alike.
        let n = (((5.0 * ps).round() as i64) | 1).clamp(3, 23);
        col.push(format!("unsharp={n}:{n}:{}", f(sh)));
    }
    let sigma = fin(e.blur, 0.0).clamp(0.0, 40.0) as f64 * ps;
    if sigma >= 0.05 { geo.push(format!("gblur=sigma={}", f(sigma))); }
    if e.flip_h { geo.push("hflip".into()); }
    if e.flip_v { geo.push("vflip".into()); }
    // Crop last (it applies to the picture as shown): transparent boxes over the borders, so the
    // frame keeps its size and position. ceil() keeps every box at least 1 px (0 would mean the whole frame).
    let [l, t, r, b] = e.crop.map(|v| fin(v, 0.0).clamp(0.0, 0.45) as f64);
    if l + t + r + b > 0.0 {
        geo.push("format=rgba".into());
        let bx = |x: &str, y: &str, w: &str, h: &str| format!("drawbox=x={x}:y={y}:w={w}:h={h}:color=black@0:t=fill:replace=1");
        if l > 0.0 { geo.push(bx("0", "0", &format!("ceil(iw*{})", f(l)), "ih")); }
        if r > 0.0 { geo.push(bx(&format!("iw-ceil(iw*{})", f(r)), "0", &format!("ceil(iw*{})", f(r)), "ih")); }
        if t > 0.0 { geo.push(bx("0", "0", "iw", &format!("ceil(ih*{})", f(t)))); }
        if b > 0.0 { geo.push(bx("0", &format!("ih-ceil(ih*{})", f(b)), "iw", &format!("ceil(ih*{})", f(b)))); }
    }
    (col, geo)
}

/// `lut3d` filter for a .cube file, path escaped for a filter graph; None when the file is missing or its
/// path cannot be written there (quotes, commas).
fn lut_arg(p: &Path) -> Option<String> {
    if !p.is_file() { return None; }
    let s = p.to_string_lossy().replace('\\', "/");
    if s.contains(['\'', ',', ';', '[', ']']) { return None; }
    Some(format!("lut3d=file='{}'", s.replace(':', "\\:")))
}

/// Chroma key of a clip: the key, then despill (green or blue screens only). Each part is free of
/// commas (alpha_safe splits chains on them); alpha_safe runs them before every other effect.
fn key_parts(c: &Clip) -> Vec<String> {
    let Some(k) = c.effects.key else { return vec![] };
    let fin = |v: f32, d: f32| if v.is_finite() { v } else { d };
    let sim = fin(k.similarity, 0.15).clamp(0.01, 0.6) as f64;
    let blend = fin(k.blend, 0.08).clamp(0.0, 0.5) as f64;
    let [r, g, b] = k.color;
    let mut out = vec![format!("chromakey=color=0x{r:02x}{g:02x}{b:02x}:similarity={}:blend={}", f(sim), f(blend))];
    if let (true, Some(blue)) = (k.despill, k.screen()) { out.push(format!("despill=type={}", if blue { "blue" } else { "green" })); }
    out
}

/// True for the chroma key part of a chain (see `key_parts`).
fn is_key(part: &str) -> bool { part.starts_with("chromakey=") }

/// True when a clip_filters chain must go through `alpha_safe` even for an opaque source (it keys).
pub(crate) fn needs_alpha(vf: &str) -> bool { split_chain(vf).iter().any(|s| is_key(s)) }

/// ffmpeg video filter chain for a clip's effects (eq, hue, gblur, colorchannelmixer for sepia, vignette, hflip, vflip, format=gray...).
/// `px_scale` = decoded clip width / clip width in project px at max(scale, end_scale) (so blur radius stays proportional);
/// export applies the effects at the clip's largest pose, at out_h / project_h. "" when neutral.
/// Used by BOTH export and preview decoding (media::frame_at / VideoStream `vf`, applied after the fit scale), so they match.
/// A chain that keys (`needs_alpha`) or that runs on a picture with alpha is used through `alpha_safe`.
pub fn clip_filters(clip: &Clip, px_scale: f64) -> String {
    let (c, g) = effect_parts(clip, px_scale);
    let mut all = key_parts(clip);
    all.extend(c);
    all.extend(g);
    all.join(",")
}

/// Filters of a chain, split on the commas outside quotes.
pub(crate) fn split_chain(vf: &str) -> Vec<&str> {
    let mut out = vec![];
    let (mut q, mut start) = (false, 0);
    for (i, ch) in vf.char_indices() {
        if ch == '\'' { q = !q; }
        if ch == ',' && !q { out.push(vf[start..i].trim()); start = i + 1; }
    }
    out.push(vf[start..].trim());
    out.retain(|s| !s.is_empty());
    out
}

/// Wraps a clip_filters chain so the picture keeps its alpha (colour filters such as eq drop it).
/// The key runs first, on the picture as decoded; the colour filters run on the colour only; blur, flips
/// and the crop run on colour and alpha. `src_alpha`: the source may have transparent parts (images).
/// chromakey replaces the alpha, so there the key mask is multiplied with the picture's own alpha.
pub(crate) fn alpha_safe(vf: &str, tag: &str, src_alpha: bool) -> String {
    let geo_name = |s: &str| s.starts_with("gblur") || s == "hflip" || s == "vflip" || s.starts_with("drawbox");
    let parts: Vec<&str> = split_chain(vf);
    let key: Vec<&str> = parts.iter().copied().filter(|s| is_key(s)).collect();
    let col: Vec<&str> = parts.iter().copied().filter(|s| !geo_name(s) && !is_key(s)).collect();
    let geo: Vec<&str> = parts.iter().copied().filter(|s| geo_name(s)).collect();
    let mut out = String::new();
    if !key.is_empty() {
        let k = key.join(",");
        out = if src_alpha {
            format!("format=rgba,split=3[{tag}k0][{tag}k1][{tag}k2];[{tag}k1]alphaextract[{tag}ko];[{tag}k2]format=yuva444p,{k},alphaextract[{tag}kk];\
                [{tag}ko][{tag}kk]blend=all_mode=multiply[{tag}km];[{tag}k0][{tag}km]alphamerge,")
        } else {
            format!("format=yuva444p,{k},")
        };
    }
    if col.is_empty() { out.push_str("format=rgba"); } else {
        out.push_str(&format!("format=rgba,split[{tag}c][{tag}a];[{tag}a]alphaextract[{tag}m];[{tag}c]{}[{tag}d];[{tag}d][{tag}m]alphamerge", col.join(",")));
    }
    for g in geo { out.push(','); out.push_str(g); }
    out
}

const CANCELLED: &str = "Export annulé.";

/// Overlay map keys with this bit hold the mask pictures of the clip (the other bits).
pub(crate) const MASK_BIT: u64 = 1 << 62;

/// Size (even) at which the export draws the picture of media clip `c` in a `wf` x `hf` frame.
fn fit_size(c: &Clip, sw: f64, sh: f64, wf: f64, hf: f64) -> (u32, u32) {
    let s0 = (cval(c, |p| p.scale) as f64).max(0.01);
    let s1 = if c.keys.is_empty() { c.motion.map(|m| (m.end_scale as f64).max(0.01)).unwrap_or(s0) } else { s0 };
    let smax = s0.max(s1).max(c.pose_max(|p| p.scale) as f64);
    let fit = (wf / sw).min(hf / sh) * smax;
    (even(sw * fit), even(sh * fit))
}

/// Writes `f` as a PNG with fast compression (overlays are large and mostly transparent).
fn save_png(f: &crate::media::Frame, path: &Path) -> Result<(), String> {
    use image::ImageEncoder;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let err = |e: &dyn std::fmt::Display| format!("Impossible d'écrire le titre : {e}");
    let file = std::fs::File::create(path).map_err(|e| err(&e))?;
    PngEncoder::new_with_quality(std::io::BufWriter::new(file), CompressionType::Fast, FilterType::Adaptive)
        .write_image(&f.rgba, f.width, f.height, image::ExtendedColorType::Rgba8)
        .map_err(|e| err(&e))
}

/// Title and shape pictures at w x h (overlays of clips without media), rendered on every core.
/// `progress(done, total)` follows each picture; `cancel` stops the work.
fn render_overlays(p: &Project, w: u32, h: u32, dir: &Path, only: Option<(f64, f64)>, cancel: &AtomicBool, progress: &(dyn Fn(usize, usize) + Sync)) -> Result<HashMap<u64, PathBuf>, String> {
    use std::sync::atomic::AtomicUsize;
    let clips: Vec<&Clip> = p.tracks.iter().filter(|t| t.kind == TrackKind::Video && !t.hidden).flat_map(|t| &t.clips)
        .filter(|c| c.media_id.is_none() && (c.title.is_some() || c.shape.is_some()))
        .filter(|c| only.is_none_or(|(a, b)| c.end() >= a && c.start <= b))
        .collect();
    // Masks of media clips: one coverage picture, or one per frame when the mask follows an object.
    let masked: Vec<&Clip> = p.tracks.iter().filter(|t| t.kind == TrackKind::Video && !t.hidden).flat_map(|t| &t.clips)
        .filter(|c| c.mask.is_some() && c.media_id.and_then(|m| p.media(m)).is_some_and(|m| m.kind != MediaType::Audio))
        .filter(|c| only.is_none_or(|(a, b)| c.end() >= a && c.start <= b))
        .collect();
    let out = Mutex::new(HashMap::new());
    for c in &masked {
        let (Some(m), Some(md)) = (&c.mask, c.media_id.and_then(|id| p.media(id))) else { continue };
        let (fw, fh) = fit_size(c, md.width.max(1) as f64, md.height.max(1) as f64, w as f64, h as f64);
        let fps = p.fps.max(1) as f64;
        let write = |tau: f64, path: &Path| -> Result<(), String> {
            let g = crate::mask::coverage(m, fw as usize, fh as usize, tau);
            image::GrayImage::from_raw(fw, fh, g).ok_or("Masque invalide.")?.save(path).map_err(|e| format!("Impossible d'écrire le masque : {e}"))
        };
        if m.track.is_empty() {
            let path = dir.join(format!("mask_{}.png", c.id));
            write(0.0, &path)?;
            if let Ok(mut o) = out.lock() { o.insert(c.id | MASK_BIT, path); }
        } else {
            let seq = dir.join(format!("mask_{}", c.id));
            std::fs::create_dir_all(&seq).map_err(|e| e.to_string())?;
            let n = (dur_of(c) * fps).ceil() as usize + 1;
            let r: Result<(), String> = {
                use rayon::prelude::*;
                (0..n).into_par_iter().try_for_each(|i| {
                    if cancel.load(Ordering::Relaxed) { return Err(CANCELLED.to_string()); }
                    write(i as f64 / fps, &seq.join(format!("{i:05}.png")))
                })
            };
            r?;
            if let Ok(mut o) = out.lock() { o.insert(c.id | MASK_BIT, seq); }
        }
    }
    let total = clips.len();
    let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let err: Mutex<Option<String>> = Mutex::new(None);
    let ph = p.height.max(1);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8).min(total.max(1));
    std::thread::scope(|s| for _ in 0..threads {
        s.spawn(|| loop {
            let Some(c) = clips.get(next.fetch_add(1, Ordering::Relaxed)) else { break };
            if cancel.load(Ordering::Relaxed) || err.lock().map_or(true, |e| e.is_some()) { break; }
            if let Some(t) = c.title.as_ref().filter(|t| t.animated()) {
                // Animated text: one picture per frame of the clip, read back as an image sequence.
                let seq = dir.join(format!("overlay_{}", c.id));
                let fps = p.fps.max(1) as f64;
                let n = (dur_of(c) * fps).ceil() as usize + 1;
                let r = std::fs::create_dir_all(&seq).map_err(|e| e.to_string()).and_then(|_| (0..n).try_for_each(|i| {
                    if cancel.load(Ordering::Relaxed) { return Err(CANCELLED.to_string()); }
                    let f = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::title::render(&t.at(i as f64 / fps, fps), w, h, ph)))
                        .map_err(|_| "Impossible de dessiner un titre.".to_string())?;
                    save_png(&f, &seq.join(format!("{i:05}.png")))
                }));
                match r {
                    Ok(()) => { if let Ok(mut m) = out.lock() { m.insert(c.id, seq); } }
                    Err(e) => { if let Ok(mut g) = err.lock() { *g = Some(e); } break; }
                }
                progress(done.fetch_add(1, Ordering::Relaxed) + 1, total);
                continue;
            }
            let fr = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match (&c.title, &c.shape) {
                (Some(t), _) => crate::title::render(t, w, h, ph),
                (None, Some(s)) => crate::title::render_shape(s, w, h, ph),
                (None, None) => crate::media::Frame { width: 2, height: 2, rgba: vec![0; 16] },
            }));
            let path = dir.join(format!("overlay_{}.png", c.id));
            match fr.map_err(|_| "Impossible de dessiner un titre.".to_string()).and_then(|f| save_png(&f, &path)) {
                Ok(()) => { if let Ok(mut m) = out.lock() { m.insert(c.id, path); } }
                Err(e) => { if let Ok(mut g) = err.lock() { *g = Some(e); } break; }
            }
            progress(done.fetch_add(1, Ordering::Relaxed) + 1, total);
        });
    });
    if let Some(e) = err.into_inner().ok().flatten() { return Err(e); }
    if cancel.load(Ordering::Relaxed) { return Err(CANCELLED.into()); }
    Ok(out.into_inner().unwrap_or_default())
}

fn work_dir(kind: &str) -> Result<PathBuf, String> {
    let work = app_dir(kind).join(format!("job_{}_{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)));
    std::fs::create_dir_all(&work).map_err(|e| format!("Impossible de créer le dossier temporaire : {e}"))?;
    Ok(work)
}

fn spawn_msg(e: std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::NotFound { "ffmpeg est introuvable. Installez ffmpeg et ajoutez-le au PATH.".into() } else { format!("Impossible de lancer ffmpeg : {e}") }
}

/// Renders the composition at timeline time `t` to a PNG at project size (frame capture).
pub fn render_still(project: &Project, t: f64, out: &Path) -> Result<(), String> {
    let total = timeline_end(project);
    if !(total > 0.0) { return Err("La timeline est vide.".into()); }
    let fps = project.fps.clamp(1, 120) as f64;
    let t = t.clamp(0.0, (total - 1.0 / fps).max(0.0));
    let from = render_from(project, t);
    let (w, h) = (even(project.width as f64), even(project.height as f64));
    let work = work_dir("still")?;
    let res = (|| {
        let overlays = render_overlays(project, w, h, &work, Some((from - 1.0, total + 1.0)), &AtomicBool::new(false), &|_, _| {})?;
        let o = Opts { w, h, fps, video: true, audio: false, max_dur: Some(t - from + 2.0 / fps) };
        let g = build(project, &overlays, from, &o)?;
        if let Some(dir) = out.parent() { if !dir.as_os_str().is_empty() { let _ = std::fs::create_dir_all(dir); } }
        let r = command("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-y", "-nostdin"]).args(&g.args)
            .args(["-filter_complex", &g.filters.join(";"), "-map", g.vout.as_deref().unwrap_or("[vout]"), "-ss", &f(t - from), "-frames:v", "1", "-update", "1"])
            .arg(out).stdin(Stdio::null()).output().map_err(spawn_msg)?;
        if !r.status.success() || !out.is_file() {
            let s = String::from_utf8_lossy(&r.stderr);
            let l: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).collect();
            return Err(format!("Échec de la capture : {}", l[l.len().saturating_sub(3)..].join(" | ")));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&work);
    res
}

pub struct ExportJob { state: Arc<Mutex<ExportState>>, child: Arc<ChildGuard>, cancelled: Arc<AtomicBool>, stage: Arc<Mutex<String>> }
impl ExportJob {
    /// Starts the export on a worker thread: title pictures (on every core), then ffmpeg, so the window
    /// stays responsive. Only an empty timeline fails here; other errors end in `ExportState::Failed`.
    pub fn start(project: &Project, out: &Path, settings: &ExportSettings) -> Result<Self, String> {
        if !(timeline_end(project) > 0.0) { return Err("La timeline est vide.".into()); }
        let job = Self {
            state: Arc::new(Mutex::new(ExportState::Running(0.0))),
            child: Arc::new(ChildGuard::empty()),
            cancelled: Arc::new(AtomicBool::new(false)),
            stage: Arc::new(Mutex::new("Préparation…".into())),
        };
        let (p, o, s) = (project.clone(), out.to_path_buf(), *settings);
        let (st, gd, cn, sg) = (job.state.clone(), job.child.clone(), job.cancelled.clone(), job.stage.clone());
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| export_worker(&p, &o, &s, &st, &gd, &cn, &sg)));
            let end = match r {
                Ok(Ok(())) => ExportState::Done,
                _ if cn.load(Ordering::SeqCst) => ExportState::Failed(CANCELLED.into()),
                Ok(Err(e)) => ExportState::Failed(e),
                Err(_) => ExportState::Failed("Erreur interne pendant l’export.".into()),
            };
            if let Ok(mut g) = sg.lock() { g.clear(); }
            if let Ok(mut s) = st.lock() { *s = end; }
        });
        Ok(job)
    }
    pub fn state(&self) -> ExportState { self.state.lock().map(|s| s.clone()).unwrap_or(ExportState::Failed("Erreur interne.".into())) }
    /// What the export prepares before ffmpeg encodes (empty while it encodes).
    pub fn stage(&self) -> String { self.stage.lock().map(|s| s.clone()).unwrap_or_default() }
    pub fn cancel(&mut self) {
        if matches!(self.state(), ExportState::Running(_)) {
            self.cancelled.store(true, Ordering::SeqCst);
            // The worker holds the lock while waiting; kill through the OS handle instead.
            kill_child(&self.child);
        }
    }
}

impl Drop for ExportJob {
    fn drop(&mut self) { self.cancel(); }
}

/// The export itself (worker thread). The output file is only touched once ffmpeg runs.
fn export_worker(project: &Project, out: &Path, settings: &ExportSettings, state: &Mutex<ExportState>, child: &ChildGuard, cancelled: &AtomicBool, stage: &Mutex<String>) -> Result<(), String> {
    let set_stage = |s: String| { if let Ok(mut g) = stage.lock() { *g = s; } };
    let (pw, ph) = (project.width.max(2) as f64, project.height.max(2) as f64);
    let mut oh = if settings.height == 0 { ph } else { settings.height.max(2) as f64 };
    let mut ow = oh * pw / ph;
    let gif = settings.format == Format::Gif;
    if gif && ow > 960.0 { ow = 960.0; oh = ow * ph / pw; }
    let (w, h) = (even(ow), even(oh));
    let fps = if gif { 15.0 } else { project.fps.clamp(1, 120) as f64 };
    // Exported part [a, b): the whole montage, or the range between the in and out points.
    let total = timeline_end(project);
    let (a, b) = settings.range.map_or((0.0, total), |(a, b)| (a.clamp(0.0, total), b.clamp(0.0, total)));
    if !(b - a > 1e-3) { return Err("La plage à exporter est vide.".into()); }
    let work = work_dir("export")?;
    let res = (|| {
        let audio_only = settings.format == Format::Mp3;
        // A range only needs the titles around it (a transition reaches at most its half beyond it).
        let reach = project.transitions().iter().map(|s| s.half).fold(0.0, f64::max) + 1.0;
        let only = settings.range.map(|_| (render_from(project, a) - 1.0, b + reach));
        let overlays = if audio_only { HashMap::new() } else {
            render_overlays(project, w, h, &work, only, cancelled, &|d, n| set_stage(format!("Préparation des titres : {d} sur {n}")))?
        };
        set_stage("Préparation du montage…".into());
        let o = Opts { w, h, fps, video: !audio_only, audio: !gif, max_dur: None };
        let (mut g, vlab, mut alab, dur) = range_graph(project, &overlays, a, b, &o)?;
        if settings.loudness && settings.format != Format::Gif {
            // Two passes: measure the whole sound, then apply one gain (linear), so the level holds from
            // the first second and the dynamics stay as mixed.
            set_stage("Analyse du volume…".into());
            if let Some(m) = measure_loudness(project, a, b, &o, &work, child, cancelled)? {
                g.filters.push(format!("{alab}{}:{m},aresample=48000[anorm]", loudnorm_target()));
                alab = "[anorm]".into();
            }
            set_stage("Préparation du montage…".into());
        }
        if let Some(dir) = out.parent() { if !dir.as_os_str().is_empty() { let _ = std::fs::create_dir_all(dir); } }
        if settings.format == Format::Gif {
            g.filters.push(format!("{vlab}split[gp0][gp1];[gp0]palettegen=stats_mode=diff[gpal];[gp1][gpal]paletteuse=dither=bayer:bayer_scale=4[gif]"));
        }
        let gpu_try = settings.format == Format::Mp4 && settings.gpu && gpu_encoder().is_some();
        let mut last = Err(String::new());
        for cpu_only in if gpu_try { vec![false, true] } else { vec![true] } {
        if cpu_only && gpu_try { set_stage("La carte graphique n’a pas pu encoder : reprise sur le processeur…".into()); }
        let mut cmd = command("ffmpeg");
        cmd.args(["-hide_banner", "-y", "-nostdin", "-nostats", "-progress", "pipe:1"]).args(&g.args);
        let (gopt, gval, graph_file) = graph_option(g.filters.join(";"), &work.join("graph.txt"))?;
        let argv: usize = g.args.iter().map(|a| a.len() + 3).sum::<usize>() + gval.len() + out.as_os_str().len() + 400;
        if argv > 32_000 {
            return Err(format!("Montage trop complexe pour une seule commande ffmpeg ({} médias et titres séparés). Regroupez ou supprimez des clips.", g.args.iter().filter(|a| *a == "-i").count()));
        }
        match settings.format {
            Format::Mp4 => {
                let enc = if settings.gpu && !cpu_only { gpu_encoder().unwrap_or("libx264") } else { "libx264" };
                cmd.args([gopt, &gval, "-map", &vlab, "-map", &alab]);
                cmd.args(video_args(enc, settings.quality));
                cmd.args(["-pix_fmt", "yuv420p", "-r", &f(fps), "-c:a", "aac", "-b:a", "192k", "-ar", "48000", "-ac", "2", "-movflags", "+faststart"]);
            }
            Format::Gif => {
                cmd.args([gopt, &gval, "-map", "[gif]", "-loop", "0", "-r", &f(fps), "-f", "gif"]);
            }
            Format::Mp3 => {
                cmd.args([gopt, &gval, "-map", &alab, "-c:a", "libmp3lame", "-b:a", "192k", "-ar", "48000", "-ac", "2", "-f", "mp3"]);
            }
        }
        cmd.args(["-t", &f(dur)]).arg(out).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        // Spawned under the guard's lock: a cancel either finds the child or stops the export before it starts.
        let (stdout, mut stderr) = {
            let mut slot = child.0.lock().map_err(|_| "Erreur interne.".to_string())?;
            if cancelled.load(Ordering::SeqCst) { return Err(CANCELLED.into()); }
            let mut c = cmd.spawn().map_err(spawn_msg)?;
            let io = (c.stdout.take().unwrap(), c.stderr.take().unwrap());
            *slot = Some(c);
            io
        };
        set_stage(String::new());
        let err_tail = std::thread::spawn(move || {
            let mut s = Vec::new();
            let _ = stderr.read_to_end(&mut s);
            String::from_utf8_lossy(&s).lines().filter(|l| !l.trim().is_empty()).map(str::to_owned).collect::<Vec<_>>()
        });
        let total = dur;
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if let Some(v) = line.strip_prefix("out_time_us=").or_else(|| line.strip_prefix("out_time_ms=")) {
                if let Ok(us) = v.trim().parse::<f64>() {
                    let p = (us / 1e6 / total).clamp(0.0, 0.99) as f32;
                    if let Ok(mut s) = state.lock() { if matches!(*s, ExportState::Running(_)) { *s = ExportState::Running(p); } }
                }
            }
        }
        let code = wait_child(child);
        let lines = err_tail.join().unwrap_or_default();
        let hint = if graph_file { " (ce montage demande ffmpeg 7 ou plus récent)" } else { "" };
        let r = if cancelled.load(Ordering::SeqCst) {
            Err(CANCELLED.to_string())
        } else if code.is_some_and(|c| c.success()) {
            Ok(())
        } else {
            Err(format!("Échec de ffmpeg{hint} : {}", lines[lines.len().saturating_sub(3)..].join(" | ")))
        };
        if r.is_err() { let _ = std::fs::remove_file(out); }
        let stop = r.is_ok() || cancelled.load(Ordering::SeqCst);
        last = r;
        if stop { break; }
        }
        last
    })();
    let _ = std::fs::remove_dir_all(&work);
    res
}

fn kill_child(g: &ChildGuard) {
    if let Ok(mut c) = g.0.lock() {
        if let Some(c) = c.as_mut() { let _ = c.kill(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;

    fn clip(id: u64, media: Option<u64>, start: f64, input: f64, out: f64) -> Clip {
        Clip { id, media_id: media, start, input, out, ..Default::default() }
    }

    fn ffprobe_streams(p: &Path) -> Vec<(String, f64)> {
        let out = command("ffprobe").args(["-v", "error", "-show_entries", "stream=codec_type,duration", "-of", "csv=p=0"]).arg(p).output().unwrap();
        String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| { let mut it = l.split(','); Some((it.next()?.to_string(), it.next()?.parse().ok()?)) }).collect()
    }

    #[test]
    fn full_export() {
        let (va, v, png, mp3) = crate::media::tests::fixtures();
        let mut p = Project::default();
        p.width = 640; p.height = 360; p.fps = 25;
        for (i, f) in [&va, &v, &png, &mp3].iter().enumerate() { p.media.push(crate::media::probe(f, 10 + i as u64).unwrap()); }
        // V1: video+sound 0..2, gap 2..3, split clip parts at speed 2 and 0.25.
        let mut a = clip(1, Some(10), 0.0, 0.0, 2.0); a.fade_in = 0.5;
        let mut b = clip(2, Some(10), 3.0, 2.0, 6.0); b.speed = 2.0; // 3..5
        let mut c = clip(3, Some(11), 5.0, 0.0, 1.0); c.speed = 0.25; c.fade_out = 1.0; // 5..9
        p.tracks[1].clips = vec![a, b, c];
        p.split(2, 4.0).unwrap();
        // V2: semi-transparent scaled PNG and a title.
        let mut ov = clip(4, Some(12), 0.5, 0.0, 1.5); ov.scale = 0.4; ov.x = 150.0; ov.y = -80.0; ov.opacity = 0.5;
        let mut t = clip(5, None, 5.5, 0.0, 2.0);
        t.title = Some(Title { outline: 4.0, outline_color: [200, 0, 0, 255], shadow: true, content: "Bonjour é\nMontage".into(), size: 96.0, color: [255, 255, 255, 255], background: [0, 0, 0, 160], font: "Arial".into(), ..Title::new("") });
        p.tracks[0].clips = vec![ov, t];
        // A1: mp3 with fades, ending at 10 s.
        let mut m = clip(6, Some(13), 6.5, 0.0, 3.5); m.fade_in = 1.0; m.fade_out = 1.0; m.volume = 0.8;
        p.tracks[2].clips = vec![m];
        let end = timeline_end(&p);
        assert!((end - 10.0).abs() < 1e-9);

        let dir = app_dir("tests").join("sortie é");
        let out = dir.join("export test.mp4");
        let job = ExportJob::start(&p, &out, &Default::default()).unwrap();
        let t0 = std::time::Instant::now();
        let st = loop {
            let s = job.state();
            if !matches!(s, ExportState::Running(_)) { break s; }
            assert!(t0.elapsed().as_secs() < 120);
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        assert_eq!(st, ExportState::Done);
        let streams = ffprobe_streams(&out);
        assert_eq!(streams.len(), 2, "{streams:?}");
        for (k, d) in &streams { assert!((d - end).abs() < 0.1, "{k} {d}"); }
        for (i, ts) in [0.1, 1.0, 2.5, 3.5, 4.5, 6.0, 7.0, 8.9, 9.5].iter().enumerate() {
            let _ = command("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-y", "-ss", &f(*ts), "-i"]).arg(&out)
                .args(["-frames:v", "1"]).arg(dir.join(format!("frame_{i}_{ts}.png"))).status();
        }
        // Gap 2..3 must be black.
        let fr = crate::media::frame_at(&crate::media::probe(&out, 1).unwrap(), 2.5, 64, 36, "").unwrap();
        assert!(fr.rgba.chunks(4).all(|p| p[0] < 30 && p[1] < 30 && p[2] < 30));

        // Cancel.
        let out2 = dir.join("annulé.mp4");
        let mut job = ExportJob::start(&p, &out2, &Default::default()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        job.cancel();
        let t0 = std::time::Instant::now();
        while matches!(job.state(), ExportState::Running(_)) { assert!(t0.elapsed().as_secs() < 10); std::thread::sleep(std::time::Duration::from_millis(20)); }
        assert_eq!(job.state(), ExportState::Failed("Export annulé.".into()));
        assert!(!out2.exists());
        assert!(ExportJob::start(&Project::default(), &out2, &Default::default()).is_err());
    }

    // ---------- new features ----------

    fn media4(p: &mut Project) {
        let (va, v, png, mp3) = crate::media::tests::fixtures();
        for (i, f) in [&va, &v, &png, &mp3].iter().enumerate() { p.media.push(crate::media::probe(f, 10 + i as u64).unwrap()); }
    }
    fn small() -> Project { let mut p = Project::default(); p.width = 320; p.height = 180; p.fps = 25; media4(&mut p); p }

    fn run(p: &Project, out: &Path, st: &ExportSettings) {
        let job = ExportJob::start(p, out, st).unwrap();
        let t0 = std::time::Instant::now();
        let r = loop {
            let s = job.state();
            if !matches!(s, ExportState::Running(_)) { break s; }
            assert!(t0.elapsed().as_secs() < 300);
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        assert_eq!(r, ExportState::Done, "{}", out.display());
    }
    fn fmt_duration(p: &Path) -> f64 {
        let o = command("ffprobe").args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"]).arg(p).output().unwrap();
        String::from_utf8_lossy(&o.stdout).trim().parse().unwrap()
    }

    /// Integrated loudness (LUFS) of a file, read from the summary of ffmpeg's EBU R128 scanner.
    fn lufs(p: &Path) -> f64 {
        let o = command("ffmpeg").args(["-hide_banner", "-nostats", "-i"]).arg(p).args(["-af", "ebur128=framelog=quiet", "-f", "null", "-"]).output().unwrap();
        let s = String::from_utf8_lossy(&o.stderr);
        let i = s.rfind("I:").unwrap_or_else(|| panic!("pas de mesure : {s}"));
        s[i + 2..].split_whitespace().next().unwrap().parse().unwrap()
    }

    /// The normalised export reaches the streaming level whatever the mix level (here about -38 LUFS);
    /// without the option the level stays as mixed. A silent montage still exports.
    #[test]
    fn loudness_export() {
        let (va, muet, _, snd) = crate::media::tests::fixtures();
        let mut p = Project::default();
        p.media.push(crate::media::probe(&snd, 7).unwrap());
        p.tracks[2].clips.push(Clip { id: 1, media_id: Some(7), out: 4.0, volume: 0.1, ..Default::default() });
        let d = app_dir("tests").join("volume");
        std::fs::create_dir_all(&d).unwrap();
        let (raw, norm) = (d.join("brut.mp3"), d.join("normalise.mp3"));
        run(&p, &raw, &ExportSettings { format: Format::Mp3, gpu: false, ..Default::default() });
        run(&p, &norm, &ExportSettings { format: Format::Mp3, loudness: true, gpu: false, ..Default::default() });
        let (l_raw, l_norm) = (lufs(&raw), lufs(&norm));
        assert!(l_raw < -25.0, "niveau du mixage : {l_raw}");
        assert!((l_norm - LOUDNESS_TARGET).abs() < 1.0, "niveau normalisé : {l_norm}");
        // A range: measured and normalised on its own part (2 s of the 4).
        let part = d.join("partie.mp3");
        run(&p, &part, &ExportSettings { format: Format::Mp3, loudness: true, range: Some((1.0, 3.0)), gpu: false, ..Default::default() });
        assert!((fmt_duration(&part) - 2.0).abs() < 0.15 && (lufs(&part) - LOUDNESS_TARGET).abs() < 1.0, "partie : {}", lufs(&part));
        // Silent montage (video without sound): the analysis finds nothing to bring up, the export goes on.
        let mut q = small();
        q.media.push(crate::media::probe(&muet, 8).unwrap());
        q.tracks[1].clips.push(Clip { id: 2, media_id: Some(8), out: 1.0, ..Default::default() });
        let silent = d.join("muet.mp4");
        run(&q, &silent, &ExportSettings { loudness: true, gpu: false, ..Default::default() });
        assert!(ffprobe_streams(&silent).iter().any(|(k, _)| k == "audio"));
        let _ = va;
    }
    fn grab(video: &Path, t: f64, png: &Path) -> image::RgbaImage {
        let st = command("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-y", "-ss", &f(t), "-i"]).arg(video)
            .args(["-frames:v", "1", "-update", "1"]).arg(png).status().unwrap();
        assert!(st.success());
        image::open(png).unwrap().to_rgba8()
    }
    fn mad(a: &image::RgbaImage, b: &image::RgbaImage) -> f64 {
        a.as_raw().chunks(4).zip(b.as_raw().chunks(4)).map(|(x, y)| (0..3).map(|i| (x[i] as f64 - y[i] as f64).abs()).sum::<f64>() / 3.0).sum::<f64>() / (a.width() * a.height()) as f64
    }
    fn still(p: &Project, t: f64, name: &str) -> image::RgbaImage {
        let out = app_dir("tests").join("stills").join(name);
        render_still(p, t, &out).unwrap();
        image::open(&out).unwrap().to_rgba8()
    }
    /// Bounding box (x0, x1, y0, y1) and count of "red" pixels.
    fn red_box(im: &image::RgbaImage) -> (u32, u32, u32, u32, u32) {
        let (mut x0, mut x1, mut y0, mut y1, mut n) = (u32::MAX, 0, u32::MAX, 0, 0);
        for (x, y, px) in im.enumerate_pixels() {
            if px[0] > 150 && px[1] < 90 && px[2] < 90 { x0 = x0.min(x); x1 = x1.max(x); y0 = y0.min(y); y1 = y1.max(y); n += 1; }
        }
        (x0, x1, y0, y1, n)
    }
    /* ---------- preview / export parity of every transition ---------- */

    /// Three smooth 320x180 pictures (gradients: a pixel of placement difference costs nothing),
    /// as media 1 (A, blue), 2 (B, orange) and 3 (background, green).
    fn gradients() -> [Media; 3] {
        let d = app_dir("tests").join("parite");
        std::fs::create_dir_all(&d).unwrap();
        let mk = |name: &str, id: u64, f: &dyn Fn(u32, u32) -> [u8; 3]| {
            let path = d.join(name);
            if !path.is_file() {
                image::RgbaImage::from_fn(320, 180, |x, y| { let c = f(x, y); image::Rgba([c[0], c[1], c[2], 255]) }).save(&path).unwrap();
            }
            crate::media::probe(&path, id).unwrap()
        };
        [
            mk("a.png", 1, &|x, y| [(40 + x * 180 / 320) as u8, (60 + y * 120 / 180) as u8, 205]),
            mk("b.png", 2, &|x, y| [232, (225 - y * 160 / 180) as u8, (30 + x * 100 / 320) as u8]),
            mk("c.png", 3, &|x, y| [(20 + (x + y) * 60 / 500) as u8, 150, (120 - y * 60 / 180) as u8]),
        ]
    }
    /// Source pixel of gradient `i` (0 = A, 2 = background) at picture coordinates.
    fn gradient_px(i: usize, x: u32, y: u32) -> [f64; 3] {
        let c = match i { 0 => [40 + x * 180 / 320, 60 + y * 120 / 180, 205], 1 => [232, 225 - y * 160 / 180, 30 + x * 100 / 320], _ => [20 + (x + y) * 60 / 500, 150, 120 - y * 60 / 180] };
        c.map(|v| v as f64)
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Layout {
        /// A and B fill the frame on V1.
        Plein,
        /// A and B at 60 %, centred, on V2 over a background on V1.
        Incrust,
        /// A (50 %, left) and B (50 %, right, opacity 0.7) partly overlapping, on V2 over the background.
        Decale,
        /// A and B fill the frame on V2 over the background, A cropped on the left, B on the top and right:
        /// the background shows through the cropped borders during the transition.
        Rogne,
    }

    /// A (0..2 s) then B (2..4 s) with `kind` (1 s window from 1.5 s), 20 fps so the window is on the frame grid.
    fn parity_project(kind: TransitionKind, layout: Layout, media: &[Media; 3]) -> Project {
        let mut p = Project::default();
        p.width = 320; p.height = 180; p.fps = 20;
        p.media = media.to_vec();
        let mut a = clip(10, Some(1), 0.0, 0.0, 2.0);
        a.transition = Some(Transition { kind, duration: 1.0 });
        let mut b = clip(11, Some(2), 2.0, 0.0, 2.0);
        match layout {
            Layout::Plein => {}
            Layout::Incrust => { a.scale = 0.6; b.scale = 0.6; }
            Layout::Decale => { a.scale = 0.5; a.x = -60.0; a.y = -15.0; b.scale = 0.5; b.x = 60.0; b.y = 15.0; b.opacity = 0.7; }
            Layout::Rogne => { a.effects.crop = [0.2, 0.0, 0.0, 0.0]; b.effects.crop = [0.0, 0.15, 0.25, 0.0]; }
        }
        let tr = if layout == Layout::Plein { 1 } else { 0 };
        p.tracks[tr].clips = vec![a, b];
        if tr == 0 { p.tracks[1].clips = vec![clip(12, Some(3), 0.0, 0.0, 4.0)]; }
        p
    }

    /// An export of the in/out range that starts inside a transition window shows, from the in point on,
    /// what the preview shows: the window is rendered whole, then the frames before the in point dropped.
    #[test]
    fn range_export_inside_transition() {
        let media = gradients();
        let p = parity_project(TransitionKind::WipeLeft, Layout::Plein, &media);
        let (w, h) = (even(p.width as f64), even(p.height as f64));
        let fps = p.fps as f64;
        let (a, b) = (1.8, 2.6);
        let o = Opts { w, h, fps, video: true, audio: false, max_dur: None };
        let (g, v, au, d) = range_graph(&p, &HashMap::new(), a, b, &o).unwrap();
        assert!((d - 0.8).abs() < 1e-9 && v == "[vcut]" && au == "[aout]", "{d} {v} {au}");
        let n = 16;
        let out = command("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-nostdin"]).args(&g.args)
            .args(["-filter_complex", &g.filters.join(";"), "-map", &v, "-frames:v", &n.to_string(), "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
            .stdin(Stdio::null()).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let frames: Vec<image::RgbImage> = out.stdout.chunks_exact((w * h * 3) as usize).map(|c| image::RgbImage::from_raw(w, h, c.to_vec()).unwrap()).collect();
        assert_eq!(frames.len(), n);
        let pics = layer_pics(&p);
        for (k, e) in frames.iter().enumerate() {
            let t = a + k as f64 / fps;
            let m = mad_cpu(e, &cpu_frame(&p, t, &pics));
            assert!(m < 4.5, "image {k} ({t:.2} s) : écart {m:.2}");
        }
        // With sound, the audio is cut at the same point; from the window's start nothing is cut.
        let (g, _, au, _) = range_graph(&p, &HashMap::new(), a, b, &Opts { audio: true, ..o }).unwrap();
        assert!(au == "[acut]" && g.filters.iter().any(|l| l.starts_with("[aout]atrim=start=0.3")), "{:?}", g.filters.last());
        let (_, v0, _, d0) = range_graph(&p, &HashMap::new(), 1.5, 2.6, &o).unwrap();
        assert!(v0 == "[vout]" && (d0 - 1.1).abs() < 1e-9);
        assert!(range_graph(&p, &HashMap::new(), 2.0, 2.0, &o).is_err());
    }

    /// `n` frames of the export graph from `from`, decoded losslessly.
    fn graph_frames(p: &Project, from: f64, n: usize) -> Vec<image::RgbImage> {
        let (w, h) = (even(p.width as f64), even(p.height as f64));
        let fps = p.fps as f64;
        let work = work_dir("parite").unwrap();
        let overlays = render_overlays(p, w, h, &work, None, &AtomicBool::new(false), &|_, _| {}).unwrap();
        let g = build(p, &overlays, from, &Opts { w, h, fps, video: true, audio: false, max_dur: Some(n as f64 / fps) }).unwrap();
        let out = command("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-nostdin"]).args(&g.args)
            .args(["-filter_complex", &g.filters.join(";"), "-map", "[vout]", "-frames:v", &n.to_string(), "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
            .stdin(Stdio::null()).output().unwrap();
        let _ = std::fs::remove_dir_all(&work);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        out.stdout.chunks_exact((w * h * 3) as usize).map(|c| image::RgbImage::from_raw(w, h, c.to_vec()).unwrap()).collect()
    }

    /// Pictures of the clips, decoded at the size the export scales them to.
    fn layer_pics(p: &Project) -> HashMap<u64, crate::compose::Pic> {
        let (pw, ph) = (p.width as f64, p.height as f64);
        let mut out = HashMap::new();
        for c in p.tracks.iter().filter(|t| t.kind == TrackKind::Video).flat_map(|t| &t.clips) {
            let Some(m) = c.media_id.and_then(|id| p.media(id)) else { continue };
            let fit = (pw / m.width as f64).min(ph / m.height as f64) * c.scale as f64;
            let (fw, fh) = (even(m.width as f64 * fit), even(m.height as f64 * fit));
            // Decoded at project size with the clip's own filters, as the preview decodes it.
            let f = crate::media::frame_at(m, 0.0, fw, fh, &clip_filters(c, 1.0)).unwrap();
            out.insert(c.id, crate::compose::Pic::from_straight(f.width as usize, f.height as usize, &f.rgba));
        }
        out
    }

    /// Cropped borders turn transparent in the preview and in the export alike: the track below shows through,
    /// and the kept part does not move.
    #[test]
    fn crop_matches_preview() {
        let media = gradients();
        let mut p = Project::default();
        p.width = 320; p.height = 180; p.fps = 20;
        p.media = media.to_vec();
        let mut top = clip(10, Some(1), 0.0, 0.0, 2.0);
        top.scale = 0.6;
        top.x = 20.0;
        top.effects.crop = [0.2, 0.1, 0.3, 0.0];
        p.tracks[0].clips = vec![top.clone()];
        p.tracks[1].clips = vec![clip(12, Some(3), 0.0, 0.0, 2.0)];
        let fx = clip_filters(&top, 1.0);
        assert_eq!(fx.matches("drawbox").count(), 3, "{fx}");
        assert!(fx.starts_with("format=rgba,") && !fx.contains("ih-ceil"), "{fx}");
        // Images keep the boxes after their alpha is restored (geometry part of alpha_safe).
        let safe = alpha_safe(&format!("eq=brightness=0.1,{fx}"), "t", true);
        assert!(safe.find("alphamerge").unwrap() < safe.find("drawbox").unwrap(), "{safe}");
        let (w, h) = (even(p.width as f64), even(p.height as f64));
        let o = Opts { w, h, fps: p.fps as f64, video: true, audio: false, max_dur: None };
        let (g, v, ..) = range_graph(&p, &HashMap::new(), 0.5, 0.6, &o).unwrap();
        let out = command("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-nostdin"]).args(&g.args)
            .args(["-filter_complex", &g.filters.join(";"), "-map", &v, "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
            .stdin(Stdio::null()).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let e = image::RgbImage::from_raw(w, h, out.stdout[..(w * h * 3) as usize].to_vec()).unwrap();
        let cpu = cpu_frame(&p, 0.5, &layer_pics(&p));
        let m = mad_cpu(&e, &cpu);
        assert!(m < 3.0 && outliers(&e, &cpu) < MAX_OUTLIERS, "écart {m:.2}");
        // The layer covers x 84..276 (192 px wide, centred 20 px right) and y 36..144. Left 20 % (39 px),
        // right 30 % (58 px) and top 10 % (11 px) are cut: x 84..123, x 218..276 and y 36..47 show the background.
        let mut only_bg = p.clone();
        only_bg.tracks[0].clips.clear();
        let bg = cpu_frame(&only_bg, 0.5, &layer_pics(&only_bg));
        let at = |c: &crate::compose::Canvas, x: usize, y: usize| luma(&c.px[y * 320 + x][..3]);
        for (x, y) in [(100, 90), (250, 90), (170, 40)] { assert!((at(&cpu, x, y) - at(&bg, x, y)).abs() < 2.0, "fond attendu en ({x}, {y})"); }
        // Kept part: A's blue (205) instead of the background's (about 90).
        let blue = |c: &crate::compose::Canvas, x: usize, y: usize| c.px[y * 320 + x][2] as f64;
        assert!(blue(&cpu, 170, 90) > 190.0 && blue(&bg, 170, 90) < 110.0, "image attendue au centre");
        assert!(e.get_pixel(170, 90)[2] > 190 && e.get_pixel(100, 90)[2] < 110, "export : image au centre, fond à gauche");
    }

    /// A green screen video keyed on V2 over a background: the export shows the background where the screen
    /// was, keeps the subject, and matches the preview.
    #[test]
    fn key_matches_preview() {
        let media = gradients();
        let d = app_dir("tests").join("incrustation");
        std::fs::create_dir_all(&d).unwrap();
        let vid = d.join("ecran_vert.mp4");
        if !vid.is_file() {
            let st = command("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i",
                "color=c=0x00B140:s=320x180:r=20:d=2,drawbox=x=100:y=50:w=120:h=80:color=0xDC1E1E:t=fill",
                "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "12"]).arg(&vid).status().unwrap();
            assert!(st.success());
        }
        let mut p = Project::default();
        p.width = 320; p.height = 180; p.fps = 20;
        p.media = media.to_vec();
        p.media.push(crate::media::probe(&vid, 4).unwrap());
        let mut top = clip(10, Some(4), 0.0, 0.0, 2.0);
        top.effects.key = Some(ChromaKey::default());
        p.tracks[0].clips = vec![top];
        p.tracks[1].clips = vec![clip(12, Some(3), 0.0, 0.0, 2.0)];
        let (w, h) = (even(p.width as f64), even(p.height as f64));
        let o = Opts { w, h, fps: p.fps as f64, video: true, audio: false, max_dur: None };
        let (g, v, ..) = range_graph(&p, &HashMap::new(), 0.5, 0.6, &o).unwrap();
        let out = command("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-nostdin"]).args(&g.args)
            .args(["-filter_complex", &g.filters.join(";"), "-map", &v, "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
            .stdin(Stdio::null()).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let e = image::RgbImage::from_raw(w, h, out.stdout[..(w * h * 3) as usize].to_vec()).unwrap();
        let cpu = cpu_frame(&p, 0.5, &layer_pics(&p));
        let m = mad_cpu(&e, &cpu);
        assert!(m < 3.0 && outliers(&e, &cpu) < MAX_OUTLIERS, "écart {m:.2}");
        // Where the screen was: the background (green 150, blue 120 - y / 3), not the studio green (177, 64).
        for (x, y) in [(30, 30), (290, 150), (60, 160)] {
            let bg = gradient_px(2, x, y);
            let px = e.get_pixel(x, y);
            let diff = (0..3).map(|i| (px[i] as f64 - bg[i]).abs()).fold(0.0, f64::max);
            assert!(diff < 14.0, "fond attendu en ({x}, {y}) : {px:?} contre {bg:?}");
        }
        // The subject stays.
        let px = e.get_pixel(160, 90);
        assert!(px[0] > 180 && px[1] < 70 && px[2] < 70, "sujet rouge attendu : {px:?}");
    }

    /// A keyed green screen that leaves through a transition, over a background on the track below: the
    /// soft alpha of the key goes through xfade in the export and through the CPU compositor in the preview,
    /// and both show the same picture. In a crossfade, where the screen was, the background takes the keyed
    /// clip's share of the mix.
    #[test]
    fn key_inside_transition() {
        let media = gradients();
        let d = app_dir("tests").join("incrustation");
        std::fs::create_dir_all(&d).unwrap();
        // 4 s long: the keyed clip has source on both sides of the window.
        let vid = d.join("ecran_vert_4s.mp4");
        if !vid.is_file() {
            let st = command("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i",
                "color=c=0x00B140:s=320x180:r=20:d=4,drawbox=x=100:y=50:w=120:h=80:color=0xDC1E1E:t=fill",
                "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "12"]).arg(&vid).status().unwrap();
            assert!(st.success());
        }
        let screen = crate::media::probe(&vid, 4).unwrap();
        let mut report = vec![];
        for kind in [TransitionKind::Fade, TransitionKind::Dissolve, TransitionKind::WipeLeft] {
            let mut p = Project::default();
            p.width = 320; p.height = 180; p.fps = 20;
            p.media = media.to_vec();
            p.media.push(screen.clone());
            let mut a = clip(10, Some(4), 0.0, 1.0, 3.0);
            a.effects.key = Some(ChromaKey::default());
            a.transition = Some(Transition { kind, duration: 1.0 });
            p.tracks[0].clips = vec![a, clip(11, Some(2), 2.0, 0.0, 2.0)];
            p.tracks[1].clips = vec![clip(12, Some(3), 0.0, 0.0, 4.0)];
            let span = p.transitions()[0];
            let wa = span.center - span.half;
            let frames = graph_frames(&p, wa, 21);
            let pics = layer_pics(&p);
            let floor = mad_cpu(&frames[0], &cpu_frame(&p, wa, &pics));
            for k in [5usize, 10, 15] {
                let c = cpu_frame(&p, wa + k as f64 / 20.0, &pics);
                let (m, o) = (mad_cpu(&frames[k], &c), outliers(&frames[k], &c));
                if m >= 3.0 || o >= MAX_OUTLIERS {
                    report.push(format!("{} {k}/20 : écart {m:.2} (départ {floor:.2}), {o} points", kind.xfade()));
                }
            }
            // Crossfade: at (30, 30) the keyed clip is transparent, so the background takes its share.
            if kind == TransitionKind::Fade {
                for k in [5usize, 10, 15] {
                    let pb = k as f64 / 20.0;
                    let (eb, bg) = (gradient_px(1, 30, 30), gradient_px(2, 30, 30));
                    let got = frames[k].get_pixel(30, 30);
                    for ch in 0..3 {
                        let want = eb[ch] * pb + bg[ch] * (1.0 - pb);
                        if (got[ch] as f64 - want).abs() >= 8.0 { report.push(format!("fondu {k}/20, canal {ch} : {} au lieu de {want:.0}", got[ch])); }
                    }
                }
            }
        }
        assert!(report.is_empty(), "{}", report.join("\n"));
    }

    /// What the preview shows at `t`, computed on the CPU with the preview's own functions.
    fn cpu_frame(p: &Project, t: f64, pics: &HashMap<u64, crate::compose::Pic>) -> crate::compose::Canvas {
        use crate::preview::{Item, draw_clip, draw_list, transition_canvas};
        let (w, h) = (p.width as usize, p.height as usize);
        let mut base = crate::compose::Canvas::filled(w, h, [0, 0, 0, 255]);
        for it in draw_list(p, t) {
            match it {
                Item::Clip(c) => if let Some(f) = pics.get(&c.id) { draw_clip(&mut base, p, c, t, f) },
                Item::Span(s) => base.over(&transition_canvas(p, &s, t, w, h, |id| pics.get(&id))),
            }
        }
        base
    }

    /// Mean luma difference. The export is 4:2:0: its colour is shared by 2x2 pixels, which smears
    /// per-pixel patterns (dissolve, wind) in RGB, while the luma keeps every pixel.
    fn mad_cpu(e: &image::RgbImage, c: &crate::compose::Canvas) -> f64 {
        e.as_raw().chunks(3).zip(&c.px).map(|(x, y)| (luma(x) - luma(&y[..3])).abs()).sum::<f64>() / c.px.len() as f64
    }
    fn luma(p: &[u8]) -> f64 { 0.299 * p[0] as f64 + 0.587 * p[1] as f64 + 0.114 * p[2] as f64 }
    /// At most 1 % of the pixels of a 320x180 frame may differ a lot.
    const MAX_OUTLIERS: usize = 576;
    /// Pixels whose luma differs by more than 40 levels (a misplaced edge, a wrong region).
    fn outliers(e: &image::RgbImage, c: &crate::compose::Canvas) -> usize {
        e.as_raw().chunks(3).zip(&c.px).filter(|(x, y)| (luma(x) - luma(&y[..3])).abs() > 40.0).count()
    }

    /// Every transition, in four layouts, at 5 points of its window: the preview's CPU composite equals
    /// the export frame (mean difference within 2.5 levels of the same comparison at the window start).
    #[test]
    fn preview_matches_export_all_transitions() {
        let media = gradients();
        let dir = app_dir("tests").join("parite");
        let ks = [3usize, 7, 10, 13, 17];
        let layouts = [Layout::Plein, Layout::Incrust, Layout::Decale, Layout::Rogne];
        let cases: Vec<(TransitionKind, Layout)> = TransitionKind::ALL.iter().flat_map(|&k| layouts.map(|l| (k, l))).collect();
        let results = Mutex::new(vec![]);
        let direct: Mutex<Vec<String>> = Mutex::new(vec![]);
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|s| for _ in 0..6 {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let Some(&(kind, layout)) = cases.get(i) else { break };
                let p = parity_project(kind, layout, &media);
                let span = p.transitions()[0];
                let wa = span.center - span.half;
                let frames = graph_frames(&p, wa, 21);
                let pics = layer_pics(&p);
                let save = |k: usize, c: &crate::compose::Canvas| {
                    let name = format!("{}_{layout:?}_{k}", kind.xfade());
                    frames[k].save(dir.join(format!("{name}_export.png"))).unwrap();
                    image::RgbaImage::from_raw(c.w as u32, c.h as u32, c.to_straight()).unwrap().save(dir.join(format!("{name}_apercu.png"))).unwrap();
                };
                let c0 = cpu_frame(&p, wa, &pics);
                let floor = mad_cpu(&frames[0], &c0);
                if floor > 2.0 { save(0, &c0); }
                let mut worst = (0, 0.0f64);
                let mut worst_out = (0, 0usize);
                for &k in &ks {
                    let c = cpu_frame(&p, wa + k as f64 / 20.0, &pics);
                    let m = mad_cpu(&frames[k], &c);
                    let o = outliers(&frames[k], &c);
                    if m > worst.1 { worst = (k, m); }
                    if o > worst_out.1 { worst_out = (k, o); }
                    if m > floor + 2.5 || o > MAX_OUTLIERS { save(k, &c); }
                }
                // Independent check (no compositor): in the offset layout, a fade shows the A picture over the
                // background with weight = xfade progress, at a pixel only A covers.
                if kind == TransitionKind::Fade && layout == Layout::Decale {
                    for &k in &ks {
                        let pa = 1.0 - k as f64 / 20.0;
                        // A covers x 20..180, y 30..120 at half size: (40, 50) shows A's source pixel (40, 40).
                        let (ea, bg) = (gradient_px(0, 40, 40), gradient_px(2, 40, 50));
                        let got = frames[k].get_pixel(40, 50);
                        for c in 0..3 {
                            let want = ea[c] * pa + bg[c] * (1.0 - pa);
                            if (got[c] as f64 - want).abs() >= 6.0 {
                                direct.lock().unwrap().push(format!("fondu sur incrustation {k}/20, canal {c} : {} au lieu de {want:.0}", got[c]));
                            }
                        }
                    }
                }
                // Same with crops: at (30, 100) A is cropped (left 20 %) and B is not, so the background takes
                // A's share of the fade.
                if kind == TransitionKind::Fade && layout == Layout::Rogne {
                    for &k in &ks {
                        let pb = k as f64 / 20.0;
                        let (eb, bg) = (gradient_px(1, 30, 100), gradient_px(2, 30, 100));
                        let got = frames[k].get_pixel(30, 100);
                        for c in 0..3 {
                            let want = eb[c] * pb + bg[c] * (1.0 - pb);
                            if (got[c] as f64 - want).abs() >= 6.0 {
                                direct.lock().unwrap().push(format!("fondu rogné {k}/20, canal {c} : {} au lieu de {want:.0}", got[c]));
                            }
                        }
                    }
                }
                results.lock().unwrap().push((kind, layout, floor, worst, worst_out));
            });
        });
        let mut results = results.into_inner().unwrap();
        results.sort_by_key(|r| (TransitionKind::ALL.iter().position(|k| *k == r.0), r.1 as u8));
        let report: Vec<String> = results.iter().map(|(k, l, fl, (wk, wm), (ok, on))| format!("{:<12} {:<8} plancher {fl:.2}  pire {wm:.2} ({wk}/20)  pixels faux {on:>4} ({ok}/20)", k.xfade(), format!("{l:?}"))).collect();
        std::fs::write(dir.join("rapport.txt"), report.join("\n")).unwrap();
        let bad: Vec<&String> = results.iter().zip(&report).filter(|((_, _, fl, (_, wm), (_, on)), _)| *wm > fl + 2.5 || *fl > 3.0 || *on > MAX_OUTLIERS).map(|(_, r)| r).collect();
        assert_eq!(results.len(), TransitionKind::ALL.len() * layouts.len());
        let direct = direct.into_inner().unwrap();
        assert!(bad.is_empty() && direct.is_empty(), "{} écarts :\n{}\n{}", bad.len(), bad.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n"), direct.join("\n"));
    }

    /// A still captured inside a transition window equals the exported frame.
    #[test]
    fn still_inside_window_matches_export() {
        let dir = app_dir("tests").join("transitions");
        let mut p = small();
        for (i, kind) in [TransitionKind::Fade, TransitionKind::Radial, TransitionKind::CoverUp].into_iter().enumerate() {
            let t = i as f64 * 4.0;
            let mut a = clip(100 + i as u64 * 2, Some(10), t, 1.0, 3.0);
            a.transition = Some(Transition { kind, duration: 1.0 });
            p.tracks[1].clips.push(a);
            p.tracks[1].clips.push(clip(101 + i as u64 * 2, Some(11), t + 2.0, 0.0, 2.0));
        }
        assert_eq!(p.transitions().len(), 3);
        let out = dir.join("fenetres.mp4");
        run(&p, &out, &ExportSettings { quality: Quality::Haute, gpu: false, ..Default::default() });
        for (i, t) in [(0usize, 1.8), (1, 6.0), (2, 10.24)] { // frame-aligned times inside the windows
            let s = still(&p, t, &format!("still_{i}.png"));
            let e = grab(&out, t, &dir.join(format!("still_ref_{i}.png")));
            assert!(mad(&s, &e) < 6.0, "{i} {}", mad(&s, &e));
        }
    }

    /// Keyframes, speed ramp, tracked blur mask, curves, LUT, blend mode, track level and ducking all go
    /// through ffmpeg together; then a pixelate mask on the graphics card's encoder and a still capture.
    /// Keyed opacity on a clip that starts late: the fade follows clip time, not timeline time.
    #[test]
    fn keyed_opacity_late_clip() {
        use crate::model::{Key, Pose};
        let dir = app_dir("tests").join("new_features");
        let _ = std::fs::create_dir_all(&dir);
        let mut p = small();
        let mut a = clip(1, Some(10), 2.0, 0.0, 2.0);
        let p0 = Pose { scale: 1.0, x: 0.0, y: 0.0, rotation: 0.0, opacity: 1.0, volume: 1.0 };
        a.keys = vec![Key::at(0.0, p0, Ease::Linear), Key::at(2.0, Pose { opacity: 0.0, ..p0 }, Ease::Linear)];
        p.tracks[1].clips = vec![a];
        let out = dir.join("opacite_tardive.mp4");
        run(&p, &out, &ExportSettings { quality: Quality::Haute, gpu: false, ..Default::default() });
        let mean = |im: &image::RgbaImage| im.pixels().map(|q| q[0] as f64 + q[1] as f64 + q[2] as f64).sum::<f64>() / (im.width() * im.height()) as f64;
        let (start, mid, end) = (grab(&out, 2.05, &dir.join("op_debut.png")), grab(&out, 3.0, &dir.join("op_milieu.png")), grab(&out, 3.9, &dir.join("op_fin.png")));
        let (m0, m1, m2) = (mean(&start), mean(&mid), mean(&end));
        assert!(m1 < m0 * 0.65 && m1 > m0 * 0.35, "{m0} {m1}");
        assert!(m2 < m0 * 0.12, "{m0} {m2}");
    }

    #[test]
    fn new_features_export() {
        use crate::model::{Curves, Key, Mask, MaskKind, MaskMode, Pose};
        let dir = app_dir("tests").join("new_features");
        let _ = std::fs::create_dir_all(&dir);
        let lut = dir.join("identite.cube");
        std::fs::write(&lut, "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n").unwrap();
        let mut p = small();
        let mut a = clip(1, Some(10), 0.0, 0.0, 3.0);
        a.speed = 0.5;
        a.speed_end = Some(2.0);
        assert!((a.duration() - 2.4).abs() < 1e-9);
        let p0 = Pose { scale: 1.0, x: 0.0, y: 0.0, rotation: 0.0, opacity: 1.0, volume: 1.0 };
        a.keys = vec![Key::at(0.0, p0, Ease::Linear), Key::at(2.0, Pose { scale: 0.5, x: 60.0, y: -20.0, rotation: 30.0, opacity: 0.4, volume: 0.2 }, Ease::InOut)];
        a.mask = Some(Mask { mode: MaskMode::Blur, track: vec![[0.0, 0.3, 0.5], [2.0, 0.7, 0.5]], ..Default::default() });
        a.curves = Some(Curves { master: vec![[0.0, 0.0], [0.5, 0.65], [1.0, 1.0]], ..Default::default() });
        a.lut = Some(lut.clone());
        let fx = clip_filters(&a, 1.0);
        assert!(fx.contains("curves=master='0.000/0.000 0.500/0.650 1.000/1.000'") && fx.contains("lut3d=file="), "{fx}");
        assert_eq!(split_chain("a=1,curves=master='0/0 1/1',lut3d=file='C\\:/x,y.cube'").len(), 3);
        let mut b = clip(2, Some(12), 0.5, 0.0, 1.5);
        b.blend = BlendMode::Screen;
        b.scale = 0.5;
        b.mask = Some(Mask { mode: MaskMode::Keep, kind: MaskKind::Rectangle, ..Default::default() });
        p.tracks[1].clips = vec![a.clone()];
        p.tracks[0].clips = vec![b];
        p.tracks[2].clips = vec![clip(3, Some(13), 0.0, 0.0, 2.4)];
        p.tracks[2].duck = true;
        p.tracks[2].volume = 0.8;
        let out = dir.join("tout.mp4");
        run(&p, &out, &ExportSettings { quality: Quality::Rapide, gpu: false, ..Default::default() });
        assert!((fmt_duration(&out) - 2.4).abs() < 0.12, "{}", fmt_duration(&out));
        let _ = (grab(&out, 0.2, &dir.join("tout_debut.png")), grab(&out, 2.2, &dir.join("tout_fin.png")));

        let mut c = a.clone();
        c.mask = Some(Mask { mode: MaskMode::Pixelate, amount: 0.05, kind: MaskKind::Rectangle, ..Default::default() });
        c.keys.clear();
        c.speed_end = None;
        c.speed = 1.0;
        p.tracks[1].clips = vec![c];
        p.tracks[0].clips.clear();
        let out = dir.join("pixels.mp4");
        run(&p, &out, &ExportSettings { quality: Quality::Rapide, gpu: true, ..Default::default() });
        assert!((fmt_duration(&out) - 3.0).abs() < 0.12);
        render_still(&p, 1.0, &dir.join("pixels_still.png")).unwrap();
        println!("encodeur : {:?}", gpu_encoder());
    }

    #[test]
    fn features_export() {
        let dir = app_dir("tests").join("features");
        // Chain A -> B -> C on V1 (B has a head and a tail window) + a hidden V2.
        let mut p = small();
        let mut a = clip(1, Some(10), 0.0, 0.0, 1.5);
        a.transition = Some(Transition { kind: TransitionKind::WipeLeft, duration: 1.0 });
        let mut b = clip(2, Some(11), 1.5, 0.5, 2.0);
        b.transition = Some(Transition { kind: TransitionKind::Fade, duration: 1.0 });
        let c = clip(3, Some(12), 3.0, 0.0, 1.5);
        p.tracks[1].clips = vec![a, b, c];
        p.tracks[0].clips = vec![clip(4, Some(12), 0.0, 0.0, 4.5)];
        p.tracks[0].hidden = true;
        assert_eq!(p.transitions().len(), 2);
        let out = dir.join("chain.mp4");
        run(&p, &out, &ExportSettings { quality: Quality::Rapide, gpu: false, ..Default::default() });
        assert!((fmt_duration(&out) - 4.5).abs() < 0.1);
        let fr = grab(&out, 0.3, &dir.join("chain_a.png"));
        assert!(red_box(&fr).4 < 20000, "V2 masquée visible");
        let mid = grab(&out, 2.0, &dir.join("chain_b.png"));
        let end = grab(&out, 4.2, &dir.join("chain_c.png"));
        assert!(red_box(&end).4 > 45000 && red_box(&mid).4 < 20000, "{} {}", red_box(&end).4, red_box(&mid).4);
        let _ = (grab(&out, 1.5, &dir.join("chain_ab.png")), grab(&out, 3.0, &dir.join("chain_bc.png")));
        assert!(ffprobe_streams(&out).iter().any(|(k, _)| k == "audio"));

        // Effects: export frame equals preview decoding with the same filters.
        let mut p = small();
        let mut e = clip(1, Some(10), 0.0, 1.0, 3.0);
        e.effects = Effects { brightness: 0.1, contrast: 1.2, saturation: 1.4, hue: 20.0, blur: 4.0, grayscale: false, sepia: true, vignette: 0.7, flip_h: true, flip_v: false, ..Default::default() };
        p.tracks[1].clips = vec![e.clone()];
        let fx = clip_filters(&e, 1.0);
        assert!(fx.contains("gblur=sigma=4") && fx.contains("hflip") && fx.contains("vignette"), "{fx}");
        assert_eq!(clip_filters(&clip(9, None, 0.0, 0.0, 1.0), 1.0), "");
        let out = dir.join("effects.mp4");
        run(&p, &out, &ExportSettings { quality: Quality::Haute, gpu: false, ..Default::default() });
        let ex = grab(&out, 1.0, &dir.join("effects.png"));
        let pv = crate::media::frame_at(p.media(10).unwrap(), 2.0, 320, 180, &fx).unwrap();
        let pv = image::RgbaImage::from_raw(pv.width, pv.height, pv.rgba).unwrap();
        pv.save(dir.join("effects_preview.png")).unwrap();
        assert!(mad(&ex, &pv) < 6.0, "aperçu/export : {}", mad(&ex, &pv));
        let mut g = e.clone();
        g.effects = Effects { grayscale: true, ..Default::default() };
        p.tracks[1].clips = vec![g];
        let s = still(&p, 0.5, "gray.png");
        assert!(s.pixels().all(|px| (px[0] as i32 - px[2] as i32).abs() < 12));

        // Rotation (clockwise) of an arrow shape, and a hollow rectangle.
        let mut p = small();
        let mut ar = clip(1, None, 0.0, 0.0, 2.0);
        ar.shape = Some(Shape { kind: ShapeKind::Arrow, w: 160.0, h: 60.0, color: [255, 0, 0, 255], fill: [0; 4], stroke: 12.0 });
        ar.rotation = 90.0;
        p.tracks[0].clips = vec![ar];
        let mut rc = clip(2, None, 0.0, 0.0, 2.0);
        rc.shape = Some(Shape { kind: ShapeKind::Rectangle, w: 300.0, h: 160.0, color: [0, 0, 255, 255], fill: [0; 4], stroke: 6.0 });
        p.tracks[1].clips = vec![rc];
        let s = still(&p, 1.0, "shapes.png");
        let (x0, x1, y0, y1, _) = red_box(&s);
        assert!(x1 - x0 < 75 && y1 - y0 > 140, "{x0} {x1} {y0} {y1}");
        let red = |ya: u32, yb: u32| s.enumerate_pixels().filter(|(_, y, p)| *y >= ya && *y < yb && p[0] > 150 && p[1] < 90).count();
        assert!(red(90, 180) > red(0, 90) * 2, "la pointe doit être en bas (sens horaire)");
        assert!(s.get_pixel(60, 10)[2] > 150 && s.get_pixel(60, 40)[2] < 60, "rectangle creux");
        // Rotation of a picture: 2:1 red image turned 90 degrees.
        let mut p = small();
        let mut im = clip(1, Some(12), 0.0, 0.0, 2.0);
        im.scale = 0.5; im.rotation = 90.0;
        p.tracks[1].clips = vec![im];
        let (x0, x1, y0, y1, _) = red_box(&still(&p, 1.0, "rot.png"));
        assert!(((x1 - x0) as i32 - 80).abs() <= 3 && ((y1 - y0) as i32 - 160).abs() <= 3, "{x0} {x1} {y0} {y1}");

        // Motion: pose at start, middle (eased) and end.
        let mut p = small();
        let mut m = clip(1, Some(12), 0.0, 0.0, 2.0);
        m.scale = 0.3; m.x = -80.0; m.y = 20.0;
        m.motion = Some(Motion { end_scale: 0.6, end_x: 60.0, end_y: -20.0, ease: Ease::InOut });
        p.tracks[1].clips = vec![m.clone()];
        for (t, n) in [(0.0, "m0"), (0.6, "m1"), (1.96, "m2")] {
            let (x0, x1, y0, y1, _) = red_box(&still(&p, t, &format!("{n}.png")));
            let (sc, px, py) = m.pose(t);
            let (cx, cy, w) = ((x0 + x1) as f32 / 2.0, (y0 + y1) as f32 / 2.0, (x1 - x0 + 1) as f32);
            assert!((cx - 160.0 - px).abs() < 3.0 && (cy - 90.0 - py).abs() < 3.0 && (w - 320.0 * sc).abs() < 4.0, "{t}: {cx} {cy} {w} vs {sc} {px} {py}");
        }

        // Title with outline and shadow.
        let mut p = small();
        let mut t = clip(1, None, 0.0, 0.0, 1.0);
        t.title = Some(Title { content: "Ab".into(), size: 90.0, color: [255, 255, 255, 255], background: [0; 4], font: "Arial".into(), outline: 5.0, outline_color: [255, 0, 0, 255], shadow: true, ..Title::new("") });
        p.tracks[1].clips = vec![clip(2, Some(11), 0.0, 0.0, 1.0)];
        p.tracks[0].clips = vec![t];
        let s = still(&p, 0.5, "title.png");
        assert!(red_box(&s).4 > 300 && s.pixels().filter(|p| p[0] > 240 && p[1] > 240 && p[2] > 240).count() > 300);

        // Formats: 720p MP4, GIF, MP3.
        let mut p = small();
        p.width = 1920; p.height = 1080;
        p.tracks[1].clips = vec![clip(1, Some(10), 0.0, 0.0, 1.5)];
        let out = dir.join("hd.mp4");
        run(&p, &out, &ExportSettings { height: 720, quality: Quality::Rapide, format: Format::Mp4, gpu: false, ..Default::default() });
        let o = command("ffprobe").args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height", "-of", "csv=p=0"]).arg(&out).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "1280,720");
        assert!((fmt_duration(&out) - 1.5).abs() < 0.1);
        let out = dir.join("anim.gif");
        run(&p, &out, &ExportSettings { height: 0, quality: Quality::Standard, format: Format::Gif, gpu: false, ..Default::default() });
        let o = command("ffprobe").args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=codec_name,width,height", "-of", "csv=p=0"]).arg(&out).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "gif,960,540");
        assert!((fmt_duration(&out) - 1.5).abs() < 0.1, "{}", fmt_duration(&out));
        let out = dir.join("son.mp3");
        run(&p, &out, &ExportSettings { height: 0, quality: Quality::Standard, format: Format::Mp3, gpu: false, ..Default::default() });
        let st = ffprobe_streams(&out);
        assert!(st.len() == 1 && st[0].0 == "audio", "{st:?}");
        assert!((fmt_duration(&out) - 1.5).abs() < 0.1);
        // In/out range: only that part, picture and sound.
        let out = dir.join("plage.mp4");
        run(&p, &out, &ExportSettings { height: 360, quality: Quality::Rapide, format: Format::Mp4, range: Some((0.5, 1.2)), gpu: false, loudness: false });
        assert!((fmt_duration(&out) - 0.7).abs() < 0.1, "{}", fmt_duration(&out));
        assert_eq!(ffprobe_streams(&out).len(), 2);
    }

    #[test]
    fn edge_cases() {
        let dir = app_dir("tests").join("edges");
        // A uses its whole source (muet.mp4 is 5 s): its tail in the window is the frozen last frame.
        let mut p = small();
        let mut a = clip(1, Some(11), 0.0, 0.0, 5.0);
        a.transition = Some(Transition { kind: TransitionKind::WipeLeft, duration: 1.0 });
        p.tracks[1].clips = vec![a, clip(2, Some(10), 5.0, 0.0, 2.0)];
        let out = dir.join("freeze.mp4");
        run(&p, &out, &ExportSettings { quality: Quality::Haute, gpu: false, ..Default::default() });
        assert!((fmt_duration(&out) - 7.0).abs() < 0.1);
        let last = grab(&out, 4.48, &dir.join("freeze_last.png"));
        let f75 = grab(&out, 5.24, &dir.join("freeze_75.png"));
        // Left part of the wipe at 75 % still shows A (smptebars, not black) = its last frame.
        let left = |im: &image::RgbaImage| image::imageops::crop_imm(im, 40, 0, 40, 180).to_image();
        assert!(mad(&left(&f75), &left(&last)) < 8.0, "{}", mad(&left(&f75), &left(&last)));
        assert!(left(&f75).pixels().map(|p| p[0] as u32 + p[1] as u32 + p[2] as u32).sum::<u32>() > 40 * 180 * 100);

        // Image (with alpha path) + effects: export, frame_at and VideoStream all work and agree.
        let mut p = small();
        let mut im = clip(1, Some(12), 0.0, 0.0, 1.0);
        im.scale = 0.5;
        im.effects = Effects { brightness: 0.2, blur: 3.0, flip_h: true, ..Default::default() };
        p.tracks[1].clips = vec![im.clone()];
        let fx = clip_filters(&im, 1.0);
        let s = still(&p, 0.5, "img_fx.png");
        let out = dir.join("img_fx.mp4");
        run(&p, &out, &ExportSettings { quality: Quality::Haute, gpu: false, ..Default::default() });
        let e = grab(&out, 0.52, &dir.join("img_fx_export.png"));
        assert!(mad(&s, &e) < 4.0);
        let m = p.media(12).unwrap();
        let fr = crate::media::frame_at(m, 0.0, 160, 80, &fx).unwrap();
        let pv = image::RgbaImage::from_raw(fr.width, fr.height, fr.rgba).unwrap();
        let ex = image::imageops::crop_imm(&e, 80, 50, 160, 80).to_image();
        let inner = |im: &image::RgbaImage| image::imageops::crop_imm(im, 12, 12, 136, 56).to_image();
        assert!(mad(&inner(&pv), &inner(&ex)) < 8.0, "{}", mad(&inner(&pv), &inner(&ex)));
        let mut vs = crate::media::VideoStream::open(m, 0.0, 1.0, 25, 160, 80, &fx).unwrap();
        let t0 = std::time::Instant::now();
        while vs.try_next().is_none() { assert!(t0.elapsed().as_secs() < 10); std::thread::sleep(std::time::Duration::from_millis(5)); }

        // Still capture near the end of a 10 min timeline stays fast (inputs are seeked).
        let mut p = small();
        p.tracks[1].clips = vec![clip(1, Some(12), 0.0, 0.0, 600.0)];
        p.tracks[0].clips = vec![{ let mut c = clip(2, Some(10), 590.0, 0.0, 6.0); c.scale = 0.5; c }];
        let t0 = std::time::Instant::now();
        let s = still(&p, 595.0, "long.png");
        assert!(t0.elapsed().as_secs_f64() < 5.0, "{:?}", t0.elapsed());
        assert!(red_box(&s).4 > 10000);
    }
}

#[cfg(test)]
mod graph_tests {
    use super::*;
    use crate::model::*;

    #[test]
    fn colour_filters_have_no_commas() {
        let mut c = Clip::default();
        c.effects = Effects { temperature: 0.5, tint: -0.3, gamma: 1.4, sharpen: 0.8, brightness: 0.1, ..Default::default() };
        let parts = effect_parts(&c, 0.5);
        assert!(parts.0.iter().all(|s| !s.contains(',')), "{parts:?}");
        let fx = clip_filters(&c, 0.5);
        assert!(fx.contains("colorchannelmixer=rr=1.") && fx.contains("gamma=1.4") && fx.contains("unsharp=3:3:0.8"), "{fx}");
        assert_eq!(clip_filters(&Clip::default(), 1.0), "");
        // The key and despill are single parts too.
        c.effects.key = Some(ChromaKey { similarity: 0.123456, ..Default::default() });
        assert!(key_parts(&c).iter().all(|s| !s.contains(',')), "{:?}", key_parts(&c));
    }

    /// The first loudnorm pass prints its measures as JSON after the log lines; silence gives -inf.
    #[test]
    fn loudness_measures() {
        let log = |i: &str| ["[Parsed_loudnorm_0 @ 0000] ".to_string(), "{".into(), format!("\t\"input_i\" : \"{i}\","), "\t\"input_tp\" : \"-7.24\",".into(),
            "\t\"input_lra\" : \"0.00\",".into(), "\t\"input_thresh\" : \"-33.54\",".into(), "\t\"output_i\" : \"-14.37\",".into(),
            "\t\"normalization_type\" : \"dynamic\",".into(), "\t\"target_offset\" : \"0.37\"".into(), "}".into()];
        assert_eq!(loudnorm_measure(&log("-23.54")).as_deref(),
            Some("measured_I=-23.54:measured_TP=-7.24:measured_LRA=0:measured_thresh=-33.54:offset=0.37:linear=true"));
        assert_eq!(loudnorm_measure(&log("-inf")), None);
        assert_eq!(loudnorm_measure(&["Stream mapping:".to_string()]), None);
        assert!(loudnorm_target().starts_with("loudnorm=I=-14:TP=-1.5:LRA=11"));
    }

    /// The key runs first (before the colour filters), despill only for green or blue screens, and every
    /// chain that keys goes through alpha_safe; a source with alpha multiplies the key with its own alpha.
    #[test]
    fn key_chain() {
        let mut c = Clip { out: 2.0, ..Default::default() };
        assert!(!needs_alpha(&clip_filters(&c, 1.0)));
        c.effects.brightness = 0.1;
        c.effects.key = Some(ChromaKey::default());
        let fx = clip_filters(&c, 1.0);
        assert!(fx.starts_with("chromakey=color=0x00b140:similarity=0.15:blend=0.08,despill=type=green,eq="), "{fx}");
        assert!(needs_alpha(&fx));
        let opaque = alpha_safe(&fx, "t", false);
        assert!(opaque.starts_with("format=yuva444p,chromakey=") && !opaque.contains("blend=all_mode"), "{opaque}");
        // despill and eq run on the colour only, after the key: the alpha comes back with alphamerge.
        assert!(opaque.find("chromakey").unwrap() < opaque.find("[tc]despill=type=green,eq=").unwrap(), "{opaque}");
        let with_alpha = alpha_safe(&fx, "t", true);
        assert!(with_alpha.contains("blend=all_mode=multiply") && with_alpha.starts_with("format=rgba,split=3"), "{with_alpha}");
        c.effects.key = Some(ChromaKey { color: ChromaKey::BLUE, ..Default::default() });
        assert!(clip_filters(&c, 1.0).contains("despill=type=blue"));
        c.effects.key = Some(ChromaKey { color: [128, 128, 128], ..Default::default() });
        assert!(!clip_filters(&c, 1.0).contains("despill"));
        c.effects.key = Some(ChromaKey { despill: false, similarity: f32::NAN, blend: 9.0, ..Default::default() });
        let fx = clip_filters(&c, 1.0);
        assert!(fx.contains("similarity=0.15:blend=0.5") && !fx.contains("despill"), "{fx}");
        // The look reset keeps the key, as it keeps the crop.
        c.effects.grayscale = true;
        EffectPreset::Aucun.apply(&mut c.effects);
        assert!(c.effects.keyed() && c.effects.look_neutral());
    }

    /// A picture with transparent parts keeps them when keyed: transparent stays transparent, the green
    /// turns transparent, the rest stays opaque (chromakey alone would make the transparent part opaque).
    #[test]
    fn key_keeps_picture_alpha() {
        let d = app_dir("tests").join("incrustation");
        std::fs::create_dir_all(&d).unwrap();
        let png = d.join("trois_zones.png");
        // Left third transparent (black), middle studio green, right third red.
        image::RgbaImage::from_fn(60, 20, |x, _| image::Rgba(if x < 20 { [0, 0, 0, 0] } else if x < 40 { [0, 177, 64, 255] } else { [220, 30, 30, 255] })).save(&png).unwrap();
        let m = crate::media::probe(&png, 1).unwrap();
        let mut c = Clip { media_id: Some(1), out: 2.0, ..Default::default() };
        c.effects.key = Some(ChromaKey::default());
        for bright in [0.0, 0.1] {
            c.effects.brightness = bright;
            let f = crate::media::frame_at(&m, 0.0, 60, 20, &clip_filters(&c, 1.0)).unwrap();
            let a = |x: usize| f.rgba[(10 * 60 + x) * 4 + 3];
            assert_eq!((a(10), a(30)), (0, 0), "transparent et vert : transparents (luminosité {bright})");
            assert_eq!(a(50), 255, "rouge : opaque (luminosité {bright})");
            assert!(f.rgba[(10 * 60 + 50) * 4] > 200, "le rouge reste rouge");
        }
    }

    #[test]
    fn concat_script_fills_gaps_and_repeats_last() {
        let s = concat_script(&[("a.png".into(), 1.0, 2.0), ("b.png".into(), 3.0, 4.5)], "blank.png");
        assert_eq!(s, "ffconcat version 1.0
file 'a.png'
duration 1
file 'blank.png'
duration 1
file 'b.png'
duration 1.5
file 'b.png'
");
    }

    #[test]
    fn plain_runs() {
        let mut ov = HashMap::new();
        let mk = |id: u64, start: f64| { let mut c = Clip { id, start, out: 1.0, ..Default::default() }; c.title = Some(Title::new("x")); c };
        let cs: Vec<Clip> = (1..=5).map(|i| mk(i, i as f64 * 2.0)).collect();
        for c in &cs { ov.insert(c.id, PathBuf::from(format!("w/overlay_{}.png", c.id))); }
        let items: Vec<(&Clip, f64, f64)> = cs.iter().map(|c| (c, c.start, c.end())).collect();
        let none = |_: u64| false;
        assert_eq!(plain_run_len(&items, &ov, &none), 5);
        let mut faded = cs.clone();
        faded[2].fade_in = 0.2;
        let items: Vec<(&Clip, f64, f64)> = faded.iter().map(|c| (c, c.start, c.end())).collect();
        assert_eq!(plain_run_len(&items, &ov, &none), 2);
    }

    #[test]
    fn reverse_reads_pieces() {
        let mut p = Project::default();
        p.width = 320; p.height = 180;
        p.media.push(Media { id: 9, name: "v".into(), path: std::env::current_exe().unwrap(), kind: MediaType::Video, duration: 20.0, width: 320, height: 180, has_audio: false });
        p.tracks[1].clips = vec![Clip { id: 1, media_id: Some(9), start: 0.0, input: 2.0, out: 14.0, reverse: true, ..Default::default() }];
        let g = build(&p, &HashMap::new(), 0.0, &Opts { w: 320, h: 180, fps: 25.0, video: true, audio: false, max_dur: None }).unwrap();
        let all = g.filters.join(";");
        assert_eq!(all.matches(",reverse,").count(), 3, "{all}");
        assert!(all.contains("concat=n=3:v=1:a=0"));
        // First piece reads the END of the source (14 - 5 = 9 .. 14).
        assert!(g.args.windows(2).any(|w| w[0] == "-ss" && w[1] == "9"), "{:?}", g.args);
    }
}

#[cfg(test)]
mod parity_tools {
    /// Manual tool: RACCORD_STILL="project.json,time,out.png" cargo test still_tool -- --ignored
    #[test]
    #[ignore]
    fn still_tool() {
        let v = std::env::var("RACCORD_STILL").unwrap();
        let mut it = v.split(',');
        let (pj, t, out) = (it.next().unwrap(), it.next().unwrap().parse::<f64>().unwrap(), it.next().unwrap());
        let p: crate::model::Project = serde_json::from_str(&std::fs::read_to_string(pj).unwrap()).unwrap();
        super::render_still(&p, t, std::path::Path::new(out)).unwrap();
    }
}
