//! Long jobs started from the interface (stabilization, proxies, object tracking, speech
//! recognition), voice-over recording, keyframe editing and the selection of several clips.

use super::*;
use crate::inspector::Action;
use crate::model::{Pose, TrackKind};
use crate::subtitles::Cue;
use crate::media::command;

/// State of these features, kept in the app.
#[derive(Default)]
pub struct Extra {
    /// Window rectangle on the desktop in pixels (x, y, w, h), for the AI's window recording.
    pub win: Option<(i32, i32, u32, u32)>,
    /// Every selected clip when there are several (the inspector shows `selected`, the last one).
    pub multi: Vec<u64>,
    /// Keyframed clip shown at the playhead: (clip, clip time, values written in its fields).
    pub key_shown: Option<(u64, f64, Pose)>,
    pub jobs: Vec<Job>,
    pub voice: Option<Voice>,
    /// Clip waiting for the user's OK to download the speech model.
    pub ask_model: Option<u64>,
    /// Several clips copied at once: (track, clip).
    pub group_clipboard: Vec<(usize, Clip)>,
}

/// A long job running on its own thread.
pub struct Job {
    pub label: String,
    pub progress: Arc<Mutex<f32>>,
    pub cancel: Arc<AtomicBool>,
    rx: Receiver<JobEnd>,
}

pub enum JobEnd {
    Stabilized(u64, Result<Media, String>),
    Proxy(String, Result<PathBuf, String>),
    Tracked(u64, Result<Vec<[f32; 3]>, String>),
    Speech(Result<Vec<Cue>, String>),
    Model(u64, Result<PathBuf, String>),
    Lut(u64, Option<PathBuf>),
}

/// Voice-over being recorded: where it goes on the timeline.
pub struct Voice { rec: Recorder, start: f64 }

impl App {
    fn start_job(&mut self, label: impl Into<String>, f: impl FnOnce(&AtomicBool, &dyn Fn(f32)) -> JobEnd + Send + 'static) {
        let (tx, rx) = channel();
        let progress = Arc::new(Mutex::new(0.0f32));
        let cancel = Arc::new(AtomicBool::new(false));
        let (p2, c2) = (progress.clone(), cancel.clone());
        std::thread::spawn(move || {
            let set = |v: f32| if let Ok(mut g) = p2.lock() { *g = v; };
            let _ = tx.send(f(&c2, &set));
        });
        self.x.jobs.push(Job { label: label.into(), progress, cancel, rx });
    }

    pub(super) fn inspector_action(&mut self, a: Action) {
        match a {
            Action::Seek(t) => { self.pause(); self.seek(t); }
            Action::Stabilize(id) => self.start_stabilize(id),
            Action::Proxy(mid) => self.start_proxy(mid),
            Action::TrackMask(id) => self.start_tracking(id),
            Action::AutoSubtitles(id) => self.start_subtitles(id, false),
            Action::PickLut(id) => self.start_job("", move |_, _| {
                let f = rfd::FileDialog::new().set_title(crate::i18n::t("Choisir un LUT", "Choose a LUT")).add_filter("LUT 3D", &["cube"]).pick_file();
                JobEnd::Lut(id, f)
            }),
        }
    }

    fn clip_media(&self, id: u64) -> Option<(Clip, Media)> {
        let (ti, ci) = find_clip(&self.project, id)?;
        let c = self.project.tracks[ti].clips[ci].clone();
        let m = c.media_id.and_then(|m| self.project.media(m)).cloned()?;
        Some((c, m))
    }

