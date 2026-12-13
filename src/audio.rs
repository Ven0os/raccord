//! Timeline audio playback (ffmpeg mix piped into the sound card).
use crate::media::{ChildGuard, command};
use crate::model::Project;
use rodio::{ChannelCount, Sample, SampleRate, Source};
use std::collections::HashMap;
use std::io::Read;
use std::num::NonZero;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel, sync_channel};
use std::sync::Arc;
use std::time::Duration;

const RATE: u32 = 48_000;
/// Frames per level-meter reading (about 21 ms).
const METER_BLOCK: u32 = 1024;

struct Shared {
    /// Stereo frames handed to the device.
    frames: AtomicU64,
    started: AtomicBool,
    stop: AtomicBool,
    /// Peak of the last block of frames played, left and right (f32 bits).
    level: [AtomicU32; 2],
}

/// Feeds the ffmpeg PCM to rodio. Plays silence (not counted) on underrun,
/// and counted silence after the end so the clock keeps running.
struct PipeSource {
    rx: Option<Receiver<Vec<f32>>>,
    buf: Vec<f32>,
    pos: usize,
    odd: bool,
    shared: Arc<Shared>,
    peak: [f32; 2],
    block: u32,
}
impl PipeSource {
    /// Hands out one sample: keeps frames aligned, advances the clock on `counted` frames, feeds the meter.
    fn emit(&mut self, s: f32, counted: bool) -> Sample {
        let ch = self.odd as usize;
        self.odd = !self.odd;
        if s.is_finite() { self.peak[ch] = self.peak[ch].max(s.abs()); }
        if !self.odd {
            if counted {
                self.shared.frames.fetch_add(1, Ordering::Relaxed);
                self.shared.started.store(true, Ordering::Relaxed);
            }
            self.block += 1;
            if self.block >= METER_BLOCK {
                for (l, p) in self.shared.level.iter().zip(self.peak) { l.store(p.to_bits(), Ordering::Relaxed); }
                self.peak = [0.0; 2];
                self.block = 0;
            }
        }
        s
    }
}
impl Iterator for PipeSource {
    type Item = Sample;
    fn next(&mut self) -> Option<Sample> {
        if self.shared.stop.load(Ordering::Relaxed) { return None; }
        if self.pos >= self.buf.len() {
            match self.rx.as_ref().map(|r| r.try_recv()) {
                Some(Ok(b)) => { self.buf = b; self.pos = 0; }
                // Underrun: keep frames aligned, do not advance the clock.
                Some(Err(TryRecvError::Empty)) => return Some(self.emit(0.0, false)),
                Some(Err(TryRecvError::Disconnected)) | None => {
                    self.rx = None;
                    self.shared.started.store(true, Ordering::Relaxed);
                    return Some(self.emit(0.0, true));
                }
            }
        }
        let s = self.buf.get(self.pos).copied().unwrap_or(0.0);
        self.pos += 1;
        Some(self.emit(s, true))
    }
}
impl Source for PipeSource {
    fn current_span_len(&self) -> Option<usize> { None }
    fn channels(&self) -> ChannelCount { NonZero::new(2).unwrap() }
    fn sample_rate(&self) -> SampleRate { NonZero::new(RATE).unwrap() }
    fn total_duration(&self) -> Option<Duration> { None }
}

