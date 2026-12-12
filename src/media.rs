//! ffmpeg / ffprobe subprocess helpers.
use crate::model::{Media, MediaType};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::sync::{Arc, Mutex};

/// Folder holding ffmpeg and ffprobe when they are not on the PATH (set by `locate_tools`).
static TOOL_DIR: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);
/// Result of the first search. Every ffmpeg or ffprobe command waits for it: a thumbnail asked at startup,
/// before the search found a folder outside the PATH, would otherwise run the bare name and fail.
static FIRST_SEARCH: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();

/// A Command that never opens a console window.
#[cfg_attr(not(windows), allow(unused_mut))]
fn quiet(mut c: Command) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c
}

fn exe_in(dir: &Path, program: &str) -> PathBuf { dir.join(program).with_extension(std::env::consts::EXE_EXTENSION) }

/// A Command for `program` that never opens a console window. ffmpeg and ffprobe come from
/// the folder found by `locate_tools` when they are not on the PATH.
pub fn command(program: &str) -> Command {
    if program != "ffmpeg" && program != "ffprobe" { return quiet(Command::new(program)); }
    FIRST_SEARCH.get_or_init(locate_tools);
    let dir = TOOL_DIR.read().ok().and_then(|d| d.clone());
    quiet(Command::new(dir.map_or_else(|| PathBuf::from(program), |d| exe_in(&d, program))))
}

/// How to get ffmpeg on this system, for messages.
#[cfg(windows)]
pub const INSTALL_HINT: &str = "Installez-le (winget install ffmpeg) ou placez ffmpeg.exe et ffprobe.exe à côté de Raccord.exe";
#[cfg(target_os = "macos")]
pub const INSTALL_HINT: &str = "Installez-le avec Homebrew (brew install ffmpeg)";
#[cfg(not(any(windows, target_os = "macos")))]
pub const INSTALL_HINT: &str = "Installez le paquet ffmpeg de votre distribution";

/// Folder of Raccord's own files: %LOCALAPPDATA% on Windows, ~/Library/Application Support on macOS.
pub fn data_base() -> PathBuf {
    #[cfg(target_os = "macos")]
    if let Some(h) = std::env::var_os("HOME") { return PathBuf::from(h).join("Library").join("Application Support"); }
    #[cfg(not(any(windows, target_os = "macos")))]
    if let Some(h) = std::env::var_os("HOME") { return PathBuf::from(h).join(".local").join("share"); }
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
}

/// Where ffmpeg usually is when the PATH does not list it: beside Raccord, then the usual install folders
/// (winget links and packages, scoop, chocolatey, C:\ffmpeg; Homebrew on macOS, whose apps get a short PATH).
fn tool_dirs() -> Vec<PathBuf> {
    let mut v = vec![];
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        v.push(d.join("ffmpeg").join("bin"));
        v.push(d.join("ffmpeg"));
        v.push(d);
    }
    if let Some(la) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        let wg = la.join("Microsoft").join("WinGet");
        v.push(wg.join("Links"));
        // winget packages: Packages\Gyan.FFmpeg_...\ffmpeg-<version>\bin
        for pkg in std::fs::read_dir(wg.join("Packages")).into_iter().flatten().flatten() {
            if !pkg.file_name().to_string_lossy().to_lowercase().contains("ffmpeg") { continue; }
            for sub in std::fs::read_dir(pkg.path()).into_iter().flatten().flatten() { v.push(sub.path().join("bin")); }
        }
    }
    if let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from) { v.push(home.join("scoop").join("shims")); }
    if let Some(pd) = std::env::var_os("ProgramData").map(PathBuf::from) { v.push(pd.join("chocolatey").join("bin")); }
    if let Some(pf) = std::env::var_os("ProgramFiles").map(PathBuf::from) { v.push(pf.join("ffmpeg").join("bin")); }
    v.push(PathBuf::from(r"C:\ffmpeg\bin"));
    v.extend(["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin", "/usr/bin"].map(PathBuf::from));
    v
}

/// The programs Raccord needs that cannot be run (not installed, or not found). `again`: search anew
/// (the user installed ffmpeg meanwhile) instead of giving the first search's answer.
pub fn missing_tools(again: bool) -> Vec<&'static str> {
    if !again { return FIRST_SEARCH.get_or_init(locate_tools).clone(); }
    let v = locate_tools();
    let _ = FIRST_SEARCH.set(v.clone());
    v
}