    pub(super) fn start_stabilize(&mut self, id: u64) {
        let Some((_, m)) = self.clip_media(id).filter(|(_, m)| m.kind == MediaType::Video) else { self.toasts.info(crate::i18n::t("Sélectionnez un clip vidéo.", "Select a video clip.")); return };
        self.toasts.info(crate::i18n::t("Stabilisation lancée : l’analyse lit toute la vidéo.", "Stabilization started: the analysis reads the whole video."));
        self.start_job(if crate::i18n::english() { format!("Stabilizing {}", m.name) } else { format!("Stabilisation de {}", m.name) }, move |cancel, _| {
            let r = guard(|| crate::media::stabilize(&m, 0.5, cancel).and_then(|p| media::probe(&p, 0)));
            JobEnd::Stabilized(id, r)
        });
    }

    pub(super) fn start_proxy(&mut self, mid: u64) {
        let Some(m) = self.project.media(mid).cloned().filter(|m| m.kind == MediaType::Video) else { return };
        if self.x.jobs.iter().any(|j| j.label.ends_with(&m.name) && j.label.starts_with("Proxy")) { return; }
        let name = m.name.clone();
        self.start_job(if crate::i18n::english() { format!("Proxy of {name}") } else { format!("Proxy de {name}") }, move |cancel, set| JobEnd::Proxy(name, guard(|| crate::media::make_proxy(&m, cancel, set))));
    }