pub struct AudioPlayer {
    shared: Arc<Shared>,
    no_device: Arc<AtomicBool>,
    child: Option<ChildGuard>,
    _stop_tx: Sender<()>,
}
impl AudioPlayer {
    /// Start playing the timeline mix from time `from`. Never blocks the UI thread.
    pub fn start(project: &Project, from: f64) -> Result<Self, String> {
        let shared = Arc::new(Shared { frames: AtomicU64::new(0), started: AtomicBool::new(false), stop: AtomicBool::new(false), level: [AtomicU32::new(0), AtomicU32::new(0)] });
        let no_device = Arc::new(AtomicBool::new(false));
        let (pcm_tx, pcm_rx) = sync_channel::<Vec<f32>>(8);
        let mut child = None;
        let has_audio = project.tracks.iter().flat_map(|t| &t.clips).any(|c| c.media_id.is_some());
        match if has_audio { crate::export::build_graph(project, &HashMap::new(), from, false).ok() } else { None } {
            Some(g) => {
                let mut cmd = command("ffmpeg");
                cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"]).args(&g.args)
                    .args(["-filter_complex", &g.filters.join(";"), "-map", "[aout]", "-f", "f32le", "-ac", "2", "-ar", "48000", "pipe:1"])
                    .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
                let mut c = cmd.spawn().map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { crate::i18n::t("ffmpeg est introuvable. Installez ffmpeg et ajoutez-le au PATH.", "ffmpeg not found. Install ffmpeg and add it to the PATH.").to_string() } else { if crate::i18n::english() { format!("Cannot start ffmpeg: {e}") } else { format!("Impossible de lancer ffmpeg : {e}") } })?;
                let mut out = c.stdout.take().unwrap();
                child = Some(ChildGuard::new(c));
                std::thread::Builder::new().name("audio-pipe".into()).spawn(move || {
                    // ~43 ms per chunk.
                    let mut raw = vec![0u8; 2048 * 2 * 4];
                    let mut fill = 0;
                    loop {
                        let n = match out.read(&mut raw[fill..]) { Ok(0) | Err(_) => 0, Ok(n) => n };
                        if n == 0 { break; }
                        fill += n;
                        if fill == raw.len() {
                            let v = raw.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
                            if pcm_tx.send(v).is_err() { return; }
                            fill = 0;
                        }
                    }
                    let whole = fill / 8 * 8;
                    if whole > 0 {
                        let _ = pcm_tx.send(raw[..whole].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect());
                    }
                }).map_err(|e| if crate::i18n::english() { format!("Cannot start audio playback: {e}") } else { format!("Impossible de lancer la lecture audio : {e}") })?;
            }
            None => drop(pcm_tx), // Silent timeline: the source plays counted silence.
        }
        let (stop_tx, stop_rx) = channel::<()>();
        let src = PipeSource { rx: Some(pcm_rx), buf: vec![], pos: 0, odd: false, shared: shared.clone(), peak: [0.0; 2], block: 0 };
        let nd = no_device.clone();
        std::thread::Builder::new().name("audio-out".into()).spawn(move || {
            match rodio::DeviceSinkBuilder::open_default_sink() {
                Ok(mut sink) => {
                    sink.log_on_drop(false);
                    sink.mixer().add(src);
                    // Keep the device open until the player is dropped.
                    let _ = stop_rx.recv();
                }
                Err(_) => nd.store(true, Ordering::Relaxed),
            }
        }).map_err(|e| if crate::i18n::english() { format!("Cannot start audio playback: {e}") } else { format!("Impossible de lancer la lecture audio : {e}") })?;
        Ok(Self { shared, no_device, child, _stop_tx: stop_tx })
    }
    /// Seconds of audio actually played since start; None until sound has begun (or if there is no device).
    pub fn position(&self) -> Option<f64> {
        if self.no_device.load(Ordering::Relaxed) || !self.shared.started.load(Ordering::Relaxed) { return None; }
        Some(self.shared.frames.load(Ordering::Relaxed) as f64 / RATE as f64)
    }
    /// Peak level (0..1) of the sound just played, left and right.
    pub fn levels(&self) -> [f32; 2] {
        self.shared.level.each_ref().map(|l| f32::from_bits(l.load(Ordering::Relaxed)))
    }
}

