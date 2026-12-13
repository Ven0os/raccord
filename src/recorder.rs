//! Screen recording with ffmpeg (gdigrab), optional microphone (dshow).
use crate::media::command;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub struct RecordOptions {
    /// None = whole primary screen. Some((x, y, w, h)) = region.
    pub region: Option<(i32, i32, u32, u32)>,
    pub fps: u32,
    pub cursor: bool,
    /// dshow audio device name; None = no sound.
    pub microphone: Option<String>,
}

/// Encoder + muxer options. Fragmented MP4: a killed or very short recording is still readable.
fn output_args(audio: Option<&str>, fps: u32) -> Vec<String> {
    let mut a: Vec<String> = ["-map", "0:v", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "23", "-pix_fmt", "yuv420p",
        "-vf", "scale=trunc(iw/2)*2:trunc(ih/2)*2"].iter().map(|s| s.to_string()).collect();
    // One keyframe (= one flushed fragment) per second.
    a.extend(["-g".into(), fps.clamp(1, 60).to_string()]);
    if let Some(m) = audio { a.extend(["-map", m, "-c:a", "aac", "-b:a", "160k"].iter().map(|s| s.to_string())); }
    a.extend(["-movflags", "+frag_keyframe+empty_moov+default_base_moof", "-flush_packets", "1", "-f", "mp4"].iter().map(|s| s.to_string()));
    a
}

/// Full ffmpeg argument list (without the program name).
#[cfg(not(target_os = "macos"))]
fn args(opts: &RecordOptions, out: &Path) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y", "-f", "gdigrab"].iter().map(|s| s.to_string()).collect();
    a.extend(["-framerate".into(), opts.fps.clamp(1, 60).to_string(), "-draw_mouse".into(), if opts.cursor { "1" } else { "0" }.into()]);
    if let Some((x, y, w, h)) = opts.region {
        // yuv420p needs even sizes.
        let (w, h) = ((w / 2 * 2).max(2), (h / 2 * 2).max(2));
        a.extend(["-offset_x".into(), x.to_string(), "-offset_y".into(), y.to_string(), "-video_size".into(), format!("{w}x{h}")]);
    }
    a.extend(["-i".into(), "desktop".into()]);
    let mic = opts.microphone.as_deref().map(str::trim).filter(|m| !m.is_empty());
    if let Some(m) = mic { a.extend(["-f".into(), "dshow".into(), "-i".into(), format!("audio={m}")]); }
    a.extend(output_args(mic.map(|_| "1:a"), opts.fps));
    a.push(out.to_string_lossy().into_owned());
    a
}

/// macOS: AVFoundation records the main screen (and the microphone in the same input). A region is
/// cut out after capture; the screen is captured in pixels, the region is given in points, so it is
/// scaled by the ratio of the two (2 on Retina screens).
#[cfg(target_os = "macos")]
fn args(opts: &RecordOptions, out: &Path) -> Vec<String> {
    let mic = opts.microphone.as_deref().map(str::trim).filter(|m| !m.is_empty());
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y", "-f", "avfoundation"].iter().map(|s| s.to_string()).collect();
    a.extend(["-framerate".into(), opts.fps.clamp(1, 60).to_string(), "-capture_cursor".into(), if opts.cursor { "1" } else { "0" }.into()]);
    a.extend(["-i".into(), format!("Capture screen 0:{}", mic.unwrap_or("none"))]);
    let mut o = output_args(mic.map(|_| "0:a"), opts.fps);
    if let Some((x, y, w, h)) = opts.region {
        if let Some(i) = o.iter().position(|s| s == "-vf") {
            o[i + 1] = format!("crop=trunc({w}*iw/{sw}/2)*2:trunc({h}*iw/{sw}/2)*2:{x}*iw/{sw}:{y}*iw/{sw}", sw = screen_points_width());
        }
    }
    a.extend(o);
    a.push(out.to_string_lossy().into_owned());
    a
}

/// Width of the main screen in points (what the window system reports), for the region ratio.
#[cfg(target_os = "macos")]
fn screen_points_width() -> u32 {
    let out = std::process::Command::new("osascript").args(["-e", "tell application \"Finder\" to get bounds of window of desktop"]).output();
    out.ok().and_then(|o| String::from_utf8_lossy(&o.stdout).split(',').nth(2).and_then(|s| s.trim().parse().ok())).unwrap_or(1440)
}