/// Takes the ffmpeg the installer put beside Raccord, else looks on the PATH, then in `tool_dirs` (a fresh
/// install is often not yet on this process's PATH); remembers the folder found for `command`.
fn locate_tools() -> Vec<&'static str> {
    let tools = ["ffmpeg", "ffprobe"];
    let runs = |p: PathBuf| quiet(Command::new(p)).arg("-version").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .status().is_ok_and(|s| s.success());
    let complete = |d: &PathBuf| tools.iter().all(|p| exe_in(d, p).is_file() && runs(exe_in(d, p)));
    // The copy installed with Raccord wins over whatever else the PC has: it is the version shipped with it.
    let bundled = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)).filter(|d| complete(d));
    if let Some(dir) = bundled {
        if let Ok(mut d) = TOOL_DIR.write() { *d = Some(dir); }
        return vec![];
    }
    let missing: Vec<&'static str> = tools.into_iter().filter(|p| !runs(PathBuf::from(p))).collect();
    let found = if missing.is_empty() { Some(None) } else { tool_dirs().into_iter().find(|d| complete(d)).map(Some) };
    match found {
        Some(dir) => {
            if let Ok(mut d) = TOOL_DIR.write() { *d = dir; }
            vec![]
        }
        None => missing,
    }
}

pub struct Frame { pub width: u32, pub height: u32, pub rgba: Vec<u8> }

/// %LOCALAPPDATA%\Montage\<sub> (created). Falls back to the system temp dir.
pub(crate) fn app_dir(sub: &str) -> PathBuf {
    let d = data_base().join("Raccord").join(sub);
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Formats seconds for ffmpeg arguments.
pub(crate) fn fs(v: f64) -> String {
    let v = if v.is_finite() { v } else { 0.0 };
    let s = format!("{:.6}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" { "0".into() } else { s.into() }
}

/// Kills (and reaps) a child process when dropped.
pub(crate) struct ChildGuard(pub(crate) Arc<Mutex<Option<Child>>>);
impl ChildGuard {
    pub(crate) fn new(c: Child) -> Self { Self(Arc::new(Mutex::new(Some(c)))) }
    /// No process yet (it is started later and stored in the slot).
    pub(crate) fn empty() -> Self { Self(Arc::new(Mutex::new(None))) }
    pub(crate) fn kill(&self) {
        if let Ok(mut g) = self.0.lock() {
            if let Some(mut c) = g.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }
}
impl Drop for ChildGuard {
    fn drop(&mut self) { self.kill(); }
}

fn spawn_err(e: std::io::Error, prog: &str) -> String {
    if e.kind() == std::io::ErrorKind::NotFound {
        format!("{prog} est introuvable. {INSTALL_HINT}.")
    } else {
        format!("Impossible de lancer {prog} : {e}")
    }
}

fn stderr_tail(b: &[u8]) -> String {
    let s = String::from_utf8_lossy(b);
    let lines: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(3)..].join(" | ")
}

const IMAGE_EXT: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "tif"];

/// Probe a file. Errors are French messages for the user.
/// Frame rate of an imported image sequence (Raccord's default project rate).
pub const SEQUENCE_FPS: u32 = 30;

/// A run of numbered pictures in a folder (render0001.png, render0002.png...): ffmpeg pattern, first number, count.
#[derive(Clone, Debug, PartialEq)]
pub struct Sequence { pub pattern: String, pub start: u64, pub count: usize }

/// The longest numbered image run of `dir`, when it has at least 8 pictures without a gap.
pub fn sequence_in(dir: &Path) -> Option<Sequence> {
    use std::collections::HashMap;
    // (prefix, digits, extension) -> numbers
    let mut runs: HashMap<(String, usize, String), Vec<u64>> = HashMap::new();
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        let (Some(stem), Some(ext)) = (p.file_stem().and_then(|s| s.to_str()), p.extension().and_then(|s| s.to_str())) else { continue };
        if !IMAGE_EXT.contains(&ext.to_ascii_lowercase().as_str()) || ext.eq_ignore_ascii_case("gif") { continue; }
        let digits = stem.chars().rev().take_while(char::is_ascii_digit).count();
        if digits == 0 { continue; }
        let (prefix, num) = stem.split_at(stem.len() - digits);
        if let Ok(n) = num.parse() { runs.entry((prefix.to_string(), digits, ext.to_string())).or_default().push(n); }
    }
    let ((prefix, digits, ext), mut nums) = runs.into_iter().max_by_key(|(_, v)| v.len())?;
    nums.sort_unstable();
    let start = nums[0];
    let count = nums.iter().enumerate().take_while(|(i, n)| **n == start + *i as u64).count();
    if count < 8 { return None; }
    // ffmpeg reads a literal % as %%.
    Some(Sequence { pattern: format!("{}%0{digits}d.{ext}", prefix.replace('%', "%%")), start, count })
}