/// Position (0..1) of a peak level on a meter scale from -48 dB to 0 dB.
pub fn meter_pos(peak: f32) -> f32 {
    if !(peak > 0.0) { return 0.0; }
    ((20.0 * peak.log10() + 48.0) / 48.0).clamp(0.0, 1.0)
}
// Dropping AudioPlayer stops the sound and kills ffmpeg.
impl Drop for AudioPlayer {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(c) = &self.child { c.kill(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;

    fn wait_pos(p: &AudioPlayer, min: f64) -> Option<f64> {
        let t0 = std::time::Instant::now();
        while t0.elapsed().as_secs() < 8 {
            if p.no_device.load(Ordering::Relaxed) { return None; }
            if let Some(x) = p.position() { if x >= min { return Some(x); } }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("la position n'avance pas");
    }

    #[test]
    fn plays_and_advances() {
        let (va, ..) = crate::media::tests::fixtures();
        let m = crate::media::probe(&va, 7).unwrap();
        let mut p = Project::default();
        p.media.push(m);
        p.tracks[1].clips.push(Clip { id: 1, media_id: Some(7), start: 0.5, input: 0.0, out: 6.0, volume: 1.0, fade_in: 1.0, fade_out: 1.0, speed: 2.0,
            scale: 1.0, x: 0.0, y: 0.0, opacity: 1.0, title: None, ..Default::default() });
        let pl = AudioPlayer::start(&p, 1.2).unwrap();
        if let Some(x) = wait_pos(&pl, 0.5) { assert!(x < 3.0); }
        let t = std::time::Instant::now();
        drop(pl);
        assert!(t.elapsed().as_secs() < 2);
        // Empty timeline and past the end still run the clock.
        for (proj, from) in [(Project::default(), 0.0), (p.clone(), 100.0)] {
            let pl = AudioPlayer::start(&proj, from).unwrap();
            wait_pos(&pl, 0.3);
        }
    }

    #[test]
    fn level_meter() {
        let shared = Arc::new(Shared { frames: AtomicU64::new(0), started: AtomicBool::new(false), stop: AtomicBool::new(false), level: [AtomicU32::new(0), AtomicU32::new(0)] });
        let (tx, rx) = sync_channel::<Vec<f32>>(4);
        // One block: left 0.5, right -0.25 (one louder frame in the middle).
        let mut v: Vec<f32> = (0..METER_BLOCK).flat_map(|_| [0.5f32, -0.25]).collect();
        v[1000] = 0.8;
        tx.send(v).unwrap();
        drop(tx);
        let mut src = PipeSource { rx: Some(rx), buf: vec![], pos: 0, odd: false, shared: shared.clone(), peak: [0.0; 2], block: 0 };
        for _ in 0..METER_BLOCK * 2 { src.next(); }
        let lv = shared.level.each_ref().map(|l| f32::from_bits(l.load(Ordering::Relaxed)));
        assert_eq!(lv, [0.8, 0.25]);
        assert_eq!(shared.frames.load(Ordering::Relaxed), METER_BLOCK as u64);
        // After the end: counted silence, and the meter falls to zero.
        for _ in 0..METER_BLOCK * 2 { src.next(); }
        assert_eq!(shared.level[0].load(Ordering::Relaxed), 0);
        assert_eq!(shared.frames.load(Ordering::Relaxed), 2 * METER_BLOCK as u64);
        // Scale: 0 dB full, -24 dB half way, silence empty.
        assert_eq!(meter_pos(1.0), 1.0);
        assert!((meter_pos(10f32.powf(-24.0 / 20.0)) - 0.5).abs() < 1e-4);
        assert_eq!(meter_pos(0.0), 0.0);
        assert_eq!(meter_pos(f32::NAN), 0.0);
    }

    #[test]
    fn bass_and_treble() {
        let (va, ..) = crate::media::tests::fixtures();
        let m = crate::media::probe(&va, 7).unwrap();
        let mut p = Project::default();
        p.media.push(m);
        p.tracks[2].clips.push(Clip { id: 1, media_id: Some(7), out: 2.0, bass: 6.0, treble: -40.0, ..Default::default() });
        let g = crate::export::build_graph(&p, &HashMap::new(), 0.0, false).unwrap();
        let graph = g.filters.join(";");
        // The gain is clamped to -12 dB.
        assert!(graph.contains("bass=g=6") && graph.contains("treble=g=-12"), "{graph}");
        let out = command("ffmpeg").args(["-hide_banner", "-loglevel", "error"]).args(&g.args)
            .args(["-filter_complex", &graph, "-map", "[aout]", "-f", "f32le", "-ac", "2", "-ar", "48000", "pipe:1"]).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert!((out.stdout.len() as f64 / 8.0 / 48000.0 - 2.0).abs() < 0.05);
        // Neutral tone: no filter.
        p.tracks[2].clips[0].bass = 0.0;
        p.tracks[2].clips[0].treble = 0.0;
        let g = crate::export::build_graph(&p, &HashMap::new(), 0.0, false).unwrap();
        assert!(!g.filters.join(";").contains("bass="));
    }

    #[test]
    fn audio_graph_runs() {
        // The mix from a mid-clip offset must decode to exactly end - from seconds.
        let (va, ..) = crate::media::tests::fixtures();
        let m = crate::media::probe(&va, 7).unwrap();
        let mut p = Project::default();
        p.media.push(m);
        p.tracks[2].clips.push(Clip { id: 1, media_id: Some(7), start: 1.0, input: 1.0, out: 5.0, volume: 0.5, fade_in: 0.5, fade_out: 2.0, speed: 0.25,
            scale: 1.0, x: 0.0, y: 0.0, opacity: 1.0, title: None, ..Default::default() });
        let g = crate::export::build_graph(&p, &HashMap::new(), 10.0, false).unwrap();
        let out = command("ffmpeg").args(["-hide_banner", "-loglevel", "error"]).args(&g.args)
            .args(["-filter_complex", &g.filters.join(";"), "-map", "[aout]", "-f", "f32le", "-ac", "2", "-ar", "48000", "pipe:1"]).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let secs = out.stdout.len() as f64 / 8.0 / 48000.0;
        assert!((secs - 7.0).abs() < 0.05, "{secs}");
        let s: Vec<f32> = out.stdout.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        let rms = |a: usize, b: usize| (s[a * 9600..b * 9600].iter().map(|x| x * x).sum::<f32>() / ((b - a) * 9600) as f32).sqrt();
        // Tenths of a second: steady part (t=10.5..11 -> local 0..1) louder than the fading tail.
        assert!(rms(0, 10) > 0.02 && rms(65, 70) < rms(0, 10) * 0.5, "{} {}", rms(0, 10), rms(65, 70));
    }

    #[test]
    fn audio_from_inside_transition() {
        // A -> B cross-fade on V1 (window 1.5..2.5), playback starting at the cut, plus a denoised clip.
        let (va, ..) = crate::media::tests::fixtures();
        let m = crate::media::probe(&va, 7).unwrap();
        let mut p = Project::default();
        p.media.push(m);
        let mut a = Clip { id: 1, media_id: Some(7), start: 0.0, input: 0.0, out: 2.0, ..Default::default() };
        a.transition = Some(Transition { kind: TransitionKind::Fade, duration: 1.0 });
        let mut b = Clip { id: 2, media_id: Some(7), start: 2.0, input: 0.2, out: 3.2, ..Default::default() };
        b.denoise = true;
        p.tracks[1].clips = vec![a, b];
        assert_eq!(p.transitions().len(), 1);
        for from in [0.0, 1.7, 2.0, 2.4] {
            let g = crate::export::build_graph(&p, &HashMap::new(), from, false).unwrap();
            let out = command("ffmpeg").args(["-hide_banner", "-loglevel", "error"]).args(&g.args)
                .args(["-filter_complex", &g.filters.join(";"), "-map", "[aout]", "-f", "f32le", "-ac", "2", "-ar", "48000", "pipe:1"]).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            let secs = out.stdout.len() as f64 / 8.0 / 48000.0;
            assert!((secs - (5.0 - from)).abs() < 0.05, "{from}: {secs}");
            let s: Vec<f32> = out.stdout.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
            // Sound all through (A fading out + B fading in overlap): no silent tenth of a second.
            for k in 0..((secs * 10.0) as usize - 1) {
                let r = (s[k * 9600..(k + 1) * 9600].iter().map(|x| x * x).sum::<f32>() / 9600.0).sqrt();
                assert!(r > 0.03, "{from}: silence à {k} ({r})");
            }
        }
    }
}