pub struct Recorder { pub out: PathBuf, child: Option<Child>, started: Instant }
impl Recorder {
    /// Starts ffmpeg writing an MP4 to `out`. Errors are French messages.
    pub fn start(opts: &RecordOptions, out: &Path) -> Result<Self, String> {
        if let Some((_, _, w, h)) = opts.region { if w < 2 || h < 2 { return Err(crate::i18n::t("La zone à enregistrer est trop petite.", "The area to record is too small.").into()); } }
        Self::spawn(args(opts, out), out)
    }
    /// Sound only, from microphone `mic` (voice-over), as AAC in a fragmented MP4 that stays readable
    /// if Raccord stops on the way.
    pub fn start_audio(mic: &str, out: &Path) -> Result<Self, String> {
        let input = if cfg!(target_os = "macos") { vec!["-f".to_string(), "avfoundation".into(), "-i".into(), format!(":{mic}")] }
            else { vec!["-f".to_string(), "dshow".into(), "-i".into(), format!("audio={mic}")] };
        let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y"].iter().map(|s| s.to_string()).collect();
        a.extend(input);
        a.extend(["-vn", "-c:a", "aac", "-b:a", "192k", "-ar", "48000", "-movflags", "+frag_keyframe+empty_moov+default_base_moof", "-flush_packets", "1", "-f", "mp4"].iter().map(|s| s.to_string()));
        a.push(out.to_string_lossy().into_owned());
        Self::spawn(a, out)
    }
    fn spawn(args: Vec<String>, out: &Path) -> Result<Self, String> {
        if let Some(dir) = out.parent() { if !dir.as_os_str().is_empty() { let _ = std::fs::create_dir_all(dir); } }
        let mut child = command("ffmpeg").args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn()
            .map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { crate::i18n::t("ffmpeg est introuvable. Installez ffmpeg et ajoutez-le au PATH.", "ffmpeg not found. Install ffmpeg and add it to the PATH.").to_string() } else { if crate::i18n::english() { format!("Cannot start the recording: {e}") } else { format!("Impossible de lancer l'enregistrement : {e}") } })?;
        // A wrong microphone or region makes ffmpeg exit at once: report it now.
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(400) {
            if let Ok(Some(_)) = child.try_wait() {
                let mut s = String::new();
                if let Some(mut e) = child.stderr.take() { let _ = std::io::Read::read_to_string(&mut e, &mut s); }
                let last = s.lines().filter(|l| !l.trim().is_empty()).last().unwrap_or("").to_string();
                return Err(if crate::i18n::english() { format!("The recording could not start: {last}") } else { format!("L'enregistrement n'a pas pu démarrer : {last}") });
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // Drain stderr so ffmpeg never blocks on a full pipe.
        if let Some(mut e) = child.stderr.take() { std::thread::spawn(move || { let _ = std::io::copy(&mut e, &mut std::io::sink()); }); }
        Ok(Self { out: out.to_path_buf(), child: Some(child), started: t0 })
    }
    /// Seconds recorded so far.
    pub fn elapsed(&self) -> f64 { self.started.elapsed().as_secs_f64() }
    /// Stops cleanly (ffmpeg gets `q`), waits for the file to be finalized.
    pub fn stop(mut self) -> Result<PathBuf, String> {
        let Some(mut child) = self.child.take() else { return Ok(self.out.clone()) };
        if let Some(mut stdin) = child.stdin.take() { let _ = stdin.write_all(b"q"); let _ = stdin.flush(); }
        let t0 = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if t0.elapsed() < Duration::from_secs(5) => std::thread::sleep(Duration::from_millis(30)),
                _ => { let _ = child.kill(); let _ = child.wait(); break; }
            }
        }
        if std::fs::metadata(&self.out).map(|m| m.len() > 0).unwrap_or(false) { Ok(self.out.clone()) } else { Err(crate::i18n::t("L'enregistrement est vide.", "The recording is empty.").into()) }
    }
}
impl Drop for Recorder {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() { let _ = c.kill(); let _ = c.wait(); }
    }
}

/// Audio device names from `ffmpeg -list_devices true -f dshow -i dummy` (stderr).
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn parse_devices(stderr: &str) -> Vec<String> {
    let mut v = vec![];
    for l in stderr.lines() {
        let l = l.trim_end();
        if !l.ends_with("(audio)") || l.contains("Alternative name") { continue; }
        let (Some(a), Some(b)) = (l.find('"'), l.rfind('"')) else { continue };
        if b > a + 1 { let n = l[a + 1..b].to_string(); if !v.contains(&n) { v.push(n); } }
    }
    v
}