    /// Object tracking: the mask's zone at the playhead is followed forwards and backwards through
    /// the clip, on small grey pictures (fast).
    pub(super) fn start_tracking(&mut self, id: u64) {
        let Some((c, m)) = self.clip_media(id).filter(|(_, m)| m.kind == MediaType::Video) else { self.toasts.info(crate::i18n::t("Le suivi marche sur un clip vidéo.", "Tracking works on a video clip.")); return };
        let Some(mask) = c.mask.clone() else { return };
        if c.reverse { self.toasts.info(crate::i18n::t("Le suivi ne marche pas sur un clip inversé.", "Tracking does not work on a reversed clip.")); return; }
        let tau0 = (self.time() - c.start).clamp(0.0, c.duration());
        let (cx, cy) = mask.centre(tau0);
        self.start_job(crate::i18n::t("Suivi de l’objet", "Tracking the object"), move |cancel, set| {
            let r = guard(|| -> Result<Vec<[f32; 3]>, String> {
                const F: f64 = 15.0;
                let (w, h) = (320usize, ((320.0 * m.height.max(1) as f64 / m.width.max(1) as f64 / 2.0).round() as usize * 2).max(2));
                let len = (c.out - c.input).min(600.0);
                let o = command("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-nostdin", "-ss", &format!("{:.3}", c.input), "-t", &format!("{len:.3}"), "-i"]).arg(&m.path)
                    .args(["-an", "-sn", "-vf", &format!("fps={F},scale={w}:{h}:flags=area,format=gray"), "-f", "rawvideo", "-pix_fmt", "gray", "pipe:1"])
                    .stdin(std::process::Stdio::null()).output().map_err(|e| e.to_string())?;
                let n = o.stdout.len() / (w * h);
                if n < 2 { return Err(crate::i18n::t("Vidéo illisible.", "Unreadable video.").into()); }
                let frame = |i: usize| crate::mask::Gray { w, h, px: o.stdout[i * w * h..(i + 1) * w * h].iter().map(|v| *v as f32).collect() };
                let tau_of = |i: usize| c.local_of_source(c.input + i as f64 / F);
                let src0 = c.source_time(c.start + tau0);
                let i0 = (((src0 - c.input) * F).round().max(0.0) as usize).min(n - 1);
                let mut out = vec![[tau_of(i0) as f32, cx, cy]];
                let total = (n - 1).max(1) as f32;
                let mut done = 0f32;
                for dir in [1isize, -1] {
                    let mut t = crate::mask::Tracker::new(&frame(i0), cx, cy, mask.w, mask.h);
                    let mut i = i0 as isize + dir;
                    while i >= 0 && (i as usize) < n {
                        if cancel.load(Ordering::Relaxed) { return Err(crate::i18n::t("Annulé.", "Cancelled.").into()); }
                        let (x, y) = t.step(&frame(i as usize));
                        out.push([tau_of(i as usize) as f32, x, y]);
                        done += 1.0;
                        set(done / total);
                        i += dir;
                    }
                }
                out.sort_by(|a, b| a[0].total_cmp(&b[0]));
                Ok(out)
            });
            JobEnd::Tracked(id, r)
        });
    }

    /// Automatic subtitles of a clip's speech; asks first to download the model when it is missing.
    pub(super) fn start_subtitles(&mut self, id: u64, confirmed: bool) {
        let Some((c, m)) = self.clip_media(id).filter(|(_, m)| m.has_audio || m.kind == MediaType::Audio) else { self.toasts.info(crate::i18n::t("Ce clip n’a pas de son.", "This clip has no sound.")); return };
        if !crate::media::whisper_model().is_file() {
            if !confirmed { self.x.ask_model = Some(id); return; }
            self.start_job(crate::i18n::t("Téléchargement du modèle de voix (148 Mo)", "Downloading the speech model (148 MB)"), move |cancel, _| JobEnd::Model(id, guard(|| crate::media::download_whisper_model(cancel))));
            return;
        }
        let lang = if crate::i18n::english() { "en" } else { "fr" };
        self.start_job(if crate::i18n::english() { format!("Subtitles of {}", m.name) } else { format!("Sous-titres de {}", m.name) }, move |cancel, set| {
            let r = guard(|| -> Result<Vec<Cue>, String> {
                let wav = std::env::temp_dir().join(format!("raccord_voix_{}_{id}.wav", std::process::id()));
                let st = command("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-ss", &format!("{:.3}", c.input), "-t", &format!("{:.3}", c.out - c.input), "-i"]).arg(&m.path)
                    .args(["-vn", "-ac", "1", "-ar", "16000"]).arg(&wav).stdin(std::process::Stdio::null()).status().map_err(|e| e.to_string())?;
                if !st.success() { return Err(crate::i18n::t("Son illisible.", "Unreadable sound.").into()); }
                set(0.1);
                let srt = crate::media::transcribe(&wav, lang, cancel);
                let _ = std::fs::remove_file(&wav);
                let cues = crate::subtitles::parse(&srt?);
                // Source time (from the clip's in point) to timeline time.
                Ok(cues.into_iter().map(|q| Cue { start: c.start + c.local_of_source(c.input + q.start), end: c.start + c.local_of_source(c.input + q.end).min(c.duration()), ..q }).collect())
            });
            JobEnd::Speech(r)
        });
    }

    pub(super) fn poll_jobs(&mut self, ctx: &Context) {
        if self.x.jobs.is_empty() { return; }
        let mut ends = vec![];
        self.x.jobs.retain(|j| match j.rx.try_recv() {
            Ok(e) => { ends.push(e); false }
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
            Err(_) => false,
        });
        for e in ends { self.job_end(e); }
        if !self.x.jobs.is_empty() { ctx.request_repaint_after(Duration::from_millis(200)); }
    }

    fn job_end(&mut self, e: JobEnd) {
        match e {
            JobEnd::Lut(id, Some(path)) => {
                if let Some((ti, ci)) = find_clip(&self.project, id) { self.project.tracks[ti].clips[ci].lut = Some(path); self.mark(); }
            }
            JobEnd::Lut(_, None) => {}
            JobEnd::Stabilized(id, r) => match r {
                Ok(mut m) => {
                    m.id = self.project.new_id();
                    let mid = m.id;
                    self.project.media.push(m);
                    if let Some((ti, ci)) = find_clip(&self.project, id) { self.project.tracks[ti].clips[ci].media_id = Some(mid); }
                    self.request_media_assets();
                    self.mark();
                    self.toasts.ok(crate::i18n::t("Image stabilisée : le clip lit maintenant la copie stabilisée (Ctrl+Z pour revenir).", "Picture stabilized: the clip now plays the stabilized copy (Ctrl+Z to go back)."));
                }
                Err(e) if crate::i18n::cancelled(&e) => {}
                Err(e) => self.toasts.error(e),
            },
            JobEnd::Proxy(name, r) => match r {
                Ok(_) => { self.preview.forget_failures(); self.toasts.ok(if crate::i18n::english() { format!("Proxy ready for {name}: the preview is smoother.") } else { format!("Proxy prêt pour {name} : l’aperçu est plus fluide.") }); }
                Err(e) if crate::i18n::cancelled(&e) => {}
                Err(e) => self.toasts.error(e),
            },
            JobEnd::Tracked(id, r) => match r {
                Ok(tr) => {
                    if let Some((ti, ci)) = find_clip(&self.project, id) {
                        if let Some(m) = &mut self.project.tracks[ti].clips[ci].mask { m.track = tr; self.mark(); self.toasts.ok(crate::i18n::t("Objet suivi : le masque le suit dans tout le clip.", "Object tracked: the mask follows it through the whole clip.")); }
                    }
                }
                Err(e) if crate::i18n::cancelled(&e) => {}
                Err(e) => self.toasts.error(e),
            },
            JobEnd::Model(id, r) => match r {
                Ok(_) => self.start_subtitles(id, true),
                Err(e) if crate::i18n::cancelled(&e) => {}
                Err(e) => self.toasts.error(e),
            },
            JobEnd::Speech(r) => match r {
                Ok(cues) if cues.is_empty() => self.toasts.info(crate::i18n::t("Aucune parole reconnue dans ce clip.", "No speech recognized in this clip.")),
                Ok(cues) => {
                    let (_, n) = add_subtitles(&mut self.project, &cues);
                    self.mark();
                    self.toasts.ok(if crate::i18n::english() { format!("{n} subtitle(s) created on the « Subtitles » track: check them.") } else { format!("{n} sous-titre(s) créés sur la piste « Sous-titres » : relisez-les.") });
                }
                Err(e) if crate::i18n::cancelled(&e) => {}
                Err(e) => self.toasts.error(e),
            },
        }
    }

    /// Running jobs, bottom left of the window, each with its bar and a cancel button.
    pub(super) fn jobs_panel(&mut self, ctx: &Context) {
        if self.x.jobs.iter().all(|j| j.label.is_empty()) { return; }
        egui::Area::new(Id::new("jobs_panel")).anchor(Align2::LEFT_BOTTOM, vec2(16.0, -16.0)).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::new().fill(theme::BG2).corner_radius(CornerRadius::same(10)).inner_margin(12).stroke(Stroke::new(1.0, theme::BORDER)).show(ui, |ui| {
                ui.set_width(300.0);
                let t = ui.input(|i| i.time) as f32;
                for j in &self.x.jobs {
                    if j.label.is_empty() { continue; }
                    ui.horizontal(|ui| {
                        ui.add(egui::Label::new(egui::RichText::new(&j.label).small()).truncate());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button(crate::i18n::t("Annuler", "Cancel")).clicked() { j.cancel.store(true, Ordering::Relaxed); }
                        });
                    });
                    let p = j.progress.lock().map(|g| *g).unwrap_or(0.0);
                    progress_bar(ui, if p > 0.0 { p } else { (t * 0.3).fract() }, t);
                    ui.add_space(4.0);
                }
            });
        });
    }

    /// Asks before downloading the speech model.
    pub(super) fn model_dialog(&mut self, ctx: &Context) {
        let Some(id) = self.x.ask_model else { return };
        let mut answer = None;
        egui::Modal::new(Id::new("model_modal")).frame(egui::Frame::new().fill(theme::BG2).corner_radius(CornerRadius::same(12)).inner_margin(20).stroke(Stroke::new(1.0, theme::BORDER))).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(egui::RichText::new(crate::i18n::t("Sous-titres automatiques", "Automatic subtitles")).font(theme::semibold(16.0)));
            ui.add_space(6.0);
            ui.label(crate::i18n::t("La reconnaissance de la voix a besoin d’un modèle (whisper « base », environ 148 Mo), téléchargé une seule fois depuis huggingface.co. La voix reste sur ce PC : rien n’est envoyé.", "Speech recognition needs a model (whisper « base », about 148 MB), downloaded only once from huggingface.co. The voice stays on this PC: nothing is sent."));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if theme::button(ui, Some(icon::IMPORT), crate::i18n::t("Télécharger et continuer", "Download and continue"), true, true).clicked() { answer = Some(true); }
                if theme::button(ui, None, crate::i18n::t("Annuler", "Cancel"), false, true).clicked() { answer = Some(false); }
            });
        });
        match answer {
            Some(true) => { self.x.ask_model = None; self.start_subtitles(id, true); }
            Some(false) => self.x.ask_model = None,
            None => {}
        }
    }

    /* ---- voice-over ---- */

    pub(super) fn voice_recording(&self) -> bool { self.x.voice.is_some() }

    /// Starts or stops the voice-over: the montage plays while the microphone records; at the stop
    /// the voice lands on a free audio track where the recording began.
    pub(super) fn toggle_voice(&mut self) {
        if let Some(v) = self.x.voice.take() {
            self.pause();
            let start = v.start;
            match v.rec.stop() {
                Ok(path) => match media::probe(&path, self.project.new_id()) {
                    Ok(mut m) => {
                        m.name = if crate::i18n::english() { format!("Voice-over {}", format_timecode(start, self.project.fps)) } else { format!("Voix off {}", format_timecode(start, self.project.fps)) };
                        let (id, dur) = (m.id, m.duration);
                        self.project.media.push(m);
                        let ti = (0..self.project.tracks.len())
                            .find(|&t| self.project.tracks[t].kind == TrackKind::Audio && !self.project.tracks[t].locked && (self.project.free_start(t, start, dur, None) - start).abs() < 1e-6)
                            .unwrap_or_else(|| { let t = add_track(&mut self.project, TrackKind::Audio); self.project.tracks[t].name = crate::i18n::t("Voix", "Voice").into(); t });
                        let cid = self.project.new_id();
                        self.project.tracks[ti].clips.push(Clip { id: cid, media_id: Some(id), start, out: dur, ..Default::default() });
                        timeline::sort_track(&mut self.project, ti);
                        self.selected = Some(cid);
                        self.request_media_assets();
                        self.mark();
                        self.toasts.ok(crate::i18n::t("Voix off ajoutée sur la timeline.", "Voice-over added to the timeline."));
                    }
                    Err(e) => self.toasts.error(e),
                },
                Err(e) => self.toasts.error(e),
            }
            return;
        }
        let mics = self.mics.get_or_insert_with(crate::recorder::list_microphones).clone();
        let mic = self.rec_opts.microphone.clone().filter(|m| mics.contains(m)).or_else(|| mics.first().cloned());
        let Some(mic) = mic else { self.toasts.error(crate::i18n::t("Aucun micro trouvé.", "No microphone found.")); return };
        let dir = crate::app::data_dir("voix");
        let out = dir.join(format!("voix_{}.m4a", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)));
        match Recorder::start_audio(&mic, &out) {
            Ok(rec) => {
                self.pause();
                let start = self.playhead;
                self.x.voice = Some(Voice { rec, start });
                self.start_play();
                self.toasts.info(if crate::i18n::english() { format!("Recording the voice ({mic}). Headphones keep the edit's sound out of the recording.") } else { format!("Enregistrement de la voix ({mic}). Un casque évite que le son du montage soit enregistré.") });
            }
            Err(e) => self.toasts.error(e),
        }
    }

    /* ---- keyframes ---- */

    /// Before the interface: a keyframed selected clip shows its values at the playhead in its
    /// fields, so the inspector and the preview edit them.
    pub(super) fn sync_keys(&mut self) {
        self.x.key_shown = None;
        let Some((ti, ci)) = self.selected.and_then(|id| find_clip(&self.project, id)) else { return };
        let c = &mut self.project.tracks[ti].clips[ci];
        if c.keys.is_empty() { return; }
        let tl = (self.playhead - c.start).clamp(0.0, c.duration());
        c.show_pose(tl);
        self.x.key_shown = Some((c.id, tl, c.base_pose()));
    }

    /// After the interface: a value changed on a keyframed clip makes (or updates) the keyframe at
    /// the playhead.
    pub(super) fn auto_key(&mut self) {
        let Some((id, tl, shown)) = self.x.key_shown else { return };
        let Some((ti, ci)) = find_clip(&self.project, id) else { return };
        let eps = 0.5 / self.project.fps.max(1) as f64;
        let c = &mut self.project.tracks[ti].clips[ci];
        if c.keys.is_empty() { return; }
        let now = c.base_pose();
        // Widgets round what they show (scale to 0,01, pixels, degrees): that is not an edit.
        if !now.near(&shown) {
            c.set_key(tl, now, eps);
            self.mark();
        }
    }

    /* ---- several clips ---- */

    pub(super) fn toggle_select(&mut self, id: u64) {
        if self.x.multi.is_empty() { if let Some(s) = self.selected { self.x.multi.push(s); } }
        if let Some(i) = self.x.multi.iter().position(|m| *m == id) {
            self.x.multi.remove(i);
            self.selected = self.x.multi.last().copied();
        } else {
            self.x.multi.push(id);
            self.selected = Some(id);
        }
        if self.x.multi.len() < 2 { self.x.multi.clear(); }
    }

    pub(super) fn select_many(&mut self, ids: Vec<u64>) {
        self.selected = ids.last().copied();
        self.x.multi = if ids.len() > 1 { ids } else { vec![] };
        if self.x.multi.len() > 1 { self.toasts.info(if crate::i18n::english() { format!("{} clips selected: move one to move the group.", self.x.multi.len()) } else { format!("{} clips sélectionnés : déplacez-en un pour déplacer le groupe.", self.x.multi.len()) }); }
    }

    pub(super) fn select_all(&mut self) {
        let ids: Vec<u64> = self.project.tracks.iter().filter(|t| !t.locked).flat_map(|t| t.clips.iter().map(|c| c.id)).collect();
        self.select_many(ids);
    }

    /// The inspector changed the shown clip from `old` to `new`: every other selected clip gets the
    /// same new values (only the fields that changed, never its place in time or its media).
    pub(super) fn propagate(&mut self, old: &Clip, new: &Clip) {
        if self.x.multi.len() < 2 { return; }
        let (Ok(serde_json::Value::Object(a)), Ok(serde_json::Value::Object(b))) = (serde_json::to_value(old), serde_json::to_value(new)) else { return };
        const KEEP: [&str; 9] = ["id", "start", "input", "out", "media_id", "title", "shape", "keys", "transition"];
        let changed: Vec<(&String, &serde_json::Value)> = b.iter().filter(|(k, v)| !KEEP.contains(&k.as_str()) && a.get(*k) != Some(*v)).collect();
        if changed.is_empty() { return; }
        for id in self.x.multi.clone() {
            if id == new.id { continue; }
            let Some((ti, ci)) = find_clip(&self.project, id) else { continue };
            if self.project.tracks[ti].locked { continue; }
            let Ok(serde_json::Value::Object(mut o)) = serde_json::to_value(&self.project.tracks[ti].clips[ci]) else { continue };
            for (k, v) in &changed { o.insert((*k).clone(), (*v).clone()); }
            if let Ok(c) = serde_json::from_value::<Clip>(serde_json::Value::Object(o)) {
                let c = { let mut c = c; crate::inspector::sanitize(&mut c, self.project.fps, None); c };
                self.project.tracks[ti].clips[ci] = c;
            }
        }
    }

    /// Deletes every selected clip (unlocked tracks).
    pub(super) fn delete_group(&mut self) {
        let ids = self.x.multi.clone();
        let mut n = 0;
        for id in ids {
            if let Some((ti, ci)) = find_clip(&self.project, id) {
                if self.project.tracks[ti].locked { continue; }
                self.project.tracks[ti].clips.remove(ci);
                n += 1;
            }
        }
        self.x.multi.clear();
        self.selected = None;
        if n > 0 { self.mark(); self.toasts.info(if crate::i18n::english() { format!("{n} clips deleted.") } else { format!("{n} clips supprimés.") }); }
    }

    pub(super) fn copy_group(&mut self) {
        self.x.group_clipboard = self.x.multi.iter().filter_map(|id| find_clip(&self.project, *id).map(|(t, i)| (t, self.project.tracks[t].clips[i].clone()))).collect();
        self.toasts.info(if crate::i18n::english() { format!("{} clips copied.", self.x.group_clipboard.len()) } else { format!("{} clips copiés.", self.x.group_clipboard.len()) });
    }

    /// Pastes the copied group at the playhead (same tracks, same gaps between the clips).
    pub(super) fn paste_group(&mut self) -> bool {
        if self.x.group_clipboard.is_empty() { return false; }
        let t0 = self.x.group_clipboard.iter().map(|(_, c)| c.start).fold(f64::INFINITY, f64::min);
        let at = self.time();
        let mut ids = vec![];
        for (ti, c) in self.x.group_clipboard.clone() {
            if ti >= self.project.tracks.len() || self.project.tracks[ti].locked { continue; }
            let mut c = c;
            c.id = self.project.new_id();
            c.transition = None;
            c.start = self.project.free_start(ti, at + (c.start - t0), c.duration(), None);
            ids.push(c.id);
            self.project.tracks[ti].clips.push(c);
            timeline::sort_track(&mut self.project, ti);
        }
        self.mark();
        self.select_many(ids);
        true
    }

    /// Vertical 1080 × 1920 project (TikTok, Reels, Shorts): every picture is enlarged to fill the
    /// new frame (they were fitted inside it).
    pub(super) fn to_vertical(&mut self) {
        let (ow, oh) = (self.project.width as f32, self.project.height as f32);
        let (nw, nh) = (1080.0f32, 1920.0f32);
        if (ow, oh) == (nw, nh) { self.toasts.info(crate::i18n::t("Le projet est déjà vertical.", "The project is already vertical.")); return; }
        let p = &mut self.project;
        let medias: HashMap<u64, (f32, f32)> = p.media.iter().map(|m| (m.id, (m.width.max(1) as f32, m.height.max(1) as f32))).collect();
        for t in &mut p.tracks {
            if t.kind != TrackKind::Video { continue; }
            for c in &mut t.clips {
                let Some(&(sw, sh)) = c.media_id.and_then(|id| medias.get(&id)) else { continue };
                // A picture that filled the old frame's height now fills the whole vertical frame.
                let fit_new = (nw / sw).min(nh / sh);
                let cover = (nw / sw).max(nh / sh);
                let k = cover / fit_new;
                c.scale *= k;
                c.x *= nw / ow;
                c.y *= nh / oh;
                if let Some(m) = &mut c.motion { m.end_scale *= k; m.end_x *= nw / ow; m.end_y *= nh / oh; }
                for key in &mut c.keys { key.scale *= k; key.x *= nw / ow; key.y *= nh / oh; }
            }
        }
        p.width = 1080;
        p.height = 1920;
        self.mark();
        self.toasts.ok(crate::i18n::t("Projet vertical 1080 × 1920 : les images remplissent le cadre. Recadrez avec Position X.", "Vertical 1080 × 1920 project: the pictures fill the frame. Reframe with Position X."));
    }
}
