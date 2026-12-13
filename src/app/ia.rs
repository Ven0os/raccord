//! AI link, window side: runs the tools the MCP bridge hands over (lien.rs) and draws the « Lien IA »
//! window. Each call that changes the project is one undoable step with a toast « IA · … »; a call
//! that fails changes nothing. Calls are answered from `App::logic`, so also while the window is
//! minimized.

use super::*;
use crate::inspector::sanitize;
use crate::lien::{Answer, Request, secs};
use crate::model::{ChromaKey, Ease, Effects, Motion, TransitionSpan};
use serde_json::{Map, Value, json};

/// One thing the AI did, for the « Lien IA » window.
pub struct AiEvent { pub at: Instant, pub text: String }

const DISABLED: &str = "L’utilisateur a coupé le lien IA dans Raccord (bouton Lien IA de la barre du haut) : demandez-lui de le réactiver.";
const MAX_LOG: usize = 8;
/// Longest wait of an AI call for the end of the user's mouse gesture.
const GESTURE_WAIT: Duration = Duration::from_secs(5);

/* ---------------- arguments ---------------- */

fn opt_num(a: &Value, k: &str) -> Result<Option<f64>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().filter(|x| x.is_finite()).map(Some).ok_or_else(|| format!("{k} : nombre attendu.")),
    }
}
fn opt_time(a: &Value, k: &str) -> Result<Option<f64>, String> {
    match opt_num(a, k)? {
        Some(t) if t < 0.0 => Err(format!("{k} : temps positif attendu (secondes).")),
        t => Ok(t),
    }
}
fn req_time(a: &Value, k: &str) -> Result<f64, String> { opt_time(a, k)?.ok_or_else(|| format!("{k} manquant (secondes).")) }
fn opt_id(a: &Value, k: &str) -> Result<Option<u64>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| format!("{k} : identifiant entier attendu.")),
    }
}
fn opt_str<'a>(a: &'a Value, k: &str) -> Result<Option<&'a str>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_str().map(Some).ok_or_else(|| format!("{k} : texte attendu.")),
    }
}
fn flag(a: &Value, k: &str) -> bool { a.get(k).and_then(Value::as_bool).unwrap_or(false) }
fn r3(x: f64) -> f64 { (x * 1000.0).round() / 1000.0 }

fn kind_name(k: MediaType) -> &'static str { match k { MediaType::Video => "video", MediaType::Audio => "audio", MediaType::Image => "image" } }

/// Rounds every decimal number to 3 places (f32 fields would print as 0.10000000149011612).
fn round_floats(v: &mut Value) {
    match v {
        Value::Number(n) if n.is_f64() => { if let Some(x) = n.as_f64() { *v = json!(r3(x)); } }
        Value::Array(a) => a.iter_mut().for_each(round_floats),
        Value::Object(o) => o.values_mut().for_each(round_floats),
        _ => {}
    }
}

/// A clip for the AI: id, place and kind, then only the settings away from their default.
fn clip_json(p: &Project, c: &Clip, spans: &[TransitionSpan]) -> Value {
    let mut v = serde_json::to_value(c).unwrap_or_else(|_| json!({}));
    let d = serde_json::to_value(Clip::default()).unwrap_or_default();
    let de = serde_json::to_value(Effects::default()).unwrap_or_default();
    if let Value::Object(o) = &mut v {
        o.retain(|k, val| matches!(k.as_str(), "id" | "start" | "input" | "out") || d.get(k) != Some(val));
        if let Some(Value::Object(e)) = o.get_mut("effects") { e.retain(|k, val| de.get(k) != Some(val)); }
        if o.get("effects").and_then(Value::as_object).is_some_and(Map::is_empty) { o.remove("effects"); }
    }
    let (kind, name) = match (&c.title, &c.shape, c.media_id.and_then(|id| p.media(id))) {
        (Some(t), _, _) => ("title", t.content.clone()),
        (_, Some(s), _) => ("shape", s.kind.label().to_string()),
        (_, _, Some(m)) => (kind_name(m.kind), m.name.clone()),
        _ => ("missing", "média manquant".to_string()),
    };
    v["kind"] = kind.into();
    v["name"] = name.into();
    v["end"] = c.end().into();
    if c.transition.is_some() { v["transition"]["active"] = spans.iter().any(|s| s.a == c.id).into(); }
    round_floats(&mut v);
    v
}

/// Paths of the keys of `patch` that `target` does not have (objects compared level by level).
fn unknown_keys(target: &Value, patch: &Value, prefix: &str, out: &mut Vec<String>) {
    let (Value::Object(t), Value::Object(p)) = (target, patch) else { return };
    for (k, pv) in p {
        match t.get(k) {
            None => out.push(format!("{prefix}{k}")),
            Some(tv) => unknown_keys(tv, pv, &format!("{prefix}{k}."), out),
        }
    }
}

/// JSON merge patch (RFC 7386), except that null sets the field to null (an absent option) instead
/// of removing it: a removed field would silently fall back to its default.
fn merge(target: &mut Value, patch: &Value) {
    match (target, patch) {
        (Value::Object(t), Value::Object(p)) => {
            for (k, pv) in p {
                match t.get_mut(k) {
                    Some(tv) if pv.is_object() && tv.is_object() => merge(tv, pv),
                    _ => { t.insert(k.clone(), pv.clone()); }
                }
            }
        }
        (t, p) => *t = p.clone(),
    }
}

/// First clip of track `ti` other than `c` that `c` overlaps.
fn overlap<'a>(p: &'a Project, ti: usize, c: &Clip) -> Option<&'a Clip> {
    p.tracks[ti].clips.iter().find(|o| o.id != c.id && c.start < o.end() - 1e-6 && o.start < c.end() - 1e-6)
}

/// Why media `m` cannot go on a track of kind `tk`.
fn wrong_track(tk: TrackKind, m: &Media) -> &'static str {
    match (tk, m.kind) {
        (TrackKind::Audio, MediaType::Image) => "Une image va sur une piste vidéo.",
        (TrackKind::Audio, _) => "Cette vidéo n’a pas de son : placez-la sur une piste vidéo.",
        _ => "Un son seul va sur une piste audio.",
    }
}

/// `s` in lower case without accents, to compare names typed by the AI.
fn folded(s: &str) -> String { crate::app::palette::fold(s.trim()) }

impl App {
    /// Listens for the MCP bridge (`Raccord.exe --mcp`). Without a free port the link stays off.
    pub(super) fn start_link(&mut self, ctx: &Context) {
        self.link = crate::lien::listen(ctx.clone(), &crate::lien::ports());
    }