/// Imports a folder of numbered pictures as one video clip: the pictures are joined into a high-quality
/// video in Raccord's folder (one picture per frame at SEQUENCE_FPS), which is then read like any video.
fn probe_sequence(dir: &Path, id: u64) -> Result<Media, String> {
    let s = sequence_in(dir).ok_or("Ce dossier ne contient pas de séquence d’images numérotées (au moins 8 images).")?;
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "séquence".into());
    let out = app_dir("sequences").join(format!("{name}-{}-{}.mp4", s.start, s.count));
    let status = command("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-framerate", &SEQUENCE_FPS.to_string(), "-start_number", &s.start.to_string(), "-i"])
        .arg(dir.join(&s.pattern))
        .args(["-frames:v", &s.count.to_string(), "-vf", "pad=ceil(iw/2)*2:ceil(ih/2)*2", "-c:v", "libx264", "-preset", "veryfast", "-crf", "12", "-pix_fmt", "yuv420p", "-movflags", "+faststart"])
        .arg(&out).stdin(Stdio::null()).status().map_err(|e| spawn_err(e, "ffmpeg"))?;
    if !status.success() { return Err("Lecture de la séquence d’images impossible.".into()); }
    let mut m = probe(&out, id)?;
    m.name = format!("{name} (séquence de {} images)", s.count);
    Ok(m)
}

pub fn probe(path: &Path, id: u64) -> Result<Media, String> {
    if path.is_dir() { return probe_sequence(path, id); }
    if !path.is_file() {
        return Err(format!("Fichier introuvable : {}", path.display()));
    }
    let out = command("ffprobe")
        .args(["-v", "error", "-print_format", "json", "-show_format", "-show_streams"])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| spawn_err(e, "ffprobe"))?;
    if !out.status.success() {
        return Err("Fichier non reconnu comme média.".into());
    }
    let info: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|_| "Fichier non reconnu comme média.".to_string())?;
    let empty = vec![];
    let streams = info["streams"].as_array().unwrap_or(&empty);
    let v = streams.iter().find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"].as_i64().unwrap_or(0) == 0);
    let a = streams.iter().find(|s| s["codec_type"] == "audio");
    if v.is_none() && a.is_none() {
        return Err("Fichier non reconnu comme média.".into());
    }
    let num = |x: &serde_json::Value| -> f64 {
        x.as_f64().or_else(|| x.as_str().and_then(|s| s.parse().ok())).unwrap_or(0.0)
    };
    let fmt = info["format"]["format_name"].as_str().unwrap_or("");
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let fdur = num(&info["format"]["duration"]);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut m = Media { id, name, path: path.to_path_buf(), kind: MediaType::Audio, duration: 0.0, width: 0, height: 0, has_audio: a.is_some() };
    if let Some(v) = v {
        let mut w = v["width"].as_u64().unwrap_or(0) as u32;
        let mut h = v["height"].as_u64().unwrap_or(0) as u32;
        let looks_image = IMAGE_EXT.contains(&ext.as_str())
            || ["image2", "png_pipe", "jpeg_pipe", "webp_pipe", "bmp_pipe", "gif"].iter().any(|k| fmt.contains(k));
        let animated_gif = fmt.contains("gif") && fdur > 0.5 && num(&v["nb_frames"]) > 1.0;
        if a.is_none() && looks_image && !animated_gif {
            m.kind = MediaType::Image;
            m.width = w;
            m.height = h;
            m.has_audio = false;
            return Ok(m);
        }
        let mut rot = num(&v["tags"]["rotate"]);
        if rot == 0.0 {
            if let Some(sd) = v["side_data_list"].as_array() {
                if let Some(r) = sd.iter().find(|s| !s["rotation"].is_null()) { rot = num(&r["rotation"]); }
            }
        }
        if (rot.abs() as i64) % 180 == 90 { std::mem::swap(&mut w, &mut h); }
        m.kind = MediaType::Video;
        m.width = w;
        m.height = h;
        m.duration = if fdur > 0.0 { fdur } else { num(&v["duration"]).max(a.map(|a| num(&a["duration"])).unwrap_or(0.0)) };
    } else {
        m.duration = if fdur > 0.0 { fdur } else { num(&a.unwrap()["duration"]) };
    }
    if !(m.duration > 0.0) {
        return Err("Durée du média inconnue.".into());
    }
    Ok(m)
}