/// macOS: audio device names from `ffmpeg -f avfoundation -list_devices true -i ""` (stderr), the lines
/// after "AVFoundation audio devices:", like `[AVFoundation indev @ 0x1] [0] MacBook Pro Microphone`.
#[cfg(target_os = "macos")]
pub fn list_microphones() -> Vec<String> {
    let Ok(o) = command("ffmpeg").args(["-hide_banner", "-f", "avfoundation", "-list_devices", "true", "-i", ""]).stdin(Stdio::null()).output() else { return vec![] };
    let err = String::from_utf8_lossy(&o.stderr);
    let mut audio = false;
    let mut v = vec![];
    for l in err.lines() {
        if l.contains("audio devices:") { audio = true; continue; }
        if l.contains("video devices:") { audio = false; continue; }
        if !audio { continue; }
        if let Some(i) = l.rfind("] ") { let n = l[i + 2..].trim(); if !n.is_empty() { v.push(n.to_string()); } }
    }
    v
}

/// Names of dshow audio input devices (for the microphone picker).
#[cfg(not(target_os = "macos"))]
pub fn list_microphones() -> Vec<String> {
    match command("ffmpeg").args(["-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"]).stdin(Stdio::null()).output() {
        Ok(o) => parse_devices(&String::from_utf8_lossy(&o.stderr)),
        Err(_) => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_and_devices() {
        let o = RecordOptions { region: Some((10, -20, 101, 63)), fps: 24, cursor: false, microphone: Some("Micro (USB)".into()) };
        let a = args(&o, Path::new("C:/x/y.mp4")).join(" ");
        assert!(a.contains("-f gdigrab -framerate 24 -draw_mouse 0 -offset_x 10 -offset_y -20 -video_size 100x62 -i desktop"), "{a}");
        assert!(a.contains("-f dshow -i audio=Micro (USB)") && a.contains("-map 1:a") && a.contains("ultrafast") && a.contains("yuv420p") && a.contains("empty_moov"), "{a}");
        let a = args(&RecordOptions { fps: 30, cursor: true, ..Default::default() }, Path::new("o.mp4")).join(" ");
        assert!(a.contains("-draw_mouse 1 -i desktop") && !a.contains("dshow") && !a.contains("offset"), "{a}");
        let err = "[in#0 @ 0] \"Cam\" (video)\n[in#0 @ 0]   Alternative name \"@device_pnp\"\n[in#0 @ 0] \"Microphone (Razer)\" (audio)\n[in#0 @ 0]   Alternative name \"@device_cm_{x}\\wave\"\n[in#0 @ 0] \"Mix\" (audio)\nError opening input file dummy.";
        assert_eq!(parse_devices(err), vec!["Microphone (Razer)".to_string(), "Mix".to_string()]);
        let _ = list_microphones();
    }

    fn valid(p: &Path) -> bool {
        let o = command("ffprobe").args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"]).arg(p).output().unwrap();
        o.status.success() && String::from_utf8_lossy(&o.stdout).trim().parse::<f64>().is_ok_and(|d| d > 0.3)
    }

    #[test]
    fn killed_file_is_valid() {
        // Same muxer options, fed by a synthetic source, killed without `q`.
        let out = crate::media::app_dir("tests").join("rec_kill.mp4");
        let mut c = command("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-y", "-re", "-f", "lavfi", "-i", "testsrc2=s=64x64:r=30"]).args(output_args(None, 30)).arg(&out)
            .stdin(Stdio::null()).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(2500));
        let _ = c.kill();
        let _ = c.wait();
        assert!(valid(&out));
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn tiny_screen_recording() {
        // 64x64 corner for ~1 s; never looked at, deleted right away.
        let out = crate::media::app_dir("tests").join("rec_tiny.mp4");
        let r = Recorder::start(&RecordOptions { region: Some((0, 0, 64, 64)), fps: 15, cursor: false, microphone: None }, &out).unwrap();
        std::thread::sleep(Duration::from_millis(1000));
        assert!(r.elapsed() >= 1.0);
        let t = Instant::now();
        let p = r.stop().unwrap();
        assert!(t.elapsed().as_secs() < 6);
        let ok = valid(&p);
        let _ = std::fs::remove_file(&p);
        assert!(ok);
    }
}