    /// Answers the AI calls waiting. Runs from `App::logic`, also while the window is minimized.
    /// Answers the calls of the AI. A call that comes while the user drags (timeline, preview, a
    /// slider) waits for the release, so the user's gesture stays one undo step and is not edited
    /// under the pointer; after `GESTURE_WAIT` it runs anyway (a release the window never saw).
    pub(super) fn poll_link(&mut self, ctx: &Context) {
        let Some(l) = &self.link else { return };
        let now = Instant::now();
        self.ai_queue.extend(l.rx.try_iter().map(|c| (now, c)));
        let Some((first, _)) = self.ai_queue.first() else { return };
        let busy = ctx.input(|i| i.pointer.any_down()) || self.timeline.is_dragging() || self.preview_drag.is_some();
        if busy && first.elapsed() < GESTURE_WAIT {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }
        for (_, c) in std::mem::take(&mut self.ai_queue) {
            if matches!(c.req, Request::Screenshot) {
                if !self.ai_enabled { let _ = c.reply.send(Answer::Error(DISABLED.into())); continue; }
                let reply = c.reply;
                ctx.request_screenshot(move |img| {
                    let [w, h] = img.size();
                    let rgb: Vec<u8> = img.pixels().iter().flat_map(|p| [p.r(), p.g(), p.b()]).collect();
                    let mut jpeg = vec![];
                    let r = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 82).encode(&rgb, w as u32, h as u32, image::ExtendedColorType::Rgb8);
                    let _ = reply.send(match r { Ok(()) => Answer::Image(jpeg, w as u32, h as u32), Err(e) => Answer::Error(format!("Capture impossible : {e}")) });
                });
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
                continue;
            }
            let a = self.answer(c.req);
            let _ = c.reply.send(a);
        }
    }

    pub(super) fn answer(&mut self, req: Request) -> Answer {
        if !self.ai_enabled { return Answer::Error(DISABLED.into()); }
        self.ai_last = Some(Instant::now());
        match req {
            Request::Project => Answer::Project(Box::new(self.project.clone()), self.time()),
            Request::AddMedia(list, timeline) => self.ai_step(move |app| app.ai_add_media(list, timeline)),
            Request::Tool(name, args) => self.ai_step(|app| app.ai_tool(&name, &args)),
            Request::Screenshot => Answer::Error("Capture impossible.".into()),
        }
    }

    /// Runs one AI action as one undoable step. On error, or if the engine panics, nothing changes.
    fn ai_step(&mut self, f: impl FnOnce(&mut Self) -> Result<(String, Value), String>) -> Answer {
        self.flush_snapshot();
        let (before, selected) = (self.project.clone(), self.selected);
        self.modified = false;
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self)))
            .unwrap_or_else(|_| Err("Erreur interne de Raccord pendant cette action : rien n’a été modifié.".into()));
        let changed = std::mem::take(&mut self.modified);
        match r {
            Ok((summary, v)) => {
                if changed {
                    self.history.push(before);
                    self.schedule_autosave();
                    if self.play.is_some() { self.playhead = self.time(); self.start_play(); }
                }
                if !summary.is_empty() { self.note_ai(summary); }
                Answer::Json(v)
            }
            Err(e) => {
                if changed {
                    self.project = before;
                    self.selected = selected;
                    self.fix_selection();
                }
                Answer::Error(e)
            }
        }
    }

    fn note_ai(&mut self, text: String) {
        self.toasts.info(format!("IA · {text}"));
        self.ai_log.push(AiEvent { at: Instant::now(), text });
        if self.ai_log.len() > MAX_LOG { self.ai_log.remove(0); }
    }

    fn ai_tool(&mut self, name: &str, a: &Value) -> Result<(String, Value), String> {
        match name {
            "get_project" => Ok((String::new(), self.ai_project())),
            "add_clip" => self.ai_add_clip(a),
            "add_title" => self.ai_add_title(a),
            "update_clip" => self.ai_update_clip(a),
            "move_clip" => self.ai_move_clip(a),
            "delete_clip" => self.ai_delete_clip(a),
            "split_clip" => self.ai_split(a),
            "set_transition" => self.ai_transition(a),
            "apply_effect" => self.ai_effect(a),
            "add_marker" => {
                let t = req_time(a, "time")?;
                let n = self.project.markers.len();
                self.add_marker(t);
                let markers: Vec<f64> = self.project.markers.iter().map(|m| r3(*m)).collect();
                if self.project.markers.len() == n { return Ok((String::new(), json!({ "markers": markers, "note": "Un marqueur existe déjà à cet instant." }))); }
                Ok((format!("marqueur à {} s", secs(t)), json!({ "markers": markers })))
            }
            "set_format" => self.ai_format(a),
            "seek" => {
                let t = req_time(a, "time")?.min(self.project.duration());
                self.play = None;
                self.seek(t);
                Ok((String::new(), json!({ "playhead": r3(self.playhead) })))
            }
            "undo" | "redo" => {
                let undo = name == "undo";
                let can = if undo { self.history.can_undo() } else { self.history.can_redo() };
                if !can { return Err(if undo { "Rien à annuler." } else { "Rien à rétablir." }.into()); }
                if undo { self.undo(); } else { self.redo(); }
                Ok((if undo { "annulation".into() } else { "rétablissement".into() }, json!({ "can_undo": self.history.can_undo(), "can_redo": self.history.can_redo() })))
            }
            "save_project" => self.ai_save(a),
            "export_video" => self.ai_export(a),
            "add_track" => {
                let kind = match opt_str(a, "kind")? { Some("video") => TrackKind::Video, Some("audio") => TrackKind::Audio, _ => return Err("kind : video ou audio.".into()) };
                let ti = crate::app::add_track(&mut self.project, kind);
                self.mark();
                let name = self.project.tracks[ti].name.clone();
                Ok((format!("piste {name} ajoutée"), json!({ "track": name })))
            }
            "set_track" => {
                let ti = self.ai_track(a, "track")?.ok_or("track manquant.")?;
                let name = self.project.tracks[ti].name.clone();
                if a.get("remove").and_then(Value::as_bool) == Some(true) {
                    crate::app::remove_track(&mut self.project, ti)?;
                    if self.selected.is_some_and(|id| find_clip(&self.project, id).is_none()) { self.selected = None; }
                    self.mark();
                    return Ok((format!("piste {name} supprimée"), json!({ "removed": name })));
                }
                let t = &mut self.project.tracks[ti];
                if let Some(v) = a.get("muted").and_then(Value::as_bool) { t.muted = v; }
                if let Some(v) = a.get("hidden").and_then(Value::as_bool) { t.hidden = v; }
                if let Some(v) = a.get("locked").and_then(Value::as_bool) { t.locked = v; }
                if let Some(v) = a.get("volume").and_then(Value::as_f64) { if !v.is_finite() { return Err("volume : nombre attendu.".into()); } t.volume = v.clamp(0.0, 2.0) as f32; }
                if let Some(v) = a.get("duck").and_then(Value::as_bool) { t.duck = v; }
                let out = json!({ "track": name, "muted": t.muted, "hidden": t.hidden, "locked": t.locked, "volume": r3(t.volume as f64), "duck": t.duck });
                self.mark();
                Ok((format!("piste {name} réglée"), out))
            }
            "add_shape" => {
                let kind = match opt_str(a, "shape")?.map(folded).as_deref() {
                    Some("rectangle") => ShapeKind::Rectangle, Some("ellipse") => ShapeKind::Ellipse,
                    Some("fleche") => ShapeKind::Arrow, Some("surbrillance") => ShapeKind::Highlight,
                    _ => return Err("shape : Rectangle, Ellipse, Fleche ou Surbrillance.".into()),
                };
                let ti = match self.ai_track(a, "track")? { Some(ti) => ti, None => self.overlay_track().ok_or("Aucune piste vidéo libre : elles sont verrouillées.")? };
                if self.project.tracks[ti].kind != TrackKind::Video { return Err("Une forme va sur une piste vidéo.".into()); }
                self.ai_editable(ti)?;
                let start = opt_time(a, "start")?.unwrap_or(self.time());
                let dur = opt_num(a, "duration")?.unwrap_or(4.0);
                if !(dur > 0.0) { return Err("duration : durée positive attendue.".into()); }
                let id = self.project.new_id();
                let mut c = Clip { id, out: dur.min(3600.0), shape: Some(Shape::new(kind)), ..Default::default() };
                c.start = self.project.free_start(ti, start, c.duration(), None);
                sanitize(&mut c, self.fps(), None);
                self.project.tracks[ti].clips.push(c);
                timeline::sort_track(&mut self.project, ti);
                self.selected = Some(id);
                self.mark();
                Ok((format!("forme {} ajoutée", kind.label()), self.placed(id)))
            }
            "set_keyframe" => self.ai_set_keyframe(a),
            "remove_keyframes" => {
                let (ti, ci, id) = self.ai_clip(a, "clip_id")?;
                self.ai_editable(ti)?;
                let eps = 0.5 / self.fps().max(1) as f64;
                let c = &mut self.project.tracks[ti].clips[ci];
                let n0 = c.keys.len();
                match opt_time(a, "time")? {
                    Some(t) => { let tl = t - c.start; c.keys.retain(|k| (k.t - tl).abs() > eps); }
                    None => {
                        let q = c.pose_at(self.playhead.clamp(c.start, c.end()));
                        c.keys.clear();
                        (c.scale, c.x, c.y, c.rotation, c.opacity, c.volume) = (q.scale, q.x, q.y, q.rotation, q.opacity, q.volume);
                    }
                }
                let n = n0 - c.keys.len();
                if n == 0 { return Err("Aucune image clé à cet instant.".into()); }
                self.mark();
                Ok((format!("{n} image(s) clé(s) retirée(s) du clip {id}"), json!({ "removed": n, "keys": self.project.tracks[ti].clips[ci].keys.len() })))
            }
            "select_clips" => {
                let ids: Vec<u64> = a.get("clip_ids").and_then(Value::as_array).ok_or("clip_ids : liste attendue.")?.iter().filter_map(Value::as_u64).collect();
                if let Some(bad) = ids.iter().find(|id| find_clip(&self.project, **id).is_none()) { return Err(format!("Clip {bad} introuvable.")); }
                self.select_many(ids.clone());
                Ok((String::new(), json!({ "selected": ids })))
            }
            "show_ui" => {
                if let Some(t) = opt_str(a, "tab")? {
                    self.library.tab = crate::library::Tab::ALL.into_iter().find(|x| format!("{x:?}") == t).ok_or("tab : Medias, Transitions, Effets, Titres ou Annotations.")?;
                }
                match opt_str(a, "dialog")? {
                    None => {}
                    Some("none") => { self.export = None; self.rec_panel = false; self.help_open = false; self.lien_open = false; self.notes_open = false; self.palette.open = false; }
                    Some("export") => self.start_export(),
                    Some("record") => self.open_recorder(),
                    Some("help") => self.help_open = true,
                    Some("lien") => self.lien_open = true,
                    Some("notes") => self.notes_open = true,
                    Some("palette") => self.palette.open = true,
                    Some(d) => return Err(format!("dialog inconnu : {d}.")),
                }
                Ok((String::new(), json!({ "ok": true })))
            }
            "start_job" => {
                let (_, ci, id) = self.ai_clip(a, "clip_id")?;
                let _ = ci;
                let job = opt_str(a, "job")?.ok_or("job manquant.")?;
                let n = self.x.jobs.len();
                match job {
                    "stabilize" => self.start_stabilize(id),
                    "proxy" => {
                        let (ti, ci) = find_clip(&self.project, id).ok_or("Clip introuvable.")?;
                        let mid = self.project.tracks[ti].clips[ci].media_id.ok_or("Ce clip n’a pas de média.")?;
                        self.start_proxy(mid);
                    }
                    "track_mask" => {
                        let (ti, ci) = find_clip(&self.project, id).ok_or("Clip introuvable.")?;
                        if self.project.tracks[ti].clips[ci].mask.is_none() { return Err("Le clip n’a pas de masque : réglez d’abord mask avec update_clip.".into()); }
                        self.start_tracking(id);
                    }
                    "auto_subtitles" => {
                        if !crate::media::whisper_model().is_file() && !flag(a, "download_model") {
                            return Err("Le modèle de reconnaissance vocale (148 Mo) n’est pas installé : demandez l’accord de l’utilisateur puis relancez avec download_model: true.".into());
                        }
                        self.start_subtitles(id, true);
                    }
                    j => return Err(format!("job inconnu : {j}.")),
                }
                if self.x.jobs.len() == n { return Err("La tâche n’a pas démarré (voir le message dans la fenêtre de Raccord).".into()); }
                Ok((format!("tâche {job} lancée sur le clip {id}"), json!({ "started": job, "jobs": self.jobs_json() })))
            }
            "list_jobs" => Ok((String::new(), json!({ "jobs": self.jobs_json() }))),
            "voice_over" => {
                let start = opt_str(a, "action")? == Some("start");
                if start == self.voice_recording() { return Err(if start { "La voix off s’enregistre déjà." } else { "Aucune voix off en cours." }.into()); }
                self.toggle_voice();
                if start && !self.voice_recording() { return Err("Le micro n’a pas pu démarrer.".into()); }
                Ok((if start { "voix off démarrée".into() } else { "voix off ajoutée".into() }, json!({ "recording": self.voice_recording(), "selected": self.selected })))
            }
            "record_window" => {
                let start = opt_str(a, "action")? == Some("start");
                if start {
                    if self.rec.is_some() { return Err("Un enregistrement de l’écran est déjà en cours.".into()); }
                    let Some(win) = self.x.win else { return Err("Position de la fenêtre inconnue.".into()) };
                    let opts = RecordOptions { region: Some(win), fps: 30, cursor: true, microphone: None };
                    let saved = std::mem::replace(&mut self.rec_opts, opts);
                    self.start_recording();
                    self.rec_opts = saved;
                    if self.rec.is_none() { return Err("L’enregistrement n’a pas démarré (voir le message dans la fenêtre).".into()); }
                    Ok(("film de la fenêtre démarré".into(), json!({ "recording": true, "region": [win.0, win.1, win.2, win.3] })))
                } else {
                    if !self.rec.as_ref().is_some_and(|r| r.rec.is_some()) { return Err("Aucun enregistrement en cours.".into()); }
                    self.stop_recording();
                    Ok(("film arrêté : la vidéo arrive dans les médias".into(), json!({ "recording": false })))
                }
            }
            "make_vertical" => {
                self.to_vertical();
                Ok(("projet vertical 1080 × 1920".into(), json!({ "width": self.project.width, "height": self.project.height })))
            }
            "new_project" => {
                self.new_project();
                Ok(("nouveau projet".into(), json!({ "ok": true })))
            }
            "open_project" => {
                let p = std::path::PathBuf::from(opt_str(a, "path")?.ok_or("path manquant.")?.trim());
                if !p.is_file() { return Err(format!("Fichier introuvable : {}", p.display())); }
                crate::app::load_project(&p)?;
                self.open_project(p.clone());
                Ok((format!("projet {} ouvert", p.display()), json!({ "file": p })))
            }
            _ => Err(format!("Outil inconnu : {name}.")),
        }
    }

    /* ---- reading ---- */

    fn ai_project(&self) -> Value {
        let p = &self.project;
        let spans = p.transitions();
        let tracks: Vec<Value> = p.tracks.iter().map(|t| {
            let mut o = json!({
                "name": t.name, "kind": if t.kind == TrackKind::Video { "video" } else { "audio" },
                "clips": t.clips.iter().map(|c| clip_json(p, c, &spans)).collect::<Vec<_>>(),
            });
            if t.locked { o["locked"] = true.into(); }
            if t.hidden { o["hidden"] = true.into(); }
            if t.muted { o["muted"] = true.into(); }
            o
        }).collect();
        let media: Vec<Value> = p.media.iter().map(|m| {
            let mut o = json!({ "id": m.id, "name": m.name, "kind": kind_name(m.kind), "path": m.path });
            if m.kind != MediaType::Image { o["duration"] = r3(m.duration).into(); }
            if m.width > 0 { o["width"] = m.width.into(); o["height"] = m.height.into(); }
            if m.kind == MediaType::Video { o["has_audio"] = m.has_audio.into(); }
            o
        }).collect();
        let mut o = json!({
            "file": self.project_path, "width": p.width, "height": p.height, "fps": p.fps,
            "duration": r3(p.duration()), "playhead": r3(self.time()), "selected_clip": self.selected,
            "tracks": tracks, "media": media,
            "can_undo": self.history.can_undo(), "can_redo": self.history.can_redo(),
        });
        if !p.markers.is_empty() { o["markers"] = p.markers.iter().map(|m| r3(*m)).collect::<Vec<_>>().into(); }
        if let Some((a, b)) = p.in_out() { o["export_range"] = json!([r3(a), r3(b)]); }
        if let Some(e) = self.ai_export_status() { o["export"] = e; }
        o
    }

    fn ai_export_status(&self) -> Option<Value> {
        let Some(ExportUi::Running { job, out, cancelled, error, .. }) = &self.export else { return None };
        let state = if let Some(e) = error { ExportState::Failed(e.clone()) } else if *cancelled { ExportState::Failed("Export annulé.".into()) } else {
            job.as_ref().map_or(ExportState::Failed("Erreur interne.".into()), |j| j.state())
        };
        Some(match state {
            ExportState::Running(p) => {
                let stage = job.as_ref().map(|j| j.stage()).unwrap_or_default();
                json!({ "state": "running", "progress": r3(p as f64), "stage": stage, "file": out })
            }
            ExportState::Done => json!({ "state": "done", "file": out }),
            ExportState::Failed(e) => json!({ "state": "failed", "error": e, "file": out }),
        })
    }

    /* ---- helpers ---- */

    fn track_names(&self) -> String { self.project.tracks.iter().map(|t| t.name.as_str()).collect::<Vec<_>>().join(", ") }

    /// Track named by `a[k]` ("V1", case ignored; an index also works).
    fn ai_track(&self, a: &Value, k: &str) -> Result<Option<usize>, String> {
        let tracks = &self.project.tracks;
        let found = match a.get(k) {
            None | Some(Value::Null) => return Ok(None),
            Some(Value::String(s)) => tracks.iter().position(|t| t.name.eq_ignore_ascii_case(s.trim())),
            Some(v) => v.as_u64().map(|i| i as usize).filter(|i| *i < tracks.len()),
        };
        found.map(Some).ok_or_else(|| format!("{k} : piste inconnue. Pistes : {}.", self.track_names()))
    }

    fn ai_editable(&self, ti: usize) -> Result<(), String> {
        let t = &self.project.tracks[ti];
        if t.locked { Err(format!("La piste {} est verrouillée dans Raccord : demandez à l’utilisateur de la déverrouiller.", t.name)) } else { Ok(()) }
    }

    /// Clip `a[k]`: (track, index, id).
    fn ai_clip(&self, a: &Value, k: &str) -> Result<(usize, usize, u64), String> {
        let id = opt_id(a, k)?.ok_or_else(|| format!("{k} manquant."))?;
        find_clip(&self.project, id).map(|(ti, ci)| (ti, ci, id)).ok_or_else(|| format!("Clip {id} introuvable : appelez get_project pour les identifiants."))
    }

    /// Place and track of clip `id`, as tools return them.
    fn placed(&self, id: u64) -> Value {
        match find_clip(&self.project, id) {
            Some((ti, ci)) => {
                let c = &self.project.tracks[ti].clips[ci];
                json!({ "clip_id": id, "track": self.project.tracks[ti].name, "start": r3(c.start), "end": r3(c.end()) })
            }
            None => json!({ "clip_id": id }),
        }
    }

    /* ---- adding ---- */

    fn ai_add_media(&mut self, list: Vec<Result<Media, String>>, timeline: bool) -> Result<(String, Value), String> {
        let (mut added, mut errors) = (vec![], vec![]);
        for r in list {
            match r {
                Ok(mut m) => {
                    m.id = self.project.new_id();
                    let mut o = json!({ "id": m.id, "name": m.name, "kind": kind_name(m.kind) });
                    if m.kind != MediaType::Image { o["duration"] = r3(m.duration).into(); }
                    let mid = m.id;
                    self.project.media.push(m);
                    self.mark();
                    if timeline {
                        match self.ai_place(mid, None, None) {
                            Ok(id) => if let (Value::Object(p), Some(o)) = (self.placed(id), o.as_object_mut()) { o.extend(p); },
                            Err(e) => o["clip_error"] = e.into(),
                        }
                    }
                    added.push(o);
                }
                Err(e) => errors.push(e),
            }
        }
        if added.is_empty() { return Err(errors.join("\n")); }
        self.request_media_assets();
        let n = added.len();
        let s = if n > 1 { "s" } else { "" };
        Ok((format!("{n} média{s} importé{s}"), json!({ "media": added, "errors": errors })))
    }

    /// Puts media `mid` on track `ti` (default: V1, or A1 for a sound) at `start` (default: the end of
    /// that track; an occupied place moves to the nearest free one). Returns the clip id.
    fn ai_place(&mut self, mid: u64, ti: Option<usize>, start: Option<f64>) -> Result<u64, String> {
        let m = self.project.media(mid).cloned().ok_or_else(|| format!("Média {mid} introuvable : appelez get_project pour les identifiants."))?;
        let want = if m.kind == MediaType::Audio { TrackKind::Audio } else { TrackKind::Video };
        let tracks = &self.project.tracks;
        let ti = match ti {
            Some(ti) => ti,
            None => if want == TrackKind::Video { tracks.iter().rposition(|t| t.kind == want && !t.locked) } else { tracks.iter().position(|t| t.kind == want && !t.locked) }
                .ok_or_else(|| format!("Aucune piste {} libre : elles sont verrouillées.", if want == TrackKind::Video { "vidéo" } else { "audio" }))?,
        };
        let tk = self.project.tracks[ti].kind;
        if !timeline::compatible(tk, timeline::media_kind(&m)) { return Err(wrong_track(tk, &m).into()); }
        self.ai_editable(ti)?;
        if m.kind != MediaType::Image && !(m.duration > 0.0) { return Err(format!("Durée de « {} » inconnue.", m.name)); }
        let out = if m.kind == MediaType::Image { 5.0 } else { m.duration };
        let end = self.project.tracks[ti].clips.iter().map(Clip::end).fold(0.0, f64::max);
        let id = self.project.new_id();
        let mut c = Clip { id, media_id: Some(mid), out, ..Default::default() };
        c.start = self.project.free_start(ti, start.unwrap_or(end), c.duration(), None);
        self.project.tracks[ti].clips.push(c);
        timeline::sort_track(&mut self.project, ti);
        self.selected = Some(id);
        self.mark();
        Ok(id)
    }

    fn ai_add_clip(&mut self, a: &Value) -> Result<(String, Value), String> {
        let mid = opt_id(a, "media_id")?.ok_or("media_id manquant.")?;
        let ti = self.ai_track(a, "track")?;
        let id = self.ai_place(mid, ti, opt_time(a, "start")?)?;
        let v = self.placed(id);
        let name = self.project.media(mid).map(|m| m.name.clone()).unwrap_or_default();
        Ok((format!("« {name} » placé sur {}", v["track"].as_str().unwrap_or_default()), v))
    }

    fn ai_add_title(&mut self, a: &Value) -> Result<(String, Value), String> {
        let text = opt_str(a, "text")?.filter(|s| !s.trim().is_empty()).ok_or("text manquant.")?.to_string();
        let presets = library::title_presets();
        let pr = match opt_str(a, "style")? {
            None => &presets[0],
            Some(s) => presets.iter().find(|p| folded(p.name) == folded(s))
                .ok_or_else(|| format!("Style inconnu : {s}. Styles : {}.", presets.iter().map(|p| p.name).collect::<Vec<_>>().join(", ")))?,
        };
        let ti = match self.ai_track(a, "track")? { Some(ti) => ti, None => self.overlay_track().ok_or("Aucune piste vidéo libre : elles sont verrouillées.")? };
        if self.project.tracks[ti].kind != TrackKind::Video { return Err("Un titre va sur une piste vidéo.".into()); }
        self.ai_editable(ti)?;
        let start = opt_time(a, "start")?.unwrap_or(self.time());
        let dur = opt_num(a, "duration")?.unwrap_or(5.0);
        if !(dur > 0.0) { return Err("duration : durée positive attendue.".into()); }
        let mut title = pr.title.clone();
        title.content = text.clone();
        let id = self.project.new_id();
        let mut c = Clip { id, out: dur.min(3600.0), title: Some(title), y: pr.y * self.project.height as f32, ..Default::default() };
        c.start = self.project.free_start(ti, start, c.duration(), None);
        sanitize(&mut c, self.fps(), None);
        self.project.tracks[ti].clips.push(c);
        timeline::sort_track(&mut self.project, ti);
        self.selected = Some(id);
        self.mark();
        let short: String = text.lines().next().unwrap_or_default().chars().take(32).collect();
        Ok((format!("titre « {short} » ajouté"), self.placed(id)))
    }

    /* ---- changing ---- */

    fn ai_update_clip(&mut self, a: &Value) -> Result<(String, Value), String> {
        let (ti, ci, id) = self.ai_clip(a, "clip_id")?;
        self.ai_editable(ti)?;
        let Some(Value::Object(changes)) = a.get("changes") else { return Err("changes : objet attendu, par exemple {\"volume\": 0.5}.".into()) };
        if changes.is_empty() { return Err("changes est vide.".into()); }
        let old = self.project.tracks[ti].clips[ci].clone();
        let mut patch = changes.clone();
        let duration = patch.remove("duration");
        if let Some(k) = ["id", "media_id"].into_iter().find(|k| patch.contains_key(*k)) { return Err(format!("{k} ne se modifie pas.")); }
        // A clip keeps its kind.
        let set = |k: &str| patch.get(k).is_some_and(|v| !v.is_null());
        let cleared = |k: &str| patch.get(k).is_some_and(Value::is_null);
        if set("title") && old.title.is_none() { return Err("Ce clip n’est pas un titre : ajoutez un titre avec add_title.".into()); }
        if set("shape") && old.shape.is_none() { return Err("Ce clip n’est pas une forme.".into()); }
        if (cleared("title") && old.title.is_some()) || (cleared("shape") && old.shape.is_some()) {
            return Err("Un titre ou une forme garde son contenu : supprimez plutôt le clip (delete_clip).".into());
        }
        let mut v = serde_json::to_value(&old).map_err(|e| e.to_string())?;
        // Options the patch creates start from usable values.
        if old.motion.is_none() && patch.get("motion").is_some_and(Value::is_object) {
            v["motion"] = serde_json::to_value(Motion { end_scale: old.scale, end_x: old.x, end_y: old.y, ease: Ease::InOut }).unwrap_or_default();
        }
        if old.effects.key.is_none() && patch.get("effects").and_then(|e| e.get("key")).is_some_and(Value::is_object) {
            v["effects"]["key"] = serde_json::to_value(ChromaKey::default()).unwrap_or_default();
        }
        if old.mask.is_none() && patch.get("mask").is_some_and(Value::is_object) {
            v["mask"] = serde_json::to_value(crate::model::Mask::default()).unwrap_or_default();
        }
        if old.curves.is_none() && patch.get("curves").is_some_and(Value::is_object) {
            v["curves"] = json!({ "master": [], "r": [], "g": [], "b": [] });
        }
        if old.transition.is_none() && patch.get("transition").is_some_and(Value::is_object) {
            v["transition"] = json!({ "kind": "Fade", "duration": 1.0 });
        }
        let patch = Value::Object(patch);
        let mut unknown = vec![];
        unknown_keys(&v, &patch, "", &mut unknown);
        if !unknown.is_empty() { return Err(format!("Champs inconnus : {}. Rien n’a été modifié (voir la description de update_clip).", unknown.join(", "))); }
        merge(&mut v, &patch);
        let mut c: Clip = serde_json::from_value(v).map_err(|e| format!("Valeur invalide : {e}. Rien n’a été modifié."))?;
        c.id = old.id;
        c.media_id = old.media_id;
        if let Some(d) = duration {
            let d = d.as_f64().filter(|d| d.is_finite() && *d > 0.0).ok_or("duration : durée positive attendue.")?;
            c.out = c.input + d * c.speed;
        }
        let source = c.media_id.and_then(|m| self.project.media(m)).filter(|m| m.kind != MediaType::Image).map(|m| m.duration);
        sanitize(&mut c, self.fps(), source);
        if let Some(o) = overlap(&self.project, ti, &c) {
            let free = self.project.free_start(ti, c.start, c.duration(), Some(id));
            return Err(format!("Le clip chevaucherait le clip {} ({} à {} s) sur {}. Rien n’a été modifié. Début libre le plus proche pour cette durée : {} s.",
                o.id, secs(o.start), secs(o.end()), self.project.tracks[ti].name, secs(free)));
        }
        let fields: Vec<&str> = changes.keys().map(String::as_str).collect();
        let summary = format!("clip {id} modifié ({})", fields.join(", "));
        if serde_json::to_value(&c).ok() != serde_json::to_value(&old).ok() {
            self.project.tracks[ti].clips[ci] = c;
            timeline::sort_track(&mut self.project, ti);
            self.mark();
        }
        self.selected = Some(id);
        let spans = self.project.transitions();
        let (ti, ci) = find_clip(&self.project, id).unwrap_or((ti, ci));
        Ok((summary, clip_json(&self.project, &self.project.tracks[ti].clips[ci], &spans)))
    }

    fn ai_set_keyframe(&mut self, a: &Value) -> Result<(String, Value), String> {
        let (ti, ci, id) = self.ai_clip(a, "clip_id")?;
        self.ai_editable(ti)?;
        let eps = 0.5 / self.fps().max(1) as f64;
        let t = opt_time(a, "time")?.unwrap_or(self.time());
        let c = &mut self.project.tracks[ti].clips[ci];
        if t < c.start - eps || t > c.end() + eps { return Err(format!("time : le clip va de {} à {} s.", secs(c.start), secs(c.end()))); }
        let tl = (t - c.start).clamp(0.0, c.duration());
        let mut q = c.pose_at(c.start + tl);
        for (k, v) in [("scale", &mut q.scale), ("x", &mut q.x), ("y", &mut q.y), ("rotation", &mut q.rotation), ("opacity", &mut q.opacity), ("volume", &mut q.volume)] {
            if let Some(n) = opt_num(a, k)? { *v = n as f32; }
        }
        if c.keys.is_empty() && tl > eps {
            // The first keyframe away from the start: the start keeps the clip's current values.
            let b = c.base_pose();
            c.set_key(0.0, b, eps);
        }
        c.set_key(tl, q, eps);
        if let Some(e) = opt_str(a, "ease")? {
            let e = match e { "Linear" => Ease::Linear, "In" => Ease::In, "Out" => Ease::Out, "InOut" => Ease::InOut, _ => return Err("ease : Linear, In, Out ou InOut.".into()) };
            if let Some(i) = c.key_near(tl, eps) { c.keys[i].ease = e; }
        }
        sanitize(c, self.project.fps, None);
        let keys: Vec<Value> = c.keys.iter().map(|k| json!({ "time": r3(c.start + k.t), "scale": r3(k.scale as f64), "x": r3(k.x as f64), "y": r3(k.y as f64), "rotation": r3(k.rotation as f64), "opacity": r3(k.opacity as f64), "volume": r3(k.volume as f64), "ease": format!("{:?}", k.ease) })).collect();
        self.selected = Some(id);
        self.mark();
        Ok((format!("image clé à {} s sur le clip {id}", secs(t)), json!({ "clip_id": id, "keys": keys })))
    }

    fn jobs_json(&self) -> Value {
        Value::Array(self.x.jobs.iter().filter(|j| !j.label.is_empty()).map(|j| json!({ "task": j.label, "progress": r3(j.progress.lock().map(|g| *g as f64).unwrap_or(0.0)) })).collect())
    }

    fn ai_move_clip(&mut self, a: &Value) -> Result<(String, Value), String> {
        let (ti, ci, id) = self.ai_clip(a, "clip_id")?;
        self.ai_editable(ti)?;
        let to = self.ai_track(a, "track")?.unwrap_or(ti);
        self.ai_editable(to)?;
        if self.project.tracks[to].kind != self.project.tracks[ti].kind {
            return Err(format!("{} n’est pas une piste du même type que {} : un clip garde son type de piste.", self.project.tracks[to].name, self.project.tracks[ti].name));
        }
        let mut c = self.project.tracks[ti].clips[ci].clone();
        c.start = opt_time(a, "start")?.unwrap_or(c.start);
        if let Some(o) = overlap(&self.project, to, &c) {
            let free = self.project.free_start(to, c.start, c.duration(), Some(id));
            return Err(format!("Place prise sur {} par le clip {} ({} à {} s). Début libre le plus proche : {} s.",
                self.project.tracks[to].name, o.id, secs(o.start), secs(o.end()), secs(free)));
        }
        let start = c.start;
        self.project.tracks[ti].clips.remove(ci);
        self.project.tracks[to].clips.push(c);
        timeline::sort_track(&mut self.project, ti);
        timeline::sort_track(&mut self.project, to);
        self.selected = Some(id);
        self.mark();
        Ok((format!("clip {id} déplacé à {} s sur {}", secs(start), self.project.tracks[to].name), self.placed(id)))
    }

    fn ai_delete_clip(&mut self, a: &Value) -> Result<(String, Value), String> {
        let (ti, ci, id) = self.ai_clip(a, "clip_id")?;
        self.ai_editable(ti)?;
        let ripple = flag(a, "ripple");
        if ripple { ripple_delete(&mut self.project, id); } else { self.project.tracks[ti].clips.remove(ci); }
        if self.selected == Some(id) { self.selected = None; }
        self.mark();
        Ok((format!("clip {id} supprimé"), json!({ "deleted": id, "ripple": ripple })))
    }

    fn ai_split(&mut self, a: &Value) -> Result<(String, Value), String> {
        let t = req_time(a, "time")?;
        if a.get("clip_id").is_none_or(Value::is_null) {
            let ids = split_all(&mut self.project, t);
            if ids.is_empty() { return Err(format!("Aucun clip à couper à {} s sur les pistes non verrouillées.", secs(t))); }
            self.mark();
            return Ok((format!("{} clip(s) scindé(s) à {} s", ids.len(), secs(t)), json!({ "right_parts": ids })));
        }
        let (ti, ci, id) = self.ai_clip(a, "clip_id")?;
        self.ai_editable(ti)?;
        let c = &self.project.tracks[ti].clips[ci];
        if !(t > c.start + 0.01 && t < c.end() - 0.01) {
            return Err(format!("{} s n’est pas à l’intérieur du clip {id} ({} à {} s).", secs(t), secs(c.start), secs(c.end())));
        }
        let right = self.project.split(id, t).ok_or("Coupe impossible à cet instant.")?;
        self.selected = Some(right);
        self.mark();
        Ok((format!("clip {id} scindé à {} s", secs(t)), json!({ "left": id, "right": right })))
    }

    fn ai_transition(&mut self, a: &Value) -> Result<(String, Value), String> {
        let name = opt_str(a, "kind")?.ok_or("kind manquant.")?.trim();
        let kind = if name.eq_ignore_ascii_case("none") { None } else {
            Some(TransitionKind::ALL.into_iter().find(|k| format!("{k:?}").eq_ignore_ascii_case(name) || [false, true].into_iter().any(|e| folded(crate::i18n::with(e, || k.label())) == folded(name)))
                .ok_or_else(|| format!("Transition inconnue : {name}. Voir la liste des valeurs de kind."))?)
        };
        let dur = opt_num(a, "duration")?;
        if dur.is_some_and(|d| !(d > 0.0)) { return Err("duration : durée positive attendue.".into()); }
        let editable: Vec<bool> = self.project.tracks.iter().map(|t| t.kind == TrackKind::Video && !t.locked).collect();
        if flag(a, "all_cuts") {
            let n = match kind {
                Some(k) => set_transition_all(&mut self.project, k, |ti| editable[ti]),
                None => {
                    let mut n = 0;
                    for (ti, tr) in self.project.tracks.iter_mut().enumerate() {
                        if !editable[ti] { continue; }
                        for c in &mut tr.clips { if c.transition.take().is_some() { n += 1; } }
                    }
                    n
                }
            };
            if n == 0 {
                return Err(match kind { Some(_) => "Aucune coupe : placez deux clips bout à bout sur une piste vidéo.", None => "Aucune transition à retirer." }.into());
            }
            if let (Some(d), Some(_)) = (dur, kind) {
                for (ti, tr) in self.project.tracks.iter_mut().enumerate() {
                    if !editable[ti] { continue; }
                    for c in &mut tr.clips {
                        let len = c.duration().max(0.04);
                        if let Some(t) = &mut c.transition { t.duration = d.clamp(0.04, len); }
                    }
                }
            }
            self.mark();
            let text = match kind { Some(k) => format!("transition « {} » sur {n} coupe(s)", k.label()), None => format!("{n} transition(s) retirée(s)") };
            return Ok((text, json!({ "cuts": n })));
        }
        let (ti, ci, id) = self.ai_clip(a, "clip_id")?;
        self.ai_editable(ti)?;
        let Some(k) = kind else {
            if self.project.tracks[ti].clips[ci].transition.take().is_none() { return Err(format!("Le clip {id} n’a pas de transition.")); }
            self.mark();
            return Ok((format!("transition du clip {id} retirée"), json!({ "clip_id": id, "transition": null })));
        };
        let active = set_transition(&mut self.project, id, k).ok_or("Les transitions vont sur les clips des pistes vidéo.")?;
        let c = &mut self.project.tracks[ti].clips[ci];
        let len = c.duration().max(0.04);
        if let (Some(d), Some(t)) = (dur, &mut c.transition) { t.duration = d.clamp(0.04, len); }
        let d = c.transition.map_or(0.0, |t| t.duration);
        self.selected = Some(id);
        self.mark();
        let mut out = json!({ "clip_id": id, "kind": format!("{k:?}"), "label": k.label(), "duration": r3(d), "active": active });
        if !active { out["note"] = "Aucun clip ne suit directement celui-ci : la transition jouera dès qu’un clip commencera à sa fin.".into(); }
        Ok((format!("transition « {} »", k.label()), out))
    }

    fn ai_effect(&mut self, a: &Value) -> Result<(String, Value), String> {
        let (ti, ci, id) = self.ai_clip(a, "clip_id")?;
        self.ai_editable(ti)?;
        let name = opt_str(a, "preset")?.ok_or("preset manquant.")?.trim();
        let preset = EffectPreset::ALL.into_iter().find(|p| format!("{p:?}").eq_ignore_ascii_case(name) || [false, true].into_iter().any(|e| folded(crate::i18n::with(e, || p.label())) == folded(name)))
            .ok_or_else(|| format!("Effet inconnu : {name}."))?;
        let video = self.project.tracks[ti].kind == TrackKind::Video;
        let c = &mut self.project.tracks[ti].clips[ci];
        if c.title.is_some() || c.shape.is_some() || !video { return Err("Les effets s’appliquent aux vidéos et aux images.".into()); }
        preset.apply(&mut c.effects);
        let effects = c.effects;
        self.selected = Some(id);
        self.mark();
        let mut e = serde_json::to_value(effects).unwrap_or_default();
        let de = serde_json::to_value(Effects::default()).unwrap_or_default();
        if let Value::Object(o) = &mut e { o.retain(|k, v| de.get(k) != Some(v)); }
        round_floats(&mut e);
        Ok((format!("effet « {} » sur le clip {id}", preset.label()), json!({ "clip_id": id, "effects": e })))
    }

    fn ai_format(&mut self, a: &Value) -> Result<(String, Value), String> {
        let get = |k: &str| -> Result<Option<u64>, String> {
            match a.get(k) { None | Some(Value::Null) => Ok(None), Some(v) => v.as_u64().map(Some).ok_or_else(|| format!("{k} : entier attendu.")) }
        };
        let (w, h, f) = (get("width")?, get("height")?, get("fps")?);
        if w.is_none() && h.is_none() && f.is_none() { return Err("Donnez width et height, ou fps.".into()); }
        let (w, h, f) = (w.unwrap_or(self.project.width as u64), h.unwrap_or(self.project.height as u64), f.unwrap_or(self.project.fps as u64));
        for (k, v) in [("width", w), ("height", h)] {
            if !(16..=7680).contains(&v) || v % 2 != 0 { return Err(format!("{k} : nombre pair de 16 à 7680.")); }
        }
        if !(1..=120).contains(&f) { return Err("fps : de 1 à 120.".into()); }
        if (w as u32, h as u32, f as u32) != (self.project.width, self.project.height, self.project.fps) {
            (self.project.width, self.project.height, self.project.fps) = (w as u32, h as u32, f as u32);
            self.mark();
        }
        Ok((format!("format {w} × {h}, {f} i/s"), json!({ "width": w, "height": h, "fps": f })))
    }

    /* ---- files ---- */

    fn ai_save(&mut self, a: &Value) -> Result<(String, Value), String> {
        let path = match opt_str(a, "path")? {
            Some(p) => {
                let mut p = PathBuf::from(p.trim());
                if !p.is_absolute() { return Err("path : chemin Windows absolu attendu.".into()); }
                if p.extension().is_none() { p.set_extension("json"); }
                if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) { return Err("path : un projet Raccord est un fichier .json.".into()); }
                if p.exists() && Some(&p) != self.project_path.as_ref() && !flag(a, "overwrite") {
                    return Err(format!("{} existe déjà : overwrite pour le remplacer.", p.display()));
                }
                p
            }
            None => self.project_path.clone().ok_or("Le projet n’a pas encore de fichier : donnez path (chemin .json).")?,
        };
        write_project(&path, &self.project)?;
        self.remember(&path);
        self.project_path = Some(path.clone());
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        Ok((format!("projet enregistré : {name}"), json!({ "file": path })))
    }

    fn ai_export(&mut self, a: &Value) -> Result<(String, Value), String> {
        if let Some(ExportUi::Running { job: Some(j), error: None, cancelled: false, .. }) = &self.export {
            if matches!(j.state(), ExportState::Running(_)) { return Err("Un export est déjà en cours : suivez-le avec get_project.".into()); }
        }
        let path = PathBuf::from(opt_str(a, "path")?.ok_or("path manquant.")?.trim());
        if !path.is_absolute() { return Err("path : chemin Windows absolu attendu.".into()); }
        let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
        let format = match ext.as_str() {
            "mp4" => Format::Mp4,
            "gif" => Format::Gif,
            "mp3" => Format::Mp3,
            _ => return Err("path : extension .mp4, .gif ou .mp3 attendue.".into()),
        };
        if path.exists() && !flag(a, "overwrite") { return Err(format!("{} existe déjà : overwrite pour le remplacer.", path.display())); }
        let total = self.project.duration();
        if !(total > 0.0) { return Err("La timeline est vide : rien à exporter.".into()); }
        let quality = match opt_str(a, "quality")? {
            None => Quality::Standard,
            Some(q) => [Quality::Rapide, Quality::Standard, Quality::Haute].into_iter().find(|x| format!("{x:?}").eq_ignore_ascii_case(q.trim()))
                .ok_or("quality : Rapide, Standard ou Haute.")?,
        };
        let height = match a.get("height") {
            None | Some(Value::Null) => 0,
            Some(v) => v.as_u64().filter(|h| *h <= 4320).ok_or("height : entier de 0 à 4320.")? as u32,
        };
        let (s, e) = (opt_time(a, "start")?, opt_time(a, "end")?);
        let range = if s.is_none() && e.is_none() { None } else {
            let (s, e) = (s.unwrap_or(0.0), e.unwrap_or(total).min(total));
            if !(e - s > 0.05) { return Err(format!("Partie vide : start doit précéder end (le montage dure {} s).", secs(total))); }
            Some((s, e))
        };
        let settings = ExportSettings { height, quality, format, range, loudness: flag(a, "loudness"), gpu: a.get("gpu").and_then(|v| v.as_bool()).unwrap_or(true) };
        self.pause();
        let p = self.project.clone();
        let job = guard(|| ExportJob::start(&p, &path, &settings))?;
        self.export_settings = settings;
        self.export = Some(ExportUi::Running { job: Some(job), out: path.clone(), cancelled: false, error: None, started: Instant::now() });
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        Ok((format!("export lancé : {name}"), json!({ "file": path, "state": "running" })))
    }

    /* ---- window ---- */

    /// « Lien IA » window: state of the link, how to connect Claude, what the AI did lately.
    pub(super) fn lien_window(&mut self, ctx: &Context) {
        if !self.lien_open { return; }
        let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "Raccord.exe".into());
        let desktop = crate::lien::desktop_config(&exe);
        let code = crate::lien::claude_code_command(&exe);
        let mut close = false;
        let mut copied = None;
        let modal = egui::Modal::new(Id::new("lien_modal"))
            .frame(egui::Frame::new().fill(theme::BG2).corner_radius(CornerRadius::same(12)).inner_margin(20).stroke(Stroke::new(1.0, theme::BORDER)))
            .show(ctx, |ui| {
                ui.set_width(600.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(icon::LINK).font(theme::icon_font(18.0)).color(theme::ACCENT));
                    ui.label(egui::RichText::new("Lien IA (MCP)").font(theme::semibold(18.0)));
                });
                ui.add_space(theme::S2);
                ui.label(egui::RichText::new("Une IA comme Claude peut piloter ce montage : importer des fichiers, placer et couper les clips, \
                    ajouter titres, transitions et effets, regarder une image du résultat et exporter. Chaque action s’affiche ici et s’annule avec Ctrl+Z.").color(theme::TEXT_DIM));
                ui.add_space(theme::S3);
                ui.horizontal(|ui| {
                    let (col, text) = match (&self.link, self.ai_enabled) {
                        (Some(l), true) => (theme::SUCCESS, format!("Prêt · port {}", l.port)),
                        (Some(_), false) => (theme::TEXT_FAINT, "Coupé : l’IA ne peut rien faire".to_string()),
                        (None, _) => (theme::DANGER, "Indisponible : une autre copie de Raccord utilise déjà le lien".to_string()),
                    };
                    let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), egui::Sense::hover());
                    ui.painter().circle_filled(r.center(), 4.5, col);
                    ui.label(egui::RichText::new(text).color(theme::TEXT));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        theme::pill_toggle(ui, &mut self.ai_enabled, "Autoriser l’IA")
                            .on_hover_text("Coupé : l’IA reçoit un refus à chaque demande. Il se rallume au prochain lancement de Raccord.");
                    });
                });
                ui.add_space(theme::S3);
                let code_block = |ui: &mut egui::Ui, text: &str, copied: &mut Option<String>| {
                    egui::Frame::new().fill(theme::BG0).corner_radius(CornerRadius::same(theme::R_SM)).inner_margin(10).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_top(|ui| {
                            // The text wraps before the button instead of running under it.
                            let w = (ui.available_width() - theme::button_width(ui, Some(icon::COPY), "Copier", false) - theme::S3).max(120.0);
                            ui.allocate_ui(vec2(w, 0.0), |ui| {
                                ui.set_width(w);
                                ui.add(egui::Label::new(egui::RichText::new(text).font(FontId::monospace(12.0)).color(theme::ACCENT_HI)).wrap());
                            });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                                if theme::button(ui, Some(icon::COPY), "Copier", false, true).clicked() { *copied = Some(text.to_string()); }
                            });
                        });
                    });
                };
                theme::caption(ui, "Claude Desktop");
                ui.label(egui::RichText::new("Paramètres › Développeur › Modifier la configuration, puis collez ceci dans le fichier ouvert \
                    (s’il contient déjà « mcpServers », ajoutez seulement l’entrée « raccord ») :").color(theme::TEXT_DIM));
                ui.add_space(4.0);
                code_block(ui, &desktop, &mut copied);
                ui.add_space(theme::S2);
                theme::caption(ui, "Claude Code");
                ui.label(egui::RichText::new("Dans un terminal :").color(theme::TEXT_DIM));
                ui.add_space(4.0);
                code_block(ui, &code, &mut copied);
                ui.add_space(theme::S2);
                ui.label(egui::RichText::new("Redémarrez ensuite l’application IA. Exemple de demande : « Mets les vidéos du dossier Vacances bout à bout \
                    avec un fondu entre chaque plan et un titre au début. » Raccord doit rester ouvert.").small().color(theme::TEXT_FAINT));
                if !self.ai_log.is_empty() {
                    ui.add_space(theme::S3);
                    theme::caption(ui, "Dernières actions de l’IA");
                    for e in self.ai_log.iter().rev() {
                        let s = e.at.elapsed().as_secs();
                        let when = if s < 60 { "à l’instant".to_string() } else if s < 3600 { format!("il y a {} min", s / 60) } else { format!("il y a {} h", s / 3600) };
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(when).small().color(theme::TEXT_FAINT));
                            ui.label(egui::RichText::new(&e.text).color(theme::TEXT));
                        });
                    }
                }
                ui.add_space(theme::S3);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::button(ui, None, "Fermer", true, true).clicked() { close = true; }
                });
            });
        if let Some(t) = copied {
            ctx.copy_text(t);
            self.toasts.ok("Copié dans le presse-papiers.");
        }
        if close || modal.should_close() { self.lien_open = false; }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lien::tool_names;

    fn call(app: &mut App, tool: &str, args: Value) -> Result<Value, String> {
        let r = match app.answer(Request::Tool(tool.into(), args)) {
            Answer::Json(v) => Ok(v),
            Answer::Error(e) => Err(e),
            Answer::Project(..) | Answer::Image(..) => panic!("réponse inattendue"),
        };
        // The step is already in the history: the next frame must not open another one.
        assert!(!app.modified && app.snapshot.is_none(), "{tool}");
        r
    }

    /// A call that comes while the user drags waits for the release (5 s at most), so the user's
    /// gesture stays one undo step; the AI's edit is then autosaved like the user's own.
    #[test]
    fn ai_waits_for_the_users_gesture() {
        let mut app = App::headless();
        let ctx = Context::default();
        let (tx, rx) = std::sync::mpsc::channel();
        app.link = Some(crate::lien::Link { port: 0, rx });
        app.autosave = true;
        let send = |req: Request| {
            let (rtx, rrx) = std::sync::mpsc::channel();
            tx.send(crate::lien::Call { req, reply: rtx }).unwrap();
            rrx
        };
        let dragging = Some(super::manip::PreviewDrag::Move { id: 1, x: 0.0, y: 0.0, end: None });
        let reply = send(Request::Tool("add_marker".into(), json!({ "time": 1 })));
        app.preview_drag = dragging;
        app.poll_link(&ctx);
        assert!(reply.try_recv().is_err() && app.project.markers.is_empty(), "attend la fin du geste");
        app.preview_drag = None;
        app.poll_link(&ctx);
        assert!(matches!(reply.try_recv(), Ok(Answer::Json(_))));
        assert_eq!(app.project.markers.len(), 1);
        assert!(app.autosave_due.is_some() && app.unsaved_autosave && !app.modified && app.history.can_undo());
        // A release the window never saw delays the AI 5 s at most.
        let reply = send(Request::Tool("add_marker".into(), json!({ "time": 2 })));
        app.preview_drag = dragging;
        app.poll_link(&ctx);
        assert!(reply.try_recv().is_err());
        app.ai_queue[0].0 -= Duration::from_secs(6);
        app.poll_link(&ctx);
        assert!(matches!(reply.try_recv(), Ok(Answer::Json(_))));
        assert_eq!(app.project.markers.len(), 2);
        app.autosave = false;
    }

    fn media(name: &str, kind: MediaType, duration: f64) -> Media {
        Media { id: 0, name: name.into(), path: PathBuf::from(format!(r"C:\essai\{name}")), kind, duration, width: if kind == MediaType::Audio { 0 } else { 1920 },
            height: if kind == MediaType::Audio { 0 } else { 1080 }, has_audio: kind != MediaType::Image }
    }

    fn clip_of(app: &App, id: u64) -> Clip { let (ti, ci) = find_clip(&app.project, id).unwrap(); app.project.tracks[ti].clips[ci].clone() }

    /// The tools edit the montage through the same rules as the mouse, refuse what the user could not
    /// do (locked track, overlap, unknown field) without changing anything, and each change is one
    /// undo step.
    #[test]
    fn ai_edits_are_undoable_steps() {
        let mut app = App::headless();
        let r = app.answer(Request::AddMedia(vec![Ok(media("plage.mp4", MediaType::Video, 10.0)), Ok(media("musique.mp3", MediaType::Audio, 30.0)), Err(r"C:\x.mp4 : introuvable".into())], false));
        let Answer::Json(v) = r else { panic!() };
        assert_eq!(v["media"].as_array().unwrap().len(), 2);
        assert_eq!(v["errors"].as_array().unwrap().len(), 1);
        let (vid, aud) = (v["media"][0]["id"].as_u64().unwrap(), v["media"][1]["id"].as_u64().unwrap());
        let mut steps = 1;
        let c1 = call(&mut app, "add_clip", json!({ "media_id": vid })).unwrap();
        assert_eq!((c1["track"].as_str(), c1["start"].as_f64(), c1["end"].as_f64()), (Some("V1"), Some(0.0), Some(10.0)));
        let c2 = call(&mut app, "add_clip", json!({ "media_id": vid })).unwrap();
        assert_eq!(c2["start"].as_f64(), Some(10.0), "à la fin de la piste");
        let a1 = call(&mut app, "add_clip", json!({ "media_id": aud })).unwrap();
        assert_eq!(a1["track"], "A1");
        assert!(call(&mut app, "add_clip", json!({ "media_id": aud, "track": "V2" })).unwrap_err().contains("piste audio"));
        steps += 3;
        let (id1, id2) = (c1["clip_id"].as_u64().unwrap(), c2["clip_id"].as_u64().unwrap());
        let t = call(&mut app, "set_transition", json!({ "clip_id": id1, "kind": "Fade", "duration": 0.5 })).unwrap();
        assert_eq!((t["active"].as_bool(), t["duration"].as_f64()), (Some(true), Some(0.5)));
        steps += 1;
        // Merge: only the given fields change, values are clamped.
        let u = call(&mut app, "update_clip", json!({ "clip_id": id2, "changes": { "volume": 9, "effects": { "brightness": 0.2 } } })).unwrap();
        assert_eq!((u["volume"].as_f64(), u["effects"]["brightness"].as_f64()), (Some(4.0), Some(0.2)));
        assert_eq!(clip_of(&app, id2).effects.contrast, 1.0);
        steps += 1;
        let before = serde_json::to_string(&app.project).unwrap();
        let hist = app.history.undo.len();
        let e = call(&mut app, "update_clip", json!({ "clip_id": id2, "changes": { "volum": 1, "effects": { "brigthness": 1 } } })).unwrap_err();
        assert!(e.contains("volum") && e.contains("effects.brigthness"), "{e}");
        assert!(call(&mut app, "update_clip", json!({ "clip_id": id2, "changes": { "start": 5 } })).unwrap_err().contains("chevaucherait"));
        assert!(call(&mut app, "update_clip", json!({ "clip_id": id2, "changes": { "title": { "content": "x" } } })).unwrap_err().contains("pas un titre"));
        assert!(call(&mut app, "update_clip", json!({ "clip_id": id2, "changes": { "volume": "fort" } })).unwrap_err().contains("invalide"));
        assert!(call(&mut app, "move_clip", json!({ "clip_id": id2, "start": 3 })).unwrap_err().contains("Début libre le plus proche : 10,00 s"));
        assert!(call(&mut app, "move_clip", json!({ "clip_id": id2, "track": "A1" })).unwrap_err().contains("type"));
        assert!(call(&mut app, "update_clip", json!({ "clip_id": 999, "changes": { "volume": 1 } })).unwrap_err().contains("introuvable"));
        assert_eq!(serde_json::to_string(&app.project).unwrap(), before, "un refus ne change rien");
        assert_eq!(app.history.undo.len(), hist);
        // Options created from nothing get usable values; duration changes the source out point.
        let u = call(&mut app, "update_clip", json!({ "clip_id": id2, "changes": { "motion": { "end_scale": 1.5 }, "duration": 4, "effects": { "key": { "similarity": 0.3 } } } })).unwrap();
        let c = clip_of(&app, id2);
        assert_eq!(c.motion.map(|m| (m.end_scale, m.end_x, m.ease)), Some((1.5, 0.0, Ease::InOut)));
        assert_eq!(c.effects.key.map(|k| (k.color, k.similarity)), Some((ChromaKey::GREEN, 0.3)));
        assert!((c.duration() - 4.0).abs() < 1e-9 && u["end"].as_f64() == Some(14.0));
        steps += 1;
        let m = call(&mut app, "move_clip", json!({ "clip_id": id2, "start": 20 })).unwrap();
        assert_eq!(m["start"].as_f64(), Some(20.0));
        let s = call(&mut app, "split_clip", json!({ "clip_id": id2, "time": 22 })).unwrap();
        let right = s["right"].as_u64().unwrap();
        assert!(call(&mut app, "split_clip", json!({ "clip_id": id2, "time": 50 })).unwrap_err().contains("pas à l’intérieur"));
        call(&mut app, "delete_clip", json!({ "clip_id": right, "ripple": true })).unwrap();
        steps += 3;
        let ti = call(&mut app, "add_title", json!({ "text": "Bonjour", "start": 1, "style": "bas de page" })).unwrap();
        assert_eq!((ti["track"].as_str(), ti["start"].as_f64(), ti["end"].as_f64()), (Some("V2"), Some(1.0), Some(6.0)));
        let tc = clip_of(&app, ti["clip_id"].as_u64().unwrap());
        assert!(tc.y > 0.0 && tc.title.as_ref().unwrap().content == "Bonjour");
        call(&mut app, "apply_effect", json!({ "clip_id": id1, "preset": "noir et blanc" })).unwrap();
        // Names match in both languages, whatever the interface shows.
        crate::i18n::with(true, || {
            call(&mut app, "apply_effect", json!({ "clip_id": id1, "preset": "noir et blanc" })).unwrap();
            call(&mut app, "apply_effect", json!({ "clip_id": id1, "preset": "Black and white" })).unwrap();
        });
        steps += 2;
        assert!(clip_of(&app, id1).effects.grayscale);
        call(&mut app, "set_format", json!({ "width": 1080, "height": 1920 })).unwrap();
        assert!(call(&mut app, "set_format", json!({ "width": 1081 })).is_err());
        call(&mut app, "add_marker", json!({ "time": 2.5 })).unwrap();
        steps += 4;
        // Reading and moving the playhead are not steps.
        let p = call(&mut app, "get_project", json!({})).unwrap();
        assert_eq!(p["tracks"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect::<Vec<_>>(), ["V2", "V1", "A1", "A2"]);
        let first = &p["tracks"][1]["clips"][0];
        // The next clip moved away: the transition stays on the clip but no longer plays.
        assert_eq!((first["kind"].as_str(), first["name"].as_str(), first["transition"]["active"].as_bool()), (Some("video"), Some("plage.mp4"), Some(false)));
        assert!(first.get("volume").is_none() && first.get("opacity").is_none(), "valeurs par défaut omises : {first}");
        assert_eq!(first["effects"], json!({ "grayscale": true }));
        call(&mut app, "seek", json!({ "time": 3 })).unwrap();
        assert_eq!(app.playhead, 3.0);
        assert_eq!(app.history.undo.len(), steps);
        // A locked track refuses.
        app.project.tracks[1].locked = true;
        assert!(call(&mut app, "update_clip", json!({ "clip_id": id1, "changes": { "volume": 0.5 } })).unwrap_err().contains("verrouillée"));
        assert!(call(&mut app, "split_clip", json!({ "time": 2 })).is_ok(), "les pistes non verrouillées sont coupées (le titre)");
        app.project.tracks[1].locked = false;
        steps += 1;
        // Undo everything, one step at a time.
        for _ in 0..steps { call(&mut app, "undo", json!({})).unwrap(); }
        assert!(app.project.media.is_empty() && app.project.tracks.iter().all(|t| t.clips.is_empty()));
        assert!(call(&mut app, "undo", json!({})).unwrap_err().contains("Rien"));
        call(&mut app, "redo", json!({})).unwrap();
        assert_eq!(app.project.media.len(), 2);
        // Every tool of the list reaches the window (pictures and imports run on the link thread).
        for n in tool_names() {
            if matches!(n, "get_frame" | "import_media" | "screenshot_window") { continue; }
            if let Err(e) = call(&mut app, n, json!({})) { assert!(!e.contains("inconnu"), "{n} : {e}"); }
        }
        // Switched off by the user: everything is refused.
        app.ai_enabled = false;
        assert!(call(&mut app, "get_project", json!({})).unwrap_err().contains("coupé"));
    }

    /// Saving and exporting refuse to overwrite files and wrong formats; an export started by the AI
    /// runs to the end and its progress shows in get_project.
    #[test]
    fn ai_save_and_export() {
        let dir = std::env::temp_dir().join(format!("raccord-ia-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = App::headless();
        assert!(call(&mut app, "save_project", json!({})).unwrap_err().contains("pas encore de fichier"));
        assert!(call(&mut app, "save_project", json!({ "path": "relatif.json" })).is_err());
        let proj = dir.join("projet.json");
        call(&mut app, "save_project", json!({ "path": proj.to_str().unwrap() })).unwrap();
        assert!(proj.is_file() && app.project_path.as_deref() == Some(proj.as_path()));
        call(&mut app, "save_project", json!({})).unwrap();
        let other = dir.join("autre.json");
        std::fs::write(&other, "{}").unwrap();
        assert!(call(&mut app, "save_project", json!({ "path": other.to_str().unwrap() })).unwrap_err().contains("existe déjà"));
        let out = dir.join("film.mp4");
        assert!(call(&mut app, "export_video", json!({ "path": out.to_str().unwrap() })).unwrap_err().contains("vide"));
        // One red picture, 1 s, in a small format.
        let png = dir.join("rouge.png");
        image::RgbImage::from_pixel(64, 36, image::Rgb([220, 30, 30])).save(&png).unwrap();
        let mut m = media("rouge.png", MediaType::Image, 0.0);
        (m.path, m.width, m.height) = (png.clone(), 64, 36);
        let Answer::Json(v) = app.answer(Request::AddMedia(vec![Ok(m)], true)) else { panic!() };
        let clip = v["media"][0]["clip_id"].as_u64().unwrap();
        call(&mut app, "update_clip", json!({ "clip_id": clip, "changes": { "duration": 1 } })).unwrap();
        call(&mut app, "set_format", json!({ "width": 320, "height": 180 })).unwrap();
        assert!(call(&mut app, "export_video", json!({ "path": dir.join("film.avi").to_str().unwrap() })).unwrap_err().contains("extension"));
        std::fs::write(&out, b"ancien").unwrap();
        assert!(call(&mut app, "export_video", json!({ "path": out.to_str().unwrap() })).unwrap_err().contains("existe déjà"));
        assert!(call(&mut app, "export_video", json!({ "path": out.to_str().unwrap(), "overwrite": true, "start": 0.8, "end": 0.8 })).unwrap_err().contains("Partie vide"));
        call(&mut app, "export_video", json!({ "path": out.to_str().unwrap(), "overwrite": true, "quality": "rapide" })).unwrap();
        assert!(call(&mut app, "export_video", json!({ "path": dir.join("b.mp4").to_str().unwrap() })).unwrap_err().contains("déjà en cours")
            || matches!(app.ai_export_status().unwrap()["state"].as_str(), Some("done")));
        let t0 = Instant::now();
        let state = loop {
            let p = call(&mut app, "get_project", json!({})).unwrap();
            let s = p["export"]["state"].as_str().unwrap().to_string();
            if s != "running" || t0.elapsed() > Duration::from_secs(90) { break p["export"].clone(); }
            std::thread::sleep(Duration::from_millis(100));
        };
        assert_eq!(state["state"], "done", "{state}");
        assert!(std::fs::metadata(&out).unwrap().len() > 1000);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