/// Output size fitting `w x h` in `max_w x max_h`, aspect kept (never 0).
fn fit(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let (w, h) = (w.max(1) as f64, h.max(1) as f64);
    let k = (max_w.max(1) as f64 / w).min(max_h.max(1) as f64 / h);
    (((w * k).round() as u32).max(1), ((h * k).round() as u32).max(1))
}

/// Effect filters followed by a comma; images keep their alpha (see export::alpha_safe).
fn user_vf(media: &Media, vf: &str) -> String {
    let vf = vf.trim().trim_matches(',');
    if vf.is_empty() { String::new() }
    else if media.kind == MediaType::Image || crate::export::needs_alpha(vf) { format!("{},", crate::export::alpha_safe(vf, "fx", media.kind == MediaType::Image)) }
    else { format!("{vf},") }
}

/// Blocking: one frame at source time `t`, scaled to fit in max_w x max_h (aspect kept). Works for images too.
/// `vf`: extra ffmpeg video filters (from export::clip_filters) applied to the scaled frame, before the
/// final format; "" = none. Build it with `px_scale` = decoded clip width / clip width in project px at
/// max(scale, end_scale), so blur matches export.
pub fn frame_at(media: &Media, t: f64, max_w: u32, max_h: u32, vf: &str) -> Result<Frame, String> {
    if media.kind == MediaType::Audio {
        return Err("Ce média n'a pas d'image.".into());
    }
    let (w, h) = fit(media.width, media.height, max_w, max_h);
    let grab = |t: f64| -> Result<Vec<u8>, String> {
        let mut c = command("ffmpeg");
        c.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
        if media.kind == MediaType::Video && t > 0.0 { c.args(["-ss", &fs(t)]); }
        c.arg("-i").arg(&media.path);
        c.args(["-frames:v", "1", "-an", "-sn", "-vf", &format!("scale={w}:{h}:flags=bilinear,{}format=rgba", user_vf(media, vf)), "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"]);
        let out = c.stdin(Stdio::null()).output().map_err(|e| spawn_err(e, "ffmpeg"))?;
        if !out.status.success() {
            return Err(format!("Impossible de lire l'image : {}", stderr_tail(&out.stderr)));
        }
        Ok(out.stdout)
    };
    let need = (w * h * 4) as usize;
    let t = if media.kind == MediaType::Image { 0.0 } else { t.clamp(0.0, (media.duration - 0.04).max(0.0)) };
    let mut data = grab(t)?;
    // Seeking very near the end can yield no frame: back off.
    let mut back = 0.25;
    while data.len() < need && media.kind == MediaType::Video && back < 4.0 {
        data = grab((t - back).max(0.0))?;
        back *= 2.0;
    }
    if data.len() < need {
        return Err("Aucune image à cet instant.".into());
    }
    data.truncate(need);
    Ok(Frame { width: w, height: h, rgba: data })
}

/// Sequential decoder for playback. Output frames are at `fps` per TIMELINE second for a clip played at `speed`.
pub struct VideoStream {
    rx: Receiver<Frame>,
    child: ChildGuard,
}
impl VideoStream {
    pub fn open(media: &Media, start_source: f64, speed: f64, fps: u32, max_w: u32, max_h: u32, vf: &str) -> Result<Self, String> {
        if media.kind == MediaType::Audio {
            return Err("Ce média n'a pas d'image.".into());
        }
        let (w, h) = fit(media.width, media.height, max_w, max_h);
        let fps = fps.clamp(1, 240);
        let speed = if speed.is_finite() { speed.clamp(0.25, 4.0) } else { 1.0 };
        let mut c = command("ffmpeg");
        c.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
        if media.kind == MediaType::Image {
            c.args(["-loop", "1", "-framerate", &fps.to_string()]);
        } else if start_source > 0.0 {
            c.args(["-ss", &fs(start_source)]);
        }
        c.arg("-i").arg(&media.path);
        let vf = if media.kind == MediaType::Image {
            format!("scale={w}:{h}:flags=bilinear,{}format=rgba", user_vf(media, vf))
        } else {
            format!("setpts=(PTS-STARTPTS)/{},fps={fps},scale={w}:{h}:flags=bilinear,{}format=rgba", fs(speed), user_vf(media, vf))
        };
        c.args(["-an", "-sn", "-vf", &vf, "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"]);
        let mut child = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| spawn_err(e, "ffmpeg"))?;
        let mut stdout = child.stdout.take().unwrap();
        let (tx, rx): (SyncSender<Frame>, Receiver<Frame>) = sync_channel(3);
        let size = (w * h * 4) as usize;
        std::thread::Builder::new().name("video-stream".into()).spawn(move || {
            loop {
                let mut buf = vec![0u8; size];
                if stdout.read_exact(&mut buf).is_err() { break; }
                if tx.send(Frame { width: w, height: h, rgba: buf }).is_err() { break; }
            }
        }).map_err(|e| format!("Impossible de lancer le décodage : {e}"))?;
        Ok(Self { rx, child: ChildGuard::new(child) })
    }
    /// Non-blocking: next decoded frame if one is ready. Dropping the stream kills ffmpeg.
    pub fn try_next(&mut self) -> Option<Frame> {
        match self.rx.try_recv() {
            Ok(f) => Some(f),
            Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => None,
        }
    }
}
impl Drop for VideoStream {
    fn drop(&mut self) {
        // Killing first closes the pipe, so the reader thread exits even if blocked.
        self.child.kill();
    }
}

/// Blocking: waveform picture of the whole file (white on transparent).
pub fn waveform(media: &Media, w: u32, h: u32) -> Result<Frame, String> {
    if !media.has_audio {
        return Err("Ce média n'a pas de son.".into());
    }
    let (w, h) = (w.max(2), h.max(2));
    let out = command("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
        .arg(&media.path)
        // Peaks on a square-root scale: quiet speech stays readable next to loud music.
        .args(["-filter_complex", &format!("[0:a:0]aformat=channel_layouts=mono,showwavespic=s={w}x{h}:colors=white:split_channels=0:scale=sqrt:filter=peak,format=rgba[o]"),
            "-map", "[o]", "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| spawn_err(e, "ffmpeg"))?;
    let need = (w * h * 4) as usize;
    if !out.status.success() || out.stdout.len() < need {
        return Err(format!("Impossible de générer la forme d'onde : {}", stderr_tail(&out.stderr)));
    }
    let mut rgba = out.stdout;
    rgba.truncate(need);
    Ok(Frame { width: w, height: h, rgba })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn finds_numbered_sequences() {
        let d = std::env::temp_dir().join(format!("raccord_seq_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for n in 1..=12 { std::fs::write(d.join(format!("img{n:04}.png")), b"").unwrap(); }
        std::fs::write(d.join("notes.txt"), b"").unwrap();
        std::fs::write(d.join("img0014.png"), b"").unwrap();
        assert_eq!(sequence_in(&d), Some(Sequence { pattern: "img%04d.png".into(), start: 1, count: 12 }));
        std::fs::remove_file(d.join("img0005.png")).unwrap();
        assert_eq!(sequence_in(&d), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn tools_found() {
        // ffmpeg is on the PATH of the test machine: nothing is missing, no folder is needed.
        assert!(missing_tools(false).is_empty() && missing_tools(true).is_empty());
        assert!(TOOL_DIR.read().unwrap().is_none());
        assert!(command("ffprobe").arg("-version").stdout(Stdio::null()).status().unwrap().success());
        let exe_dir = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
        let dirs = tool_dirs();
        assert!(dirs.contains(&exe_dir) && dirs.contains(&PathBuf::from(r"C:\ffmpeg\bin")));
        assert_eq!(exe_in(Path::new(r"C:\a\bin"), "ffmpeg"), PathBuf::from(format!(r"C:\a\bin\ffmpeg{}", std::env::consts::EXE_SUFFIX)));
    }

    /// Generates test media once; returns (video+audio, video only, png, audio).
    pub(crate) fn fixtures() -> (PathBuf, PathBuf, PathBuf, PathBuf) {
        static ONCE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        let dir = ONCE.get_or_init(|| {
            let d = app_dir("tests").join("dossier é accentué");
            std::fs::create_dir_all(&d).unwrap();
            let make = |args: &[&str], name: &str| {
                let p = d.join(name);
                if !p.exists() {
                    let tmp = d.join(format!("tmp_{name}"));
                    let st = command("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-y"]).args(args).arg(&tmp).status().unwrap();
                    assert!(st.success(), "génération {name}");
                    std::fs::rename(&tmp, &p).unwrap();
                }
            };
            make(&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=25:d=6", "-f", "lavfi", "-i", "sine=f=440:r=48000:d=6",
                "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"], "vidéo son.mp4");
            make(&["-f", "lavfi", "-i", "smptebars=s=320x240:r=30:d=5", "-c:v", "libx264", "-pix_fmt", "yuv420p"], "muet.mp4");
            make(&["-f", "lavfi", "-i", "color=c=red:s=200x100,format=rgba", "-frames:v", "1"], "image rouge.png");
            make(&["-f", "lavfi", "-i", "sine=f=220:r=44100:d=4", "-c:a", "libmp3lame"], "son.mp3");
            d
        });
        (dir.join("vidéo son.mp4"), dir.join("muet.mp4"), dir.join("image rouge.png"), dir.join("son.mp3"))
    }

    #[test]
    fn probe_kinds() {
        let (va, v, png, a) = fixtures();
        let m = probe(&va, 1).unwrap();
        assert_eq!((m.kind, m.width, m.height, m.has_audio), (MediaType::Video, 640, 360, true));
        assert!((m.duration - 6.0).abs() < 0.1, "{}", m.duration);
        let m = probe(&v, 2).unwrap();
        assert_eq!((m.kind, m.has_audio), (MediaType::Video, false));
        let m = probe(&png, 3).unwrap();
        assert_eq!((m.kind, m.width, m.height, m.duration), (MediaType::Image, 200, 100, 0.0));
        let m = probe(&a, 4).unwrap();
        assert_eq!((m.kind, m.has_audio), (MediaType::Audio, true));
        assert!(probe(Path::new("C:/nexiste/pas.mp4"), 5).is_err());
    }

    #[test]
    fn frames() {
        let (va, _, png, _) = fixtures();
        let m = probe(&va, 1).unwrap();
        let f = frame_at(&m, 2.0, 320, 320, "").unwrap();
        assert_eq!((f.width, f.height, f.rgba.len()), (320, 180, 320 * 180 * 4));
        let f = frame_at(&m, 100.0, 160, 90, "").unwrap(); // past end: clamped
        assert_eq!(f.rgba.len(), 160 * 90 * 4);
        let p = probe(&png, 2).unwrap();
        let f = frame_at(&p, 0.0, 100, 100, "").unwrap();
        assert_eq!((f.width, f.height), (100, 50));
        assert!(f.rgba[0] > 200 && f.rgba[1] < 50 && f.rgba[3] == 255);
    }

    #[test]
    fn stream_and_drop() {
        let (va, _, png, _) = fixtures();
        let m = probe(&va, 1).unwrap();
        let mut s = VideoStream::open(&m, 1.0, 2.0, 30, 160, 90, "").unwrap();
        let t0 = std::time::Instant::now();
        let mut n = 0;
        while t0.elapsed().as_secs() < 20 {
            match s.try_next() { Some(f) => { assert_eq!(f.rgba.len(), 160 * 90 * 4); n += 1; } None => std::thread::sleep(std::time::Duration::from_millis(5)) }
            if n >= 200 { break; }
        }
        // 5 s of source at speed 2 = 2.5 s of timeline at 30 fps = ~75 frames.
        assert!((70..=80).contains(&n), "{n} images");
        // Dropping a back-pressured stream must not hang.
        let s = VideoStream::open(&m, 0.0, 0.25, 30, 160, 90, "").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(500));
        let t = std::time::Instant::now();
        drop(s);
        assert!(t.elapsed().as_secs() < 3);
        let p = probe(&png, 2).unwrap();
        let mut s = VideoStream::open(&p, 0.0, 1.0, 30, 64, 64, "").unwrap();
        let t0 = std::time::Instant::now();
        while s.try_next().is_none() { assert!(t0.elapsed().as_secs() < 10); std::thread::sleep(std::time::Duration::from_millis(5)); }
    }

    #[test]
    fn wave() {
        let (va, v, _, _) = fixtures();
        let m = probe(&va, 1).unwrap();
        let f = waveform(&m, 400, 60).unwrap();
        assert_eq!(f.rgba.len(), 400 * 60 * 4);
        assert!(f.rgba.chunks(4).any(|p| p[3] > 0 && p[0] > 200));
        assert!(f.rgba.chunks(4).any(|p| p[3] == 0));
        // A -18 dB peak still fills a good part of the height (square-root scale).
        let tallest = (0..400).map(|x| (0..60).filter(|y| f.rgba[(y * 400 + x) * 4 + 3] > 0).count()).max().unwrap();
        assert!(tallest >= 18, "{tallest}");
        assert!(waveform(&probe(&v, 2).unwrap(), 400, 60).is_err());
    }
}
