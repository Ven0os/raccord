#![allow(deprecated)]
//! Main window: top bar, library, preview + transport, inspector, timeline, dialogs.
use crate::audio::AudioPlayer;
use crate::export::{ExportJob, ExportSettings, ExportState, Format, Quality};
use crate::library::{self, Library, Tab};
use crate::media::{self, Frame};
use crate::model::{Clip, EffectPreset, Media, MediaType, Project, Shape, ShapeKind, Title, Track, TrackKind, Transition, TransitionKind};
use crate::preview::Preview;
use crate::recorder::{RecordOptions, Recorder};
use crate::theme::{self, Toasts, icon};
use crate::timeline::{self, Timeline, find_clip, format_timecode};
use crate::ui_types::DragPayload;
use eframe::egui::{self, Align2, Color32, ColorImage, Context, CornerRadius, Event, FontId, Id, Key, Modifiers, Rect, Stroke, TextureHandle, TextureOptions, pos2, vec2};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod ia;
mod jobs;
mod manip;
mod palette;

pub const APP_NAME: &str = "Raccord";
/// Set to any value: the app neither reads nor writes the autosave and the recent projects (tests).
pub const NO_STATE_ENV: &str = "RACCORD_SANS_ETAT";
/// Initial window size (points).
const WINDOW_SIZE: [f32; 2] = [1440.0, 880.0];

pub const RESOLUTIONS: [(u32, u32, &str); 5] = [
    (1920, 1080, "1920 × 1080 (16:9)"),
    (1280, 720, "1280 × 720 (16:9)"),
    (3840, 2160, "3840 × 2160 (4K)"),
    (1080, 1920, "1080 × 1920 (vertical)"),
    (1080, 1080, "1080 × 1080 (carré)"),
];
pub const FPS: [u32; 5] = [24, 25, 30, 50, 60];
/// Length of a freeze frame inserted at the playhead.
pub const FREEZE_SECONDS: f64 = 2.0;

/* ---------------- helpers ---------------- */

/// Run engine code, turning a panic into an error (engine bugs must not kill the UI).
pub fn guard<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err(crate::i18n::t("erreur interne", "internal error").into()))
}

pub fn frame_to_image(f: &Frame) -> ColorImage {
    let (w, h) = (f.width.max(1) as usize, f.height.max(1) as usize);
    if f.rgba.len() != w * h * 4 { return ColorImage::filled([w, h], Color32::TRANSPARENT); }
    // An opaque frame (most video) is premultiplied already: no per-pixel conversion.
    if f.rgba.chunks_exact(4).all(|p| p[3] == 255) { ColorImage::from_rgba_premultiplied([w, h], &f.rgba) } else { ColorImage::from_rgba_unmultiplied([w, h], &f.rgba) }
}

fn local_base() -> PathBuf { media::data_base() }

/// %LOCALAPPDATA%\Raccord\<sub> (created).
pub fn data_dir(sub: &str) -> PathBuf {
    let d = local_base().join(APP_NAME).join(sub);
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn autosave_path() -> PathBuf { local_base().join(APP_NAME).join("autosave.json") }
/// Autosave of the app's former name (migration source).
fn legacy_autosave_path() -> PathBuf { local_base().join(crate::i18n::t("Montage", "Edit")).join("autosave.json") }

/// Length of the recent projects list.
const RECENT_MAX: usize = 8;
/// What this version adds and fixes, shown once after an update (NOUVEAUTES.md, also the release notes).
pub const PATCH_NOTES: &str = include_str!("../NOUVEAUTES.md");
pub const PATCH_NOTES_EN: &str = include_str!("../WHATS_NEW.md");
/// Last version whose notes were shown.
fn seen_path() -> PathBuf { local_base().join(APP_NAME).join("version_vue.txt") }

/// The notes as (section title, items); lines that are neither a "## " title nor a "- " item are skipped.
pub fn parse_notes(s: &str) -> Vec<(String, Vec<String>)> {
    let mut v: Vec<(String, Vec<String>)> = vec![];
    for l in s.lines().map(str::trim) {
        if let Some(t) = l.strip_prefix("## ") { v.push((t.to_string(), vec![])); }
        else if let (Some(i), Some(last)) = (l.strip_prefix("- "), v.last_mut()) { last.1.push(i.to_string()); }
    }
    v.retain(|(_, items)| !items.is_empty());
    v
}

fn recents_path() -> PathBuf { local_base().join(APP_NAME).join("recents.json") }
fn load_recents() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_to_string(recents_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    v.truncate(RECENT_MAX);
    v
}

/// Puts `p` first in the recent projects, once (Windows paths ignore case), keeping at most `RECENT_MAX`.
fn push_recent(list: &mut Vec<PathBuf>, p: &Path) {
    let key = |q: &Path| q.to_string_lossy().to_lowercase();
    let k = key(p);
    list.retain(|q| key(q) != k);
    list.insert(0, p.to_path_buf());
    list.truncate(RECENT_MAX);
}

/// Autosave to load: Raccord's, else the old Montage one.
fn autosave_to_load(new: &Path, old: &Path) -> Option<PathBuf> {
    if new.exists() { Some(new.to_path_buf()) } else if old.exists() { Some(old.to_path_buf()) } else { None }
}

fn load_project(path: &Path) -> Result<Project, String> {
    let s = std::fs::read_to_string(path).map_err(|e| if crate::i18n::english() { format!("Cannot read: {e}") } else { format!("Lecture impossible : {e}") })?;
    serde_json::from_str(&s).map_err(|e| if crate::i18n::english() { format!("Invalid project: {e}") } else { format!("Projet invalide : {e}") })
}

fn write_project(path: &Path, p: &Project) -> Result<(), String> {
    if let Some(d) = path.parent() { let _ = std::fs::create_dir_all(d); }
    let s = serde_json::to_string_pretty(p).map_err(|e| e.to_string())?;
    std::fs::write(path, s).map_err(|e| if crate::i18n::english() { format!("Cannot write: {e}") } else { format!("Écriture impossible : {e}") })
}

fn stamp() -> String {
    let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    format!("{s}")
}

#[cfg(windows)]
fn open_path(p: &Path) { let _ = media::command("explorer").arg(p).spawn(); }
#[cfg(windows)]
fn reveal_path(p: &Path) { let _ = media::command("explorer").arg(format!("/select,{}", p.display())).spawn(); }
#[cfg(not(windows))]
fn open_path(p: &Path) { let _ = media::command("open").arg(p).spawn(); }
#[cfg(not(windows))]
fn reveal_path(p: &Path) { let _ = media::command("open").arg("-R").arg(p).spawn(); }

/* ---------------- pure edit helpers (unit tested) ---------------- */

/// Remove clip `id` and shift the later clips of its track left by its length.
pub fn ripple_delete(p: &mut Project, id: u64) -> bool {
    let Some((ti, ci)) = find_clip(p, id) else { return false };
    let c = p.tracks[ti].clips.remove(ci);
    let d = c.duration();
    for o in &mut p.tracks[ti].clips {
        if o.start >= c.end() - 1e-6 { o.start = (o.start - d).max(0.0); }
    }
    timeline::sort_track(p, ti);
    true
}

/// Removes the montage between `a` and `b` on every unlocked track (Premiere's lift and extract).
/// `close`: later clips and markers move left to close the gap (extract); otherwise the gap stays (lift).
/// Returns how many clips were removed.
pub fn remove_range(p: &mut Project, a: f64, b: f64, close: bool) -> usize {
    if b <= a { return 0; }
    let eps = 1e-6;
    let mut n = 0;
    for ti in 0..p.tracks.len() {
        if p.tracks[ti].locked { continue; }
        // Cut at both ends, so every clip is wholly inside or wholly outside the range.
        for t in [a, b] {
            let ids: Vec<u64> = p.tracks[ti].clips.iter().filter(|c| c.start < t - eps && c.end() > t + eps).map(|c| c.id).collect();
            for id in ids { p.split(id, t); }
        }
        let before = p.tracks[ti].clips.len();
        p.tracks[ti].clips.retain(|c| !(c.start >= a - eps && c.end() <= b + eps));
        n += before - p.tracks[ti].clips.len();
        if close { for c in &mut p.tracks[ti].clips { if c.start >= b - eps { c.start = (c.start - (b - a)).max(0.0); } } }
        timeline::sort_track(p, ti);
    }
    if close {
        p.markers.retain(|m| *m < a || *m > b);
        for m in &mut p.markers { if *m > b { *m -= b - a; } }
    }
    n
}

/// Opens a gap of `d` seconds at `t` on track `ti`: the clip under `t` is cut there and everything
/// from `t` on moves right (Premiere's insert edit).
pub fn insert_gap(p: &mut Project, ti: usize, t: f64, d: f64) {
    let eps = 1e-6;
    if let Some(id) = p.tracks[ti].clips.iter().find(|c| c.start < t - eps && c.end() > t + eps).map(|c| c.id) { p.split(id, t); }
    for c in &mut p.tracks[ti].clips { if c.start >= t - eps { c.start += d; } }
    timeline::sort_track(p, ti);
}

/// Track name for a new track of this kind: V3, A3...
pub fn new_track_name(p: &Project, kind: TrackKind) -> String {
    let pre = if kind == TrackKind::Video { "V" } else { "A" };
    (1..).map(|n| format!("{pre}{n}")).find(|n| !p.tracks.iter().any(|t| &t.name == n)).unwrap()
}

/// Adds a track. Video tracks go on top (index 0), audio tracks at the bottom. Returns its index.
pub fn add_track(p: &mut Project, kind: TrackKind) -> usize {
    let t = Track::new(&new_track_name(p, kind), kind);
    if kind == TrackKind::Video { p.tracks.insert(0, t); 0 } else { p.tracks.push(t); p.tracks.len() - 1 }
}

/// Removes a track unless it is the last of its kind.
pub fn remove_track(p: &mut Project, ti: usize) -> Result<(), String> {
    let Some(k) = p.tracks.get(ti).map(|t| t.kind) else { return Err(crate::i18n::t("Piste introuvable.", "Track not found.").into()) };
    if p.tracks.iter().filter(|t| t.kind == k).count() <= 1 {
        return Err(if k == TrackKind::Video { crate::i18n::t("Il faut garder au moins une piste vidéo.", "Keep at least one video track.").into() } else { crate::i18n::t("Il faut garder au moins une piste audio.", "Keep at least one audio track.").into() });
    }
    p.tracks.remove(ti);
    Ok(())
}

/// Sets the transition after clip `id` (1 s, clamped to both clip lengths). Returns false if the clip has no adjacent next clip.
pub fn set_transition(p: &mut Project, id: u64, kind: TransitionKind) -> Option<bool> {
    let (ti, ci) = find_clip(p, id)?;
    let tr = &p.tracks[ti];
    if tr.kind != TrackKind::Video { return None; }
    let a = &tr.clips[ci];
    let next = tr.clips.iter().find(|b| b.id != a.id && (b.start - a.end()).abs() < 1e-3).map(|b| b.duration());
    let d = 1.0f64.min(a.duration()).min(next.unwrap_or(f64::MAX));
    p.tracks[ti].clips[ci].transition = Some(Transition { kind, duration: d });
    Some(next.is_some())
}

/// Sets the in point (`out` false) or the out point at `t` (clamped to the montage). A point that
/// would end up on the wrong side of the other one removes that other one.
pub fn set_in_out(p: &mut Project, out: bool, t: f64) {
    let t = t.clamp(0.0, p.duration());
    if out {
        p.mark_out = Some(t);
        if p.mark_in.is_some_and(|a| a >= t) { p.mark_in = None; }
    } else {
        p.mark_in = Some(t);
        if p.mark_out.is_some_and(|b| b <= t) { p.mark_out = None; }
    }
}

/// Moves the sound of video clip `id` to a new clip on an audio track (same timing, speed, direction,
/// volume, fades and cleanup); the video clip becomes silent. Uses the first unlocked audio track with
/// room at that time, else adds one. Returns the new clip's id.
pub fn detach_audio(p: &mut Project, id: u64) -> Result<u64, String> {
    let (ti, ci) = find_clip(p, id).ok_or_else(|| crate::i18n::t("Clip introuvable.", "Clip not found.").to_string())?;
    let c = p.tracks[ti].clips[ci].clone();
    let has_sound = c.media_id.and_then(|m| p.media(m)).is_some_and(|m| m.kind == MediaType::Video && m.has_audio);
    if p.tracks[ti].kind != TrackKind::Video || !has_sound { return Err(crate::i18n::t("Seuls les clips vidéo avec du son ont un audio à détacher.", "Only video clips with sound have audio to detach.").into()); }
    if c.volume <= 0.0 { return Err(crate::i18n::t("Le son de ce clip est déjà coupé ou détaché.", "This clip's sound is already muted or detached.").into()); }
    let fits = |p: &Project, t: usize| (p.free_start(t, c.start, c.duration(), None) - c.start).abs() < 1e-6;
    let at = (0..p.tracks.len()).find(|&t| p.tracks[t].kind == TrackKind::Audio && !p.tracks[t].locked && fits(p, t))
        .unwrap_or_else(|| add_track(p, TrackKind::Audio));
    let nid = p.new_id();
    p.tracks[at].clips.push(Clip {
        id: nid, media_id: c.media_id, start: c.start, input: c.input, out: c.out, volume: c.volume, fade_in: c.fade_in, fade_out: c.fade_out,
        speed: c.speed, reverse: c.reverse, denoise: c.denoise, normalize: c.normalize, bass: c.bass, treble: c.treble, ..Default::default()
    });
    timeline::sort_track(p, at);
    if let Some((ti, ci)) = find_clip(p, id) {
        let v = &mut p.tracks[ti].clips[ci];
        v.volume = 0.0;
        (v.denoise, v.normalize, v.bass, v.treble) = (false, false, 0.0, 0.0);
    }
    Ok(nid)
}

/// Puts transition `kind` on every cut (two clips that touch) of the video tracks `editable` accepts.
/// An existing transition keeps its duration. Returns the number of cuts.
pub fn set_transition_all(p: &mut Project, kind: TransitionKind, editable: impl Fn(usize) -> bool) -> usize {
    let mut n = 0;
    for (ti, tr) in p.tracks.iter_mut().enumerate() {
        if tr.kind != TrackKind::Video || !editable(ti) { continue; }
        let ends: Vec<(u64, f64, f64)> = tr.clips.iter().map(|c| (c.id, c.start, c.duration())).collect();
        for c in &mut tr.clips {
            let Some(next) = ends.iter().find(|(id, s, _)| *id != c.id && (s - c.end()).abs() < 1e-3).map(|e| e.2) else { continue };
            let d = c.transition.map_or(1.0, |t| t.duration).min(c.duration()).min(next);
            c.transition = Some(Transition { kind, duration: d });
            n += 1;
        }
    }
    n
}

/// Insert a still clip at `t` on the track of clip `id`: splits it, shifts the right part (and everything after) by `len`.
pub fn insert_freeze(p: &mut Project, id: u64, t: f64, media: Media, len: f64) -> Option<u64> {
    let (ti, ci) = find_clip(p, id)?;
    let src = p.tracks[ti].clips[ci].clone();
    if !src.contains(t) { return None; }
    p.split(id, t);
    for c in &mut p.tracks[ti].clips {
        if c.start >= t - 1e-6 { c.start += len; }
    }
    let mid = media.id;
    p.media.push(media);
    let nid = p.new_id();
    let c = Clip {
        id: nid, media_id: Some(mid), start: t, input: 0.0, out: len, scale: src.scale, x: src.x, y: src.y, rotation: src.rotation,
        opacity: src.opacity, effects: src.effects, ..Default::default()
    };
    p.tracks[ti].clips.push(c);
    timeline::sort_track(p, ti);
    Some(nid)
}

/// True for clips whose picture does not move with time (images, titles, shapes): no source in/out.
fn is_still(p: &Project, c: &Clip) -> bool {
    c.is_visual_still() || c.media_id.and_then(|m| p.media(m)).is_none_or(|m| m.kind == MediaType::Image)
}

/// Ripple trim (Premiere's Q / W): removes the part of clip `id` before `t` (`head`) or after it,
/// and pulls the later clips of its track left by the removed length. The clip keeps its start.
pub fn ripple_trim(p: &mut Project, id: u64, t: f64, head: bool, min_dur: f64) -> bool {
    let Some((ti, ci)) = find_clip(p, id) else { return false };
    let still = is_still(p, &p.tracks[ti].clips[ci]);
    let c = &mut p.tracks[ti].clips[ci];
    if !(t > c.start + min_dur && t < c.end() - min_dur) { return false; }
    let old_end = c.end();
    let cut = if head { t - c.start } else { old_end - t };
    let src = cut * c.speed;
    // The head shows `input` (`out` when reversed); stills only have a length (`out`).
    let rev = c.reverse && !still;
    if still { c.out -= src; } else if head != rev { c.input += src; } else { c.out -= src; }
    c.fade_in = c.fade_in.min(c.duration());
    c.fade_out = c.fade_out.min(c.duration());
    let id = c.id;
    for o in &mut p.tracks[ti].clips {
        if o.id != id && o.start >= old_end - 1e-6 { o.start = (o.start - cut).max(0.0); }
    }
    timeline::sort_track(p, ti);
    true
}

/// Every clip start / end of the project (and 0), sorted, without duplicates.
pub fn edit_points(p: &Project) -> Vec<f64> {
    let mut v: Vec<f64> = std::iter::once(0.0).chain(p.tracks.iter().flat_map(|t| &t.clips).flat_map(|c| [c.start, c.end()])).collect();
    v.sort_by(f64::total_cmp);
    v.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    v
}

/// Next (or previous) edit point strictly after (before) `t`, `eps` apart.
pub fn next_edit(p: &Project, t: f64, forward: bool, eps: f64) -> Option<f64> {
    let pts = edit_points(p);
    if forward { pts.into_iter().find(|&x| x > t + eps) } else { pts.into_iter().rev().find(|&x| x < t - eps) }
}

/// Splits every clip under `t` on unlocked tracks. Returns the ids of the right parts.
pub fn split_all(p: &mut Project, t: f64) -> Vec<u64> {
    let ids: Vec<u64> = p.tracks.iter().filter(|tr| !tr.locked).flat_map(|tr| &tr.clips).filter(|c| c.contains(t)).map(|c| c.id).collect();
    ids.into_iter().filter_map(|id| p.split(id, t)).collect()
}

/// Moves clip `id` by `dt` seconds if it still fits on its track without overlap.
pub fn nudge_clip(p: &mut Project, id: u64, dt: f64) -> bool {
    let Some((ti, ci)) = find_clip(p, id) else { return false };
    let c = &p.tracks[ti].clips[ci];
    let (want, dur) = (c.start + dt, c.duration());
    if want < -1e-9 { return false; }
    let want = want.max(0.0);
    let fits = p.tracks[ti].clips.iter().filter(|o| o.id != id).all(|o| want + dur <= o.start + 1e-6 || want >= o.end() - 1e-6);
    if !fits { return false; }
    p.tracks[ti].clips[ci].start = want;
    timeline::sort_track(p, ti);
    true
}

/// Adds the cues as title clips on a new video track on top. Returns (track index, clip count).
pub fn add_subtitles(p: &mut Project, cues: &[crate::subtitles::Cue]) -> (usize, usize) {
    let presets = library::title_presets();
    let pr = presets.iter().find(|t| t.name == "Sous-titre").unwrap_or(&presets[0]);
    let (style, y) = (pr.title.clone(), pr.y * p.height as f32);
    let ti = add_track(p, TrackKind::Video);
    p.tracks[ti].name = crate::i18n::t("Sous-titres", "Subtitles").into();
    let min = 1.0 / p.fps.max(1) as f64;
    let mut n = 0;
    for cue in cues {
        if cue.end - cue.start < min { continue; }
        let id = p.new_id();
        let mut t = style.clone();
        t.content = cue.text.clone();
        p.tracks[ti].clips.push(Clip { id, start: cue.start, out: cue.end - cue.start, title: Some(t), y, ..Default::default() });
        n += 1;
    }
    timeline::sort_track(p, ti);
    (ti, n)
}

/* ---------------- export presets ---------------- */

/// (name, description, format, height, quality).
pub const EXPORT_PRESETS: [(&str, &str, Format, u32, Quality); 7] = [
    ("YouTube 1080p", "MP4 · 1080p · haute qualité", Format::Mp4, 1080, Quality::Haute),
    ("TikTok · Reels · Shorts", "MP4 · vertical 1080 × 1920 · haute qualité", Format::Mp4, 1920, Quality::Haute),
    ("Web léger", "MP4 · 720p · standard", Format::Mp4, 720, Quality::Standard),
    ("Master 4K", "MP4 · 2160p · haute qualité", Format::Mp4, 2160, Quality::Haute),
    ("Brouillon", "MP4 · 480p · rapide", Format::Mp4, 480, Quality::Rapide),
    ("GIF court", "GIF · 480p", Format::Gif, 480, Quality::Standard),
    ("Podcast", "MP3 · son seul", Format::Mp3, 0, Quality::Standard),
];

/// Keyboard shortcuts shown in the help window (key, action).
pub const SHORTCUTS: &[(&str, &str)] = &[
    ("Ctrl+K", "chercher une action par son nom et la lancer"),
    ("Espace / K / J / L", "lecture-pause / pause / lecture arrière / avant (appuyez encore : 2×, 4×, 8×)"),
    ("S / Maj+S", "scinder le clip / scinder toutes les pistes"),
    ("Q / W", "couper le début / la fin du clip jusqu’à la tête de lecture et resserrer"),
    ("Suppr / Maj+Suppr", "supprimer / supprimer et resserrer la piste"),
    ("Ctrl+C / Ctrl+V / Ctrl+D", "copier / coller à la tête de lecture / dupliquer"),
    ("Ctrl+R", "inverser le clip (lecture à l’envers)"),
    ("Ctrl+L", "détacher l’audio du clip vidéo sur une piste audio"),
    ("Clic droit sur un clip", "menu du clip : scinder, dupliquer, détacher l’audio…"),
    ("Coin haut d’un clip", "glisser : fondu d’entrée (à gauche) ou de sortie (à droite)"),
    ("Image dans l’aperçu", "clic : sélectionner · glisser : déplacer (Maj : sans aimant) · coin : agrandir"),
    ("F", "arrêt sur image (2 s)"),
    ("I / O · Maj+X", "point d’entrée / de sortie · effacer les deux"),
    ("Maj+I / Maj+O", "aller au point d’entrée / de sortie"),
    ("; / '", "retirer entre entrée et sortie (garder le trou) / extraire (refermer)"),
    ("Ctrl+Alt+V", "coller les attributs du clip copié : effets, cadrage, opacité, son"),
    ("M / Maj+M · , / .", "ajouter / retirer un marqueur · marqueur précédent / suivant"),
    ("Flèche haut / bas", "point de montage précédent / suivant"),
    ("Flèches (Maj : une seconde)", "une image en arrière / en avant"),
    ("Alt + flèches", "décaler le clip sélectionné d’une image"),
    ("+ / - · Maj+Z", "zoom de la timeline · afficher tout le montage"),
    ("N", "activer / couper le magnétisme"),
    ("G", "grille de cadrage : tiers, centre, zones de sécurité"),
    ("Origine / Fin", "début / fin"),
    ("Ctrl+Z / Ctrl+Y", "annuler / rétablir"),
    ("Ctrl+S / Ctrl+Maj+S / Ctrl+O", "enregistrer / enregistrer sous / ouvrir"),
    ("Ctrl+I / Ctrl+E", "importer / exporter"),
    ("Ctrl+A", "sélectionner tous les clips · Ctrl+clic ou rectangle : plusieurs clips"),
    ("F1", "cette aide"),
];

/* ---------------- undo history ---------------- */

#[derive(Default)]
pub struct History { undo: Vec<Project>, redo: Vec<Project> }
impl History {
    pub fn push(&mut self, before: Project) {
        self.undo.push(before);
        if self.undo.len() > 200 { self.undo.remove(0); }
        self.redo.clear();
    }
    pub fn undo(&mut self, cur: Project) -> Option<Project> {
        let p = self.undo.pop()?;
        self.redo.push(cur);
        Some(p)
    }
    pub fn redo(&mut self, cur: Project) -> Option<Project> {
        let p = self.redo.pop()?;
        self.undo.push(cur);
        Some(p)
    }
    pub fn can_undo(&self) -> bool { !self.undo.is_empty() }
    pub fn can_redo(&self) -> bool { !self.redo.is_empty() }
    pub fn clear(&mut self) { self.undo.clear(); self.redo.clear(); }
}

/* ---------------- workers ---------------- */

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DialogKind { Import, Open, SaveAs, Export(Format), Still, Subtitles }

pub enum Done {
    Probe(u64, PathBuf, Result<Media, String>),
    /// Thumbnail of a media: (id, file, picture). The file tells a late answer for an id reused by
    /// another project apart.
    Thumb(u64, PathBuf, Result<Frame, String>),
    Wave(u64, PathBuf, Result<Frame, String>),
    Title(u64, Title, u32, u32, Option<Frame>),
    Dialog(DialogKind, Vec<PathBuf>),
    Saved(PathBuf, Result<(), String>),
    /// Freeze frame written: (clip, time, media).
    Freeze(u64, f64, Result<Media, String>),
    Still(PathBuf, Result<(), String>),
    Mics(Vec<String>),
    Recorded(Result<PathBuf, String>),
    /// Programs that cannot be run (ffmpeg, ffprobe).
    Tools(Vec<&'static str>),
    /// Answer of the update check.
    /// (asked by the user, answer).
    Update(bool, Result<Option<crate::update::Release>, String>),
    /// The update was downloaded and its installer started (or it failed).
    UpdateInstalled(Result<(), String>),
    /// Background colour read from a clip's picture: (clip, media file, colour).
    KeyColor(u64, PathBuf, Result<[u8; 3], String>),
}

type Job = Box<dyn FnOnce() -> Done + Send>;

/// Background jobs of the app (probing, thumbnails, waveforms, titles, dialogs, saving).
/// Preview frames have their own latest-only workers (preview.rs).
pub struct Workers {
    jobs: Sender<Job>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
    ctx: Context,
    pending: Arc<AtomicUsize>,
}

impl Workers {
    fn new(ctx: Context) -> Self {
        let (jobs, jrx) = channel::<Job>();
        let (tx, rx) = channel();
        let jrx = Arc::new(Mutex::new(jrx));
        let pending = Arc::new(AtomicUsize::new(0));
        for _ in 0..3 {
            let (jrx, tx, ctx, pending) = (jrx.clone(), tx.clone(), ctx.clone(), pending.clone());
            std::thread::spawn(move || loop {
                let job = match jrx.lock().unwrap().recv() { Ok(j) => j, Err(_) => return };
                let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                if let Ok(d) = done { let _ = tx.send(d); }
                pending.fetch_sub(1, Ordering::AcqRel);
                ctx.request_repaint();
            });
        }
        Self { jobs, tx, rx, ctx, pending }
    }

    fn submit(&self, f: impl FnOnce() -> Done + Send + 'static) {
        self.pending.fetch_add(1, Ordering::AcqRel);
        let _ = self.jobs.send(Box::new(f));
    }

    /// Runs `f` on its own thread (long waits: dialogs, recorder stop).
    fn spawn(&self, f: impl FnOnce() -> Done + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            if let Ok(d) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) { let _ = tx.send(d); }
            ctx.request_repaint();
        });
    }

    pub fn idle(&self) -> bool { self.pending.load(Ordering::Acquire) == 0 }

    pub fn probe(&self, path: PathBuf, id: u64) {
        self.submit(move || { let r = guard(|| media::probe(&path, id)); Done::Probe(id, path, r) });
    }
    pub fn thumb(&self, m: Media) {
        self.submit(move || {
            let t = if m.kind == MediaType::Video { (m.duration * 0.1).min(1.0) } else { 0.0 };
            let r = guard(|| media::frame_at(&m, t, 160, 90, ""));
            Done::Thumb(m.id, m.path, r)
        });
    }
    pub fn wave(&self, m: Media) {
        self.submit(move || { let r = guard(|| media::waveform(&m, 1200, 80)); Done::Wave(m.id, m.path, r) });
    }
    pub fn render_title(&self, clip: u64, t: Title, w: u32, h: u32, ph: u32) {
        self.submit(move || {
            let f = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::title::render(&t, w, h, ph))).ok();
            Done::Title(clip, t, w, h, f)
        });
    }
    pub fn dialog(&self, kind: DialogKind) {
        self.spawn(move || {
            let json = (crate::i18n::t("Projet Raccord", "Raccord project"), &["json"][..]);
            let r: Vec<PathBuf> = match kind {
                DialogKind::Import => rfd::FileDialog::new().set_title(crate::i18n::t("Importer des médias", "Import media"))
                    .add_filter(crate::i18n::t("Médias", "Media"), &["mp4", "mov", "mkv", "webm", "avi", "m4v", "mp3", "wav", "m4a", "aac", "ogg", "flac", "png", "jpg", "jpeg", "bmp", "gif", "webp"])
                    .add_filter(crate::i18n::t("Tous les fichiers", "All files"), &["*"]).pick_files().unwrap_or_default(),
                DialogKind::Open => rfd::FileDialog::new().set_title(crate::i18n::t("Ouvrir un projet", "Open a project")).add_filter(json.0, json.1).pick_file().into_iter().collect(),
                DialogKind::SaveAs => rfd::FileDialog::new().set_title(crate::i18n::t("Enregistrer le projet", "Save the project")).add_filter(json.0, json.1).set_file_name("projet.json").save_file().into_iter().collect(),
                DialogKind::Export(f) => {
                    let (name, ext) = match f { Format::Mp4 => (crate::i18n::t("Vidéo MP4", "MP4 video"), "mp4"), Format::Gif => (crate::i18n::t("Image animée GIF", "Animated GIF"), "gif"), Format::Mp3 => (crate::i18n::t("Audio MP3", "MP3 audio"), "mp3") };
                    rfd::FileDialog::new().set_title(crate::i18n::t("Exporter", "Export")).add_filter(name, &[ext]).set_file_name(format!("montage.{ext}")).save_file().into_iter().collect()
                }
                DialogKind::Subtitles => rfd::FileDialog::new().set_title(crate::i18n::t("Importer des sous-titres", "Import subtitles")).add_filter(crate::i18n::t("Sous-titres", "Subtitles"), &["srt", "vtt"]).pick_file().into_iter().collect(),
                DialogKind::Still => rfd::FileDialog::new().set_title(crate::i18n::t("Capturer l’image", "Capture the picture")).add_filter(crate::i18n::t("Image PNG", "PNG picture"), &["png"]).set_file_name("image.png").save_file().into_iter().collect(),
            };
            Done::Dialog(kind, r)
        });
    }

    pub fn save(&self, path: PathBuf, p: Project) {
        self.spawn(move || { let r = write_project(&path, &p); Done::Saved(path, r) });
    }
}

/* ---------------- app ---------------- */

struct Play { audio: Option<AudioPlayer>, from: f64, started: Instant }

enum ExportUi {
    /// Settings step.
    Setup,
    Running { job: Option<ExportJob>, out: PathBuf, cancelled: bool, error: Option<String>, started: Instant },
}

struct RecUi { rec: Option<Recorder>, stopping: bool }

struct Shot { out: PathBuf, play: bool, playing_since: Option<Instant>, started: Instant, requested: Option<Instant>, done: Arc<AtomicBool>, screen: Rect }

/// What the screenshot mode does on this tick.
#[derive(Debug, PartialEq)]
enum ShotStep { Wait, StartPlay, Capture, Close, GiveUp }

impl Shot {
    /// Capture once everything is loaded (or after 40 s anyway); close once the capture is written.
    /// Driven from `App::logic`, which eframe runs every pass, also while the window is minimized
    /// or occluded, when it skips `App::ui` entirely.
    fn step(&mut self, ready: bool, now: Instant) -> ShotStep {
        if self.done.load(Ordering::Acquire) { return ShotStep::Close; }
        if let Some(t) = self.requested {
            // The callback comes with the next painted frame; never wait forever for it.
            return if now.duration_since(t) > Duration::from_secs(15) { ShotStep::GiveUp } else { ShotStep::Wait };
        }
        let el = now.duration_since(self.started);
        let mut go = (ready && el > Duration::from_millis(1200)) || el > Duration::from_secs(40);
        // `--play`: start playback once loaded and capture 2 s later, still playing.
        if self.play {
            match self.playing_since {
                None if go => { self.playing_since = Some(now); return ShotStep::StartPlay; }
                None => return ShotStep::Wait,
                Some(t) => go = now.duration_since(t) >= Duration::from_secs(2),
            }
        }
        if go { self.requested = Some(now); ShotStep::Capture } else { ShotStep::Wait }
    }
}

/// Options of the screenshot mode.
#[derive(Default, Clone)]
pub struct ShotArgs {
    pub out: PathBuf, pub project: Option<PathBuf>, pub at: Option<f64>, pub tab: Option<Tab>, pub select: Option<u64>, pub dialog: Option<String>,
    /// Window size (`--size 1000x640`), to check narrow layouts.
    pub size: Option<[f32; 2]>,
    /// Framing grid shown (`--grid`).
    pub grid: bool,
    /// Inspector scrolled down by this many points (`--scroll 600`), to show its lower sections.
    pub scroll: Option<f32>,
}

#[derive(Clone, Copy, PartialEq)]
enum PreviewZoom { Fit, Z50, Z100, Z200 }

/// Width the transport bar needs to keep playback, tools, grid button and zoom menu on one row
/// (measured, with margin).
const TRANSPORT_ONE_ROW: f32 = 776.0;

pub struct App {
    project: Project,
    history: History,
    snapshot: Option<Project>,
    modified: bool,
    selected: Option<u64>,
    playhead: f64,
    play: Option<Play>,
    clipboard: Option<(usize, Clip)>,
    timeline: Timeline,
    preview: Preview,
    workers: Workers,
    thumbs: HashMap<u64, TextureHandle>,
    waves: HashMap<u64, TextureHandle>,
    media_failed: HashSet<(u64, bool)>,
    /// Thumbnails (false) and waveforms (true) asked and not yet back: never asked twice.
    assets_pending: HashSet<(u64, bool)>,
    drag: Option<DragPayload>,
    toasts: Toasts,
    library: Library,
    project_path: Option<PathBuf>,
    autosave: bool,
    autosave_due: Option<Instant>,
    unsaved_autosave: bool,
    importing: usize,
    dialog_open: bool,
    export: Option<ExportUi>,
    export_settings: ExportSettings,
    rec_panel: bool,
    rec: Option<RecUi>,
    mics: Option<Vec<String>>,
    rec_opts: RecordOptions,
    freezing: bool,
    zoom: PreviewZoom,
    /// Framing grid over the preview (G).
    grid: bool,
    /// Screenshot mode: inspector scrolled to this offset (`--scroll`).
    inspector_scroll: Option<f32>,
    shot: Option<Shot>,
    help_open: bool,
    /// Windows 10 (no system-drawn border): Raccord draws the window outline itself.
    outline: bool,
    /// Window of the version's new features.
    notes_open: bool,
    /// Level meter: shown peaks (they fall slowly), left and right.
    vu: [f32; 2],
    /// Required programs found missing at the last check, and whether the user asked for that check.
    missing_tools: Vec<&'static str>,
    tools_recheck: bool,
    /// Newer release found at launch: the top bar offers to install it.
    update: Option<crate::update::Release>,
    updating: bool,
    /// Playback faster than real time or backwards (J / L pressed again): speed and last clock tick.
    shuttle: Option<(f64, Instant)>,
    /// Media imported by the user that go to the end of the montage once read, in import order.
    auto_queue: Vec<u64>,
    /// Imported media go straight into the montage.
    auto_add: bool,
    /// Projects last opened or saved, most recent first.
    recents: Vec<PathBuf>,
    /// Screenshot mode: open the recent projects menu once.
    open_recents: bool,
    /// Never reads or writes the autosave and the recent projects (screenshots, tests, `NO_STATE_ENV`).
    no_state: bool,
    /// AI link (MCP): calls from `Raccord.exe --mcp`. None when no port was free.
    link: Option<crate::lien::Link>,
    /// The user lets the AI act (switch of the « Lien IA » window).
    ai_enabled: bool,
    /// Last AI actions, and when the AI last called.
    ai_log: Vec<ia::AiEvent>,
    ai_last: Option<Instant>,
    /// AI calls waiting for the end of the user's mouse gesture, with when they came.
    ai_queue: Vec<(Instant, crate::lien::Call)>,
    lien_open: bool,
    palette: palette::Palette,
    preview_drag: Option<manip::PreviewDrag>,
    /// Several selected clips, keyframes, long jobs, voice-over.
    x: jobs::Extra,
}

/// Stereo level meter: two thin bars, green up to -12 dB, amber up to -3 dB, red above.
fn vu_meter(ui: &mut egui::Ui, peaks: [f32; 2]) {
    let (r, resp) = ui.allocate_exact_size(vec2(64.0, 18.0), egui::Sense::hover());
    let p = ui.painter();
    for (i, pk) in peaks.iter().enumerate() {
        let bar = Rect::from_min_size(pos2(r.left(), r.top() + 4.0 + i as f32 * 6.0), vec2(r.width(), 4.0));
        p.rect_filled(bar, 1.0, theme::BG0);
        let pos = crate::audio::meter_pos(*pk);
        let x = |u: f32| bar.left() + bar.width() * u;
        for (a, b, col) in [(0.0f32, 0.75f32, Color32::from_rgb(70, 200, 120)), (0.75, 0.9375, Color32::from_rgb(240, 190, 70)), (0.9375, 1.0, theme::DANGER)] {
            let b = b.min(pos);
            if b > a { p.rect_filled(Rect::from_min_max(pos2(x(a), bar.top()), pos2(x(b), bar.bottom())), 0.0, col); }
        }
    }
    resp.on_hover_text(crate::i18n::t("Niveau du son (crête, de -48 à 0 dB) : restez sous le rouge", "Sound level (peak, from -48 to 0 dB): stay below the red"));
}

impl App {
    fn new(ctx: &Context, shot: Option<ShotArgs>) -> Self {
        theme::setup(ctx);
        let workers = Workers::new(ctx.clone());
        let mut toasts = Toasts::default();
        let mut library = Library::default();
        let (mut project, autosave, mut path) = (crate::config::get().project(), true, None);
        let no_state = shot.is_some() || std::env::var_os(NO_STATE_ENV).is_some();
        let mut shot_state = None;
        let (mut at, mut select, mut dialog) = (None, None, None);
        match &shot {
            Some(a) => {
                match a.project.as_deref().map(load_project) {
                    Some(Ok(p)) => project = p,
                    Some(Err(e)) => toasts.error(e),
                    None => {}
                }
                path = a.project.clone();
                if let Some(t) = a.tab { library.tab = t; }
                (at, select, dialog) = (a.at, a.select, a.dialog.clone());
                shot_state = Some(Shot { out: a.out.clone(), play: std::env::args().any(|a| a == "--play"), playing_since: None, started: Instant::now(), requested: None, done: Arc::new(AtomicBool::new(false)), screen: Rect::from_min_size(pos2(0.0, 0.0), a.size.unwrap_or(WINDOW_SIZE).into()) });
            }
            None if no_state => {}
            None => {
                if let Some(p) = autosave_to_load(&autosave_path(), &legacy_autosave_path()) {
                    match load_project(&p) {
                        Ok(pr) => project = pr,
                        Err(e) => toasts.error(if crate::i18n::english() { format!("Unreadable autosave. {e}") } else { format!("Sauvegarde automatique illisible. {e}") }),
                    }
                }
            }
        }
        let is_shot = shot_state.is_some();
        let mut app = Self {
            project, history: History::default(), snapshot: None, modified: false, selected: None,
            playhead: 0.0, play: None, clipboard: None, timeline: Timeline::default(), preview: Preview::default(), workers,
            thumbs: HashMap::new(), waves: HashMap::new(), media_failed: HashSet::new(), assets_pending: HashSet::new(), drag: None, toasts, library,
            project_path: None, autosave: autosave && !no_state, autosave_due: None, unsaved_autosave: false, importing: 0, dialog_open: false,
            export: None, export_settings: crate::config::get().export_settings(), rec_panel: false, rec: None, mics: None,
            rec_opts: RecordOptions { region: None, fps: 30, cursor: true, microphone: None }, freezing: false, zoom: PreviewZoom::Fit, grid: shot.as_ref().is_some_and(|a| a.grid), inspector_scroll: shot.as_ref().and_then(|a| a.scroll), shot: shot_state, help_open: false, outline: false, notes_open: false, vu: [0.0; 2],
            missing_tools: vec![], tools_recheck: false, update: None, updating: false, shuttle: None, auto_queue: vec![], auto_add: crate::config::get().ajouter_au_montage_a_l_import,
            recents: if no_state { vec![] } else { load_recents() }, open_recents: false,
            no_state, link: None, ai_enabled: true, ai_log: vec![], ai_last: None, ai_queue: vec![], lien_open: false, palette: Default::default(), preview_drag: None,
            x: Default::default(),
        };
        if is_shot {
            app.playhead = at.unwrap_or(3.0);
            app.selected = select.filter(|id| find_clip(&app.project, *id).is_some());
            match dialog.as_deref() {
                Some("export") => app.export = Some(ExportUi::Setup),
                Some("record") => { app.rec_panel = true; app.mics = Some(vec![]); }
                Some("toast") => { app.toasts.ok(crate::i18n::t("Projet enregistré.", "Project saved.")); app.toasts.info(crate::i18n::t("Transition ajoutée.", "Transition added.")); app.toasts.error(crate::i18n::t("Import impossible : format inconnu.", "Cannot import: unknown format.")); }
                Some("ffmpeg") => app.missing_tools = vec!["ffmpeg", "ffprobe"],
                Some("update") => app.update = Some(crate::update::Release { version: "0.2.0".into(), url: None }),
                Some("help") => app.help_open = true,
                Some("notes") => app.notes_open = true,
                Some("lien") => app.lien_open = true,
                Some("palette") => { app.open_palette(); app.palette.query = "fondu".into(); }
                Some("recents") => {
                    // The project shown, then one that was moved away.
                    app.recents = path.iter().cloned().chain([PathBuf::from(r"C:\Projets\Ancien montage.json")]).collect();
                    app.open_recents = true;
                }
                _ => {}
            }
        }
        // First start of this version: show what it brings, once.
        if !is_shot && !app.no_state && std::fs::read_to_string(seen_path()).ok().as_deref().map(str::trim) != Some(env!("CARGO_PKG_VERSION")) {
            app.notes_open = true;
            if let Some(d) = seen_path().parent() { let _ = std::fs::create_dir_all(d); }
            let _ = std::fs::write(seen_path(), env!("CARGO_PKG_VERSION"));
        }
        app.project_path = path.filter(|_| !is_shot);
        if app.missing_tools.is_empty() { app.check_tools(false); }
        // Never in captures or tests: they must not depend on the network.
        if !is_shot && !app.no_state { app.workers.spawn(|| Done::Update(false, crate::update::check())); }
        app.request_media_assets();
        app
    }

    /// Looks for ffmpeg and ffprobe in the background; `asked`: the user clicked « Vérifier ».
    fn check_tools(&mut self, asked: bool) {
        self.tools_recheck = asked;
        self.workers.spawn(move || Done::Tools(media::missing_tools(asked)));
    }

    /// Warning shown above the preview while ffmpeg or ffprobe cannot be run.
    fn tools_banner(&mut self, ui: &mut egui::Ui) {
        let amber = Color32::from_rgb(240, 190, 70);
        egui::Frame::new().fill(amber.gamma_multiply(0.12)).stroke(Stroke::new(1.0, amber.gamma_multiply(0.55)))
            .corner_radius(CornerRadius::same(theme::R_MD)).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(icon::WARNING).font(theme::icon_font(18.0)).color(amber));
                ui.add_space(4.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::button(ui, None, crate::i18n::t("Vérifier", "Check"), true, true).on_hover_text(crate::i18n::t("Chercher ffmpeg à nouveau", "Look for ffmpeg again")).clicked() { self.check_tools(true); }
                    if theme::button(ui, None, crate::i18n::t("Télécharger", "Download"), false, true).on_hover_text(crate::i18n::t("Ouvre ffmpeg.org dans le navigateur", "Opens ffmpeg.org in the browser")).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab("https://ffmpeg.org/download.html"));
                    }
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.label(egui::RichText::new(if crate::i18n::english() { format!("{} not found", self.missing_tools.join(crate::i18n::t(" et ", " and "))) } else { format!("{} introuvable", self.missing_tools.join(crate::i18n::t(" et ", " and "))) }).font(theme::semibold(13.5)).color(theme::TEXT));
                        ui.label(egui::RichText::new(if crate::i18n::english() { format!("Without ffmpeg, Raccord can neither import, play nor export videos. {}, then click « Check ».", media::INSTALL_HINT) } else { format!("Sans ffmpeg, Raccord ne peut ni importer, ni lire les vidéos, ni exporter. {}, puis cliquez sur « Vérifier ».", media::INSTALL_HINT) }).small().color(theme::TEXT_DIM));
                    });
                });
            });
        });
    }

    /// Asks the missing thumbnails and waveforms, once each: one in flight or failed is not asked again
    /// (undo, imports and project changes call this often). Failures are retried when ffmpeg is found.
    fn request_media_assets(&mut self) {
        for m in &self.project.media {
            let want_thumb = m.kind != MediaType::Audio && !self.thumbs.contains_key(&m.id);
            let want_wave = (m.has_audio || m.kind == MediaType::Audio) && !self.waves.contains_key(&m.id);
            for (wave, want) in [(false, want_thumb), (true, want_wave)] {
                let key = (m.id, wave);
                if !want || self.media_failed.contains(&key) || !self.assets_pending.insert(key) { continue; }
                if wave { self.workers.wave(m.clone()) } else { self.workers.thumb(m.clone()) }
            }
        }
    }

    /// A thumbnail or waveform came back. A late one for a media removed (undo), or for an id now used by
    /// another file (project opened meanwhile), is dropped; the media is asked again if it comes back.
    fn on_asset(&mut self, ctx: &Context, id: u64, wave: bool, path: &Path, r: Result<Frame, String>) {
        self.assets_pending.remove(&(id, wave));
        if self.project.media(id).is_none_or(|m| m.path != path) { return; }
        match r {
            Ok(f) => {
                let tex = ctx.load_texture(format!("{}{id}", if wave { "wave" } else { "thumb" }), frame_to_image(&f), TextureOptions::LINEAR);
                if wave { self.waves.insert(id, tex); } else { self.thumbs.insert(id, tex); }
            }
            Err(_) => { self.media_failed.insert((id, wave)); }
        }
    }

    fn fps(&self) -> u32 { self.project.fps.max(1) }

    fn mark(&mut self) { self.modified = true; }

    /* ---- transport ---- */

    fn time(&self) -> f64 {
        match &self.play {
            // Hold the clock while the sound starts; without sound, run on the wall clock after 1.5 s.
            Some(pl) => pl.from + match &pl.audio {
                Some(a) => a.position().unwrap_or_else(|| (pl.started.elapsed().as_secs_f64() - 1.5).max(0.0)),
                None => pl.started.elapsed().as_secs_f64(),
            },
            None => self.playhead,
        }
    }

    fn start_play(&mut self) {
        if self.playhead >= self.project.duration() - 1e-3 { self.playhead = 0.0; }
        let (p, from) = (self.project.clone(), self.playhead);
        let audio = guard(move || AudioPlayer::start(&p, from)).ok();
        self.play = Some(Play { audio, from, started: Instant::now() });
    }

    fn toggle_play(&mut self) {
        if self.play.is_some() || self.shuttle.is_some() { self.pause(); } else { self.start_play(); }
    }
    fn pause(&mut self) {
        self.shuttle = None;
        if self.play.is_some() { self.playhead = self.time(); self.play = None; }
    }

    /// J (backwards) and L (forwards), like Premiere: each press in the same direction doubles the
    /// speed, up to 8×; the other key turns back at normal speed. Above 1× and backwards the picture
    /// runs without sound.
    fn shuttle_key(&mut self, dir: f64) {
        let cur = match self.shuttle { Some((r, _)) => r, None if self.play.is_some() => 1.0, None => 0.0 };
        let next = if cur * dir > 0.0 { (cur.abs() * 2.0).min(8.0) * dir } else { dir };
        self.pause();
        if next == 1.0 {
            self.start_play();
        } else {
            if next < 0.0 && self.playhead <= 1e-3 { self.playhead = self.project.duration(); }
            if next > 0.0 && self.playhead >= self.project.duration() - 1e-3 { self.playhead = 0.0; }
            self.shuttle = Some((next, Instant::now()));
        }
        if next != 1.0 { self.toasts.info(if crate::i18n::english() { format!("Playback {}{}×", if next < 0.0 { crate::i18n::t("arrière ", "backwards ") } else { "" }, next.abs()) } else { format!("Lecture {}{}×", if next < 0.0 { crate::i18n::t("arrière ", "backwards ") } else { "" }, next.abs()) }); }
    }

    fn seek(&mut self, t: f64) {
        self.playhead = t.max(0.0);
        if self.play.is_some() { self.start_play(); }
    }

    fn step(&mut self, dt: f64) {
        let f = self.fps() as f64;
        let t = ((self.time() + dt) * f).round() / f;
        self.play = None;
        self.shuttle = None;
        self.seek(t);
    }

    /* ---- edits ---- */

    fn track_locked(&mut self, ti: usize) -> bool {
        let l = self.project.tracks.get(ti).is_some_and(|t| t.locked);
        if l { self.toasts.info(if crate::i18n::english() { format!("Track {} is locked.", self.project.tracks[ti].name) } else { format!("La piste {} est verrouillée.", self.project.tracks[ti].name) }); }
        l
    }

    /// Selected clip, or the topmost clip under the playhead.
    fn target_clip(&self) -> Option<u64> {
        let t = self.time();
        self.selected.filter(|id| find_clip(&self.project, *id).is_some())
            .or_else(|| crate::preview::layers_at(&self.project, t).last().map(|(_, c)| c.id))
    }

    fn split(&mut self) {
        let t = self.time();
        let Some(id) = self.target_clip() else { self.toasts.info(crate::i18n::t("Sélectionnez un clip à scinder.", "Select a clip to split.")); return };
        if let Some((ti, _)) = find_clip(&self.project, id) { if self.track_locked(ti) { return; } }
        if let Some(r) = self.project.split(id, t) { self.selected = Some(r); self.mark(); } else { self.toasts.info(crate::i18n::t("La tête de lecture n’est pas dans le clip.", "The playhead is not inside the clip.")); }
    }

    fn delete_selected(&mut self, ripple: bool) {
        if self.x.multi.len() > 1 { self.delete_group(); return; }
        let Some((ti, ci)) = self.selected.and_then(|id| find_clip(&self.project, id)) else { return };
        if self.track_locked(ti) { return; }
        if ripple { let id = self.project.tracks[ti].clips[ci].id; ripple_delete(&mut self.project, id); } else { self.project.tracks[ti].clips.remove(ci); }
        self.selected = None;
        self.mark();
    }

    fn duplicate(&mut self) {
        let Some((ti, ci)) = self.selected.and_then(|id| find_clip(&self.project, id)) else { self.toasts.info(crate::i18n::t("Sélectionnez un clip à dupliquer.", "Select a clip to duplicate.")); return };
        if self.track_locked(ti) { return; }
        let mut c = self.project.tracks[ti].clips[ci].clone();
        c.id = self.project.new_id();
        c.transition = None;
        c.start = self.project.free_start(ti, c.end(), c.duration(), None);
        self.selected = Some(c.id);
        self.project.tracks[ti].clips.push(c);
        timeline::sort_track(&mut self.project, ti);
        self.mark();
    }

    fn copy(&mut self, ctx: &Context) {
        if self.x.multi.len() > 1 { self.copy_group(); return; }
        self.x.group_clipboard.clear();
        if let Some((ti, ci)) = self.selected.and_then(|id| find_clip(&self.project, id)) {
            let c = self.project.tracks[ti].clips[ci].clone();
            if let Ok(s) = serde_json::to_string(&c) { ctx.copy_text(s); }
            self.clipboard = Some((ti, c));
            self.toasts.info(crate::i18n::t("Clip copié.", "Clip copied."));
        }
    }

    fn paste(&mut self) {
        if self.paste_group() { return; }
        let Some((ti0, mut c)) = self.clipboard.clone() else { return };
        let kind = timeline::clip_kind(&c, &self.project);
        let Some(ti) = std::iter::once(ti0).chain(0..self.project.tracks.len())
            .find(|&i| i < self.project.tracks.len() && !self.project.tracks[i].locked && timeline::compatible(self.project.tracks[i].kind, kind)) else { return };
        c.id = self.project.new_id();
        c.start = self.project.free_start(ti, self.time(), c.duration(), None);
        self.selected = Some(c.id);
        self.project.tracks[ti].clips.push(c);
        timeline::sort_track(&mut self.project, ti);
        self.mark();
    }

    /// Ctrl+Alt+V: gives the selected clip the look and sound settings of the copied clip.
    fn paste_attributes(&mut self) {
        let Some((_, src)) = self.clipboard.clone() else { self.toasts.info(crate::i18n::t("Copiez d’abord un clip (Ctrl+C).", "Copy a clip first (Ctrl+C).")); return };
        let Some((ti, ci)) = self.selected.and_then(|id| find_clip(&self.project, id)) else { self.toasts.info(crate::i18n::t("Sélectionnez le clip qui reçoit les attributs.", "Select the clip that receives the attributes.")); return };
        if self.track_locked(ti) { return; }
        let c = &mut self.project.tracks[ti].clips[ci];
        let d = c.duration();
        c.effects = src.effects.clone();
        (c.scale, c.x, c.y, c.opacity, c.rotation) = (src.scale, src.x, src.y, src.opacity, src.rotation);
        c.motion = src.motion.clone();
        c.volume = src.volume;
        (c.fade_in, c.fade_out) = (src.fade_in.min(d / 2.0), src.fade_out.min(d / 2.0));
        (c.denoise, c.normalize, c.bass, c.treble) = (src.denoise, src.normalize, src.bass, src.treble);
        self.mark();
        self.toasts.ok(crate::i18n::t("Attributs collés : effets, cadrage, opacité et son.", "Attributes pasted: effects, framing, opacity and sound."));
    }

    /// ; (lift) and ' (extract): removes what lies between the in and out points on every unlocked track.
    fn lift_extract(&mut self, close: bool) {
        if self.project.mark_in.is_none() && self.project.mark_out.is_none() { self.toasts.info(crate::i18n::t("Placez d’abord un point d’entrée (I) et de sortie (O).", "Set an in point (I) and an out point (O) first.")); return; }
        let Some((a, b)) = self.project.in_out() else { return };
        let n = remove_range(&mut self.project, a, b, close);
        if n == 0 { self.toasts.info(crate::i18n::t("Rien à retirer entre l’entrée et la sortie.", "Nothing to remove between the in and out points.")); return; }
        self.project.mark_in = None;
        self.project.mark_out = None;
        self.selected = None;
        self.play = None;
        self.shuttle = None;
        self.seek(a);
        self.mark();
        self.toasts.ok(if close { if crate::i18n::english() { format!("{n} clip(s) extracted, the gap is closed.") } else { format!("{n} clip(s) extrait(s), le trou est refermé.") } } else { if crate::i18n::english() { format!("{n} clip(s) removed.") } else { format!("{n} clip(s) retiré(s).") } });
    }

    fn go_to_mark(&mut self, out: bool) {
        match if out { self.project.mark_out } else { self.project.mark_in } {
            Some(t) => { self.play = None; self.shuttle = None; self.seek(t); }
            None => self.toasts.info(if out { crate::i18n::t("Aucun point de sortie (O).", "No out point (O).") } else { crate::i18n::t("Aucun point d’entrée (I).", "No in point (I).") }),
        }
    }

    /// Track a media goes to: V1 (the bottom video track) or A1, unlocked.
    fn media_track(&self, mid: u64) -> Option<usize> {
        let m = self.project.media(mid)?;
        let want = if m.kind == MediaType::Audio { TrackKind::Audio } else { TrackKind::Video };
        let tracks = &self.project.tracks;
        if want == TrackKind::Video { tracks.iter().rposition(|t| t.kind == want && !t.locked) } else { tracks.iter().position(|t| t.kind == want && !t.locked) }
    }

    /// + on a media card: inserts it at the playhead, pushing the rest of the track to the right.
    fn insert_media(&mut self, mid: u64) {
        let Some(m) = self.project.media(mid).cloned() else { return };
        let Some(ti) = self.media_track(mid) else { self.toasts.info(crate::i18n::t("Aucune piste libre pour ce média.", "No free track for this media.")); return };
        let d = if m.kind == MediaType::Image { 5.0 } else { m.duration };
        if d <= 0.0 { self.toasts.error(crate::i18n::t("Durée du média inconnue.", "Unknown media duration.")); return; }
        let t = self.time();
        insert_gap(&mut self.project, ti, t, d);
        self.add_media_clip(mid, ti, t);
    }

    /// Imports chosen by the user: they also go to the end of the montage when that option is on.
    fn import_user(&mut self, paths: Vec<PathBuf>) {
        let ids = self.import(paths);
        if self.auto_add { self.auto_queue.extend(ids); }
    }

    /// Adds the media read so far to the montage, keeping the order of the import.
    fn flush_auto_queue(&mut self) {
        while let Some(&id) = self.auto_queue.first() {
            if self.project.media(id).is_none() {
                if self.importing > 0 { break; }
                self.auto_queue.remove(0);
                continue;
            }
            self.auto_queue.remove(0);
            self.append_media(id);
        }
    }

    fn start_update(&mut self) {
        let Some(u) = self.update.clone() else { return };
        if self.updating { return; }
        if cfg!(windows) && u.url.is_none() { self.toasts.error(crate::i18n::t("Cette version n’a pas d’installateur : téléchargez-la sur GitHub.", "This version has no installer: download it from GitHub.")); return; }
        self.updating = true;
        self.toasts.info(if crate::i18n::english() { format!("Downloading Raccord {}…", u.version) } else { format!("Téléchargement de Raccord {}…", u.version) });
        #[cfg(windows)]
        if !std::env::current_exe().ok().and_then(|e| e.parent().map(crate::update::installed_copy)).unwrap_or(false) {
            self.toasts.info(crate::i18n::t("Copie portable : la version installée sera mise à jour et s’ouvrira à sa place.", "Portable copy: the installed version will be updated and will open instead."));
        }
        let url = u.url.unwrap_or_default();
        self.workers.spawn(move || Done::UpdateInstalled(crate::update::install(&url)));
    }

    /// Q / W: trims the selected clip (or the one under the playhead) to the playhead and closes the gap.
    fn ripple_trim_at(&mut self, head: bool) {
        let t = self.time();
        let Some(id) = self.target_clip() else { self.toasts.info(crate::i18n::t("Sélectionnez un clip à couper.", "Select a clip to trim.")); return };
        let Some((ti, ci)) = find_clip(&self.project, id) else { return };
        if self.track_locked(ti) { return; }
        let start = self.project.tracks[ti].clips[ci].start;
        let min = 1.0 / self.fps() as f64;
        if ripple_trim(&mut self.project, id, t, head, min) {
            self.selected = Some(id);
            self.mark();
            if head { self.play = None; self.seek(start); }
        } else {
            self.toasts.info(crate::i18n::t("La tête de lecture n’est pas dans le clip.", "The playhead is not inside the clip."));
        }
    }

    fn jump_edit(&mut self, forward: bool) {
        let eps = 0.5 / self.fps() as f64;
        match next_edit(&self.project, self.time(), forward, eps) {
            Some(t) => { self.play = None; self.seek(t); }
            None => self.toasts.info(crate::i18n::t("Aucun autre point de montage.", "No other edit point.")),
        }
    }

    fn split_everything(&mut self) {
        let t = self.time();
        let ids = split_all(&mut self.project, t);
        if ids.is_empty() { self.toasts.info(crate::i18n::t("Aucun clip sous la tête de lecture.", "No clip under the playhead.")); } else { self.mark(); self.toasts.ok(if crate::i18n::english() { format!("{} clip(s) split.", ids.len()) } else { format!("{} clip(s) scindé(s).", ids.len()) }); }
    }

    fn nudge(&mut self, frames: f64) {
        let Some(id) = self.selected else { return };
        let Some((ti, _)) = find_clip(&self.project, id) else { return };
        if self.track_locked(ti) { return; }
        let dt = frames / self.fps() as f64;
        if nudge_clip(&mut self.project, id, dt) { self.mark(); } else { self.toasts.info(crate::i18n::t("Le clip toucherait son voisin.", "The clip would touch its neighbour.")); }
    }

    fn toggle_reverse(&mut self) {
        let Some((ti, ci)) = self.selected.and_then(|id| find_clip(&self.project, id)) else { self.toasts.info(crate::i18n::t("Sélectionnez un clip vidéo ou audio.", "Select a video or audio clip.")); return };
        if self.track_locked(ti) { return; }
        if is_still(&self.project, &self.project.tracks[ti].clips[ci]) { self.toasts.info(crate::i18n::t("Seuls les clips vidéo et audio peuvent être inversés.", "Only video and audio clips can be reversed.")); return; }
        let c = &mut self.project.tracks[ti].clips[ci];
        c.reverse ^= true;
        let on = c.reverse;
        self.mark();
        self.toasts.ok(if on { crate::i18n::t("Lecture inversée.", "Reversed playback.") } else { crate::i18n::t("Lecture normale.", "Normal playback.") });
    }

    fn import_subtitles(&mut self, path: &Path) {
        let cues = match std::fs::read(path) {
            Ok(b) => crate::subtitles::parse(&crate::subtitles::decode(&b)),
            Err(e) => { self.toasts.error(if crate::i18n::english() { format!("Cannot read: {e}") } else { format!("Lecture impossible : {e}") }); return; }
        };
        if cues.is_empty() { self.toasts.error(crate::i18n::t("Aucun sous-titre lisible dans ce fichier (.srt ou .vtt attendu).", "No readable subtitles in this file (.srt or .vtt expected).")); return; }
        let (_, n) = add_subtitles(&mut self.project, &cues);
        self.selected = None;
        self.mark();
        self.toasts.ok(if crate::i18n::english() { format!("{n} subtitle(s) imported on the « Subtitles » track.") } else { format!("{n} sous-titre(s) importé(s) sur la piste « Sous-titres ».") });
    }

    fn add_media_clip(&mut self, mid: u64, ti: usize, time: f64) {
        let Some(m) = self.project.media(mid).cloned() else { return };
        if ti >= self.project.tracks.len() || self.track_locked(ti) { return; }
        let tk = self.project.tracks[ti].kind;
        if !timeline::compatible(tk, timeline::media_kind(&m)) {
            self.toasts.info(if tk == TrackKind::Audio { crate::i18n::t("Ce média n’a pas de son : déposez-le sur une piste vidéo.", "This media has no sound: drop it on a video track.") } else { crate::i18n::t("Un fichier audio ne peut aller que sur une piste audio.", "An audio file can only go on an audio track.") });
            return;
        }
        if m.kind != MediaType::Image && m.duration <= 0.0 { self.toasts.error(crate::i18n::t("Durée du média inconnue.", "Unknown media duration.")); return; }
        let out = if m.kind == MediaType::Image { 5.0 } else { m.duration };
        let id = self.project.new_id();
        let mut c = Clip { id, media_id: Some(mid), out, ..Default::default() };
        c.start = self.project.free_start(ti, time, c.duration(), None);
        self.project.tracks[ti].clips.push(c);
        timeline::sort_track(&mut self.project, ti);
        self.selected = Some(id);
        self.mark();
    }

    fn append_media(&mut self, mid: u64) {
        // V1 = last video track (bottom); A1 = first audio track.
        if let Some(ti) = self.media_track(mid) {
            let end = self.project.tracks[ti].clips.iter().map(Clip::end).fold(0.0, f64::max);
            self.add_media_clip(mid, ti, end);
        }
    }

    /// First unlocked video track (top), for titles and shapes.
    fn overlay_track(&self) -> Option<usize> { self.project.tracks.iter().position(|t| t.kind == TrackKind::Video && !t.locked) }

    fn add_generated(&mut self, ti: Option<usize>, time: f64, len: f64, f: impl FnOnce(&mut Clip)) {
        let Some(ti) = ti.or_else(|| self.overlay_track()) else { self.toasts.info(crate::i18n::t("Aucune piste vidéo libre.", "No free video track.")); return };
        if self.project.tracks[ti].kind != TrackKind::Video { self.toasts.info(crate::i18n::t("Déposez-le sur une piste vidéo.", "Drop it on a video track.")); return; }
        if self.track_locked(ti) { return; }
        let id = self.project.new_id();
        let mut c = Clip { id, out: len, ..Default::default() };
        f(&mut c);
        c.start = self.project.free_start(ti, time, c.duration(), None);
        self.project.tracks[ti].clips.push(c);
        timeline::sort_track(&mut self.project, ti);
        self.selected = Some(id);
        self.mark();
    }

    fn add_title(&mut self, preset: usize, ti: Option<usize>, time: f64) {
        let presets = library::title_presets();
        let pr = &presets[preset.min(presets.len() - 1)];
        let (title, y) = (pr.title.clone(), pr.y * self.project.height as f32);
        self.add_generated(ti, time, 5.0, |c| { c.title = Some(title); c.y = y; });
    }

    fn add_shape(&mut self, kind: ShapeKind, ti: Option<usize>, time: f64) {
        self.add_generated(ti, time, 4.0, |c| c.shape = Some(Shape::new(kind)));
    }

    fn apply_transition(&mut self, id: Option<u64>, kind: TransitionKind) {
        let Some(id) = id.or(self.selected) else { self.toasts.info(crate::i18n::t("Sélectionnez le clip avant la coupe.", "Select the clip before the cut.")); return };
        if let Some((ti, _)) = find_clip(&self.project, id) { if self.track_locked(ti) { return; } }
        match set_transition(&mut self.project, id, kind) {
            None => self.toasts.info(crate::i18n::t("Les transitions s’appliquent aux clips des pistes vidéo.", "Transitions apply to clips on video tracks.")),
            Some(adj) => {
                self.mark();
                if adj { self.toasts.ok(if crate::i18n::english() { format!("Transition « {} » added.", kind.label()) } else { format!("Transition « {} » ajoutée.", kind.label()) }); }
                else { self.toasts.info(crate::i18n::t("Transition ajoutée : elle jouera quand un clip suivra directement celui-ci.", "Transition added: it will play when a clip directly follows this one.")); }
            }
        }
    }

    fn apply_transition_all(&mut self, kind: TransitionKind) {
        let locked: Vec<bool> = (0..self.project.tracks.len()).map(|ti| self.project.tracks[ti].locked).collect();
        match set_transition_all(&mut self.project, kind, |ti| !locked[ti]) {
            0 => self.toasts.info(crate::i18n::t("Aucune coupe : placez deux clips bout à bout sur une piste vidéo.", "No cut: place two clips end to end on a video track.")),
            n => {
                self.mark();
                self.toasts.ok(if crate::i18n::english() { format!("Transition « {} » on {n} cut{}.", kind.label(), if n > 1 { "s" } else { "" }) } else { format!("Transition « {} » sur {n} coupe{}.", kind.label(), if n > 1 { "s" } else { "" }) });
            }
        }
    }

    fn apply_preset(&mut self, id: Option<u64>, preset: EffectPreset) {
        let Some(id) = id.or(self.selected) else { self.toasts.info(crate::i18n::t("Sélectionnez un clip, ou glissez l’effet dessus.", "Select a clip, or drag the effect onto it.")); return };
        let Some((ti, ci)) = find_clip(&self.project, id) else { return };
        if self.track_locked(ti) { return; }
        let video = self.project.tracks[ti].kind == TrackKind::Video;
        let c = &mut self.project.tracks[ti].clips[ci];
        if c.title.is_some() || c.shape.is_some() || !video { self.toasts.info(crate::i18n::t("Les effets s’appliquent aux vidéos et images.", "Effects apply to videos and images.")); return; }
        preset.apply(&mut c.effects);
        self.selected = Some(id);
        self.mark();
        self.toasts.ok(if crate::i18n::english() { format!("Effect « {} » applied.", preset.label()) } else { format!("Effet « {} » appliqué.", preset.label()) });
    }

    fn remove_media(&mut self, mid: u64) {
        self.project.media.retain(|m| m.id != mid);
        for t in &mut self.project.tracks { t.clips.retain(|c| c.media_id != Some(mid)); }
        self.fix_selection();
        self.thumbs.remove(&mid);
        self.waves.remove(&mid);
        self.assets_pending.retain(|k| k.0 != mid);
        self.media_failed.retain(|k| k.0 != mid);
        self.mark();
    }

    fn fix_selection(&mut self) {
        if self.selected.is_some_and(|id| find_clip(&self.project, id).is_none()) { self.selected = None; }
        let p = &self.project;
        self.x.multi.retain(|id| find_clip(p, *id).is_some());
    }

    /// Starts reading the files; returns the ids their media will have.
    fn import(&mut self, paths: Vec<PathBuf>) -> Vec<u64> {
        let mut ids = vec![];
        for p in paths {
            let id = self.project.new_id();
            self.importing += 1;
            self.workers.probe(p, id);
            ids.push(id);
        }
        self.mark();
        ids
    }

    /* ---- markers ---- */

    fn add_marker(&mut self, t: f64) {
        let tol = 0.5 / self.fps() as f64;
        if self.project.markers.iter().any(|m| (m - t).abs() < tol) { return; }
        self.project.markers.push(t);
        self.project.markers.sort_by(f64::total_cmp);
        self.mark();
    }
    fn remove_marker_near(&mut self, t: f64) {
        let tol = 0.25;
        if let Some(i) = self.project.markers.iter().position(|m| (m - t).abs() < tol) { self.project.markers.remove(i); self.mark(); }
    }
    fn jump_marker(&mut self, forward: bool) {
        let t = self.time();
        let eps = 0.5 / self.fps() as f64;
        let m = if forward { self.project.markers.iter().copied().filter(|m| *m > t + eps).fold(None, |a: Option<f64>, m| Some(a.map_or(m, |a| a.min(m)))) }
            else { self.project.markers.iter().copied().filter(|m| *m < t - eps).fold(None, |a: Option<f64>, m| Some(a.map_or(m, |a| a.max(m)))) };
        match m { Some(m) => { self.play = None; self.seek(m); } None => self.toasts.info(crate::i18n::t("Aucun autre marqueur.", "No other marker.")) }
    }

    /* ---- in / out points (export range) ---- */

    fn set_in_out(&mut self, out: bool, t: f64) {
        if self.project.duration() <= 0.0 { self.toasts.info(crate::i18n::t("La timeline est vide.", "The timeline is empty.")); return; }
        set_in_out(&mut self.project, out, t);
        self.mark();
        let fps = self.fps();
        match self.project.in_out() {
            Some((a, b)) => self.toasts.info(if crate::i18n::english() { format!("Export from {} to {} ({}). Shift+X: the whole edit.", format_timecode(a, fps), format_timecode(b, fps), fmt_dur(b - a)) } else { format!("Export de {} à {} ({}). Maj+X : tout le montage.", format_timecode(a, fps), format_timecode(b, fps), fmt_dur(b - a)) }),
            None => self.toasts.info(crate::i18n::t("Plage d’export vide : placez le début avant la fin.", "Empty export range: put the start before the end.")),
        }
    }

    fn clear_in_out(&mut self) {
        if self.project.mark_in.is_none() && self.project.mark_out.is_none() { return; }
        self.project.mark_in = None;
        self.project.mark_out = None;
        self.mark();
        self.toasts.info(crate::i18n::t("L’export reprend tout le montage.", "The export covers the whole edit again."));
    }

    /* ---- freeze frame & still ---- */

    fn freeze_frame(&mut self) {
        if self.freezing { return; }
        let t = self.time();
        let Some(id) = self.target_clip() else { self.toasts.info(crate::i18n::t("Placez la tête de lecture sur une vidéo.", "Put the playhead on a video.")); return };
        let Some((ti, ci)) = find_clip(&self.project, id) else { return };
        if self.track_locked(ti) { return; }
        let c = &self.project.tracks[ti].clips[ci];
        let Some(m) = c.media_id.and_then(|m| self.project.media(m)).filter(|m| m.kind == MediaType::Video).cloned() else {
            self.toasts.info(crate::i18n::t("L’arrêt sur image fonctionne sur un clip vidéo.", "Freeze frame works on a video clip."));
            return;
        };
        if !c.contains(t) { self.toasts.info(crate::i18n::t("La tête de lecture n’est pas dans le clip.", "The playhead is not inside the clip.")); return; }
        let src_t = c.source_time(t);
        let nid = self.project.new_id();
        let out = data_dir("freeze").join(format!("arret_{}_{nid}.png", stamp()));
        self.freezing = true;
        self.pause();
        self.workers.submit(move || {
            let r = guard(|| {
                let f = media::frame_at(&m, src_t, m.width.max(2), m.height.max(2), "")?;
                let img = image::RgbaImage::from_raw(f.width, f.height, f.rgba).ok_or(crate::i18n::t("Image invalide.", "Invalid picture."))?;
                img.save(&out).map_err(|e| if crate::i18n::english() { format!("Cannot write: {e}") } else { format!("Écriture impossible : {e}") })?;
                let name = if crate::i18n::english() { format!("Freeze frame {}", format_timecode(t, 30)) } else { format!("Arrêt sur image {}", format_timecode(t, 30)) };
                Ok(Media { id: nid, name, path: out, kind: MediaType::Image, duration: 0.0, width: f.width, height: f.height, has_audio: false })
            });
            Done::Freeze(id, t, r)
        });
    }

    /// Reads the background colour of the selected clip (green or blue screen) from its picture without
    /// effects: at the playhead when it is inside the clip, else at the clip's start. Runs on a worker.
    fn detect_key(&mut self) {
        let Some((ti, ci)) = self.selected.and_then(|id| find_clip(&self.project, id)) else { return };
        let c = &self.project.tracks[ti].clips[ci];
        let Some(m) = c.media_id.and_then(|m| self.project.media(m)).filter(|m| m.kind != MediaType::Audio).cloned() else { return };
        let t = self.time();
        let src_t = if m.kind == MediaType::Image { 0.0 } else { c.source_time(if c.contains(t) { t } else { c.start }) };
        let id = c.id;
        self.workers.spawn(move || {
            let r = guard(|| {
                let f = media::frame_at(&m, src_t, 480, 270, "")?;
                crate::compose::dominant_border_color(f.width as usize, f.height as usize, &f.rgba)
                    .ok_or_else(|| crate::i18n::t("aucune couleur opaque sur les bords de l’image", "no opaque colour on the picture's edges").to_string())
            });
            Done::KeyColor(id, m.path, r)
        });
    }

    fn capture_still(&mut self) {
        if self.project.duration() <= 0.0 { self.toasts.info(crate::i18n::t("La timeline est vide.", "The timeline is empty.")); return; }
        self.pause();
        self.open_dialog(DialogKind::Still);
    }

    /* ---- history & files ---- */

    fn undo(&mut self) {
        self.flush_snapshot();
        if let Some(p) = self.history.undo(self.project.clone()) { self.replace_project(p); }
    }
    fn redo(&mut self) {
        self.flush_snapshot();
        if let Some(p) = self.history.redo(self.project.clone()) { self.replace_project(p); }
    }
    fn replace_project(&mut self, p: Project) {
        // Ids stay unique for the whole session: one given out before an undo is never given again, so a
        // thumbnail or preview picture cached under it cannot show on another media or clip.
        let floor = self.project.next_id;
        self.project = p;
        self.project.next_id = self.project.next_id.max(floor);
        self.fix_selection();
        self.request_media_assets();
        self.schedule_autosave();
        if self.play.is_some() { self.playhead = self.time(); self.start_play(); }
    }

    fn flush_snapshot(&mut self) {
        if let Some(s) = self.snapshot.take() {
            self.history.push(s);
            self.schedule_autosave();
            if self.play.is_some() { self.playhead = self.time(); self.start_play(); }
        }
    }

    fn schedule_autosave(&mut self) {
        if self.autosave { self.autosave_due = Some(Instant::now() + Duration::from_millis(800)); self.unsaved_autosave = true; }
    }

    fn new_project(&mut self) {
        self.play = None;
        // Keep ids unique so caches and undo never mix two projects.
        let next_id = self.project.next_id;
        self.project = Project { next_id, ..crate::config::get().project() };
        self.selected = None;
        self.playhead = 0.0;
        self.project_path = None;
        self.mark();
    }

    fn open_project(&mut self, path: PathBuf) {
        match load_project(&path) {
            Ok(p) => {
                self.play = None;
                self.project = p;
                self.history.clear();
                self.snapshot = None;
                self.selected = None;
                self.playhead = 0.0;
                self.thumbs.clear();
                self.waves.clear();
                self.media_failed.clear();
                self.assets_pending.clear();
                // The opened file reuses ids: drop every cached picture and stream.
                self.preview = Default::default();
                self.request_media_assets();
                self.toasts.ok(if crate::i18n::english() { format!("Project opened: {}", path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()) } else { format!("Projet ouvert : {}", path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()) });
                self.remember(&path);
                self.project_path = Some(path);
                self.schedule_autosave();
            }
            Err(e) => self.toasts.error(e),
        }
    }

    /// Adds a project opened or saved by the user to the recent projects (not in screenshot mode).
    fn remember(&mut self, path: &Path) {
        if self.shot.is_some() || self.no_state { return; }
        push_recent(&mut self.recents, path);
        self.save_recents();
    }

    fn save_recents(&self) {
        if self.no_state { return; }
        let file = recents_path();
        if let Some(d) = file.parent() { let _ = std::fs::create_dir_all(d); }
        if let Ok(s) = serde_json::to_string_pretty(&self.recents) { let _ = std::fs::write(file, s); }
    }

    fn save(&mut self) {
        match self.project_path.clone() {
            Some(p) => self.workers.save(p, self.project.clone()),
            None => self.open_dialog(DialogKind::SaveAs),
        }
    }

    fn open_dialog(&mut self, k: DialogKind) {
        if !self.dialog_open { self.dialog_open = true; self.workers.dialog(k); }
    }

    fn start_export(&mut self) {
        if self.project.duration() <= 0.0 { self.toasts.info(crate::i18n::t("La timeline est vide.", "The timeline is empty.")); return; }
        self.pause();
        // With in and out points, the dialog offers (and starts on) that range.
        self.export_settings.range = self.project.in_out();
        self.export = Some(ExportUi::Setup);
    }

    /* ---- recorder ---- */

    fn open_recorder(&mut self) {
        self.rec_panel = true;
        if self.mics.is_none() {
            self.mics = Some(vec![]);
            self.workers.spawn(|| Done::Mics(crate::recorder::list_microphones()));
        }
    }

    fn start_recording(&mut self) {
        let out = data_dir("enregistrements").join(format!("ecran_{}.mp4", stamp()));
        let opts = self.rec_opts.clone();
        match guard(|| Recorder::start(&opts, &out)) {
            Ok(r) => { self.rec = Some(RecUi { rec: Some(r), stopping: false }); self.rec_panel = false; self.toasts.info(crate::i18n::t("Enregistrement de l’écran démarré.", "Screen recording started.")); }
            Err(e) => self.toasts.error(if crate::i18n::english() { format!("Cannot record: {e}") } else { format!("Enregistrement impossible : {e}") }),
        }
    }

    fn stop_recording(&mut self) {
        let Some(r) = &mut self.rec else { return };
        let Some(rec) = r.rec.take() else { return };
        r.stopping = true;
        self.workers.spawn(move || Done::Recorded(guard(|| rec.stop())));
    }

    /* ---- per-frame plumbing ---- */

    fn drain(&mut self, ctx: &Context) {
        while let Ok(d) = self.workers.rx.try_recv() {
            match d {
                Done::Probe(id, path, r) => {
                    self.importing = self.importing.saturating_sub(1);
                    match r {
                        Ok(mut m) => {
                            m.id = id;
                            // Videos above 1080p get a light copy for a fluid preview.
                            let proxy = media::wants_proxy(&m) && media::proxy_of(&m).is_none() && !self.no_state;
                            self.project.media.push(m);
                            if proxy { self.start_proxy(id); }
                            self.request_media_assets();
                            self.mark();
                        }
                        Err(e) => {
                            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                            self.toasts.error(if crate::i18n::english() { format!("Cannot import ({name}): {e}") } else { format!("Import impossible ({name}) : {e}") });
                            self.auto_queue.retain(|q| *q != id);
                        }
                    }
                    self.flush_auto_queue();
                }
                Done::Thumb(id, path, r) => self.on_asset(ctx, id, false, &path, r),
                Done::Wave(id, path, r) => self.on_asset(ctx, id, true, &path, r),
                Done::Title(clip, t, w, h, f) => self.preview.on_title(ctx, clip, t, w, h, f),
                Done::Dialog(kind, paths) => {
                    self.dialog_open = false;
                    match kind {
                        DialogKind::Import => if !paths.is_empty() { self.import_user(paths) },
                        DialogKind::Open => if let Some(p) = paths.into_iter().next() { self.open_project(p) },
                        DialogKind::SaveAs => if let Some(p) = paths.into_iter().next() {
                            let p = if p.extension().is_none() { p.with_extension("json") } else { p };
                            self.project_path = Some(p.clone());
                            self.workers.save(p, self.project.clone());
                        },
                        DialogKind::Export(_) => if let Some(out) = paths.into_iter().next() {
                            let (p, o, s) = (self.project.clone(), out.clone(), self.export_settings);
                            let (job, error) = match guard(move || ExportJob::start(&p, &o, &s)) { Ok(j) => (Some(j), None), Err(e) => (None, Some(e)) };
                            self.export = Some(ExportUi::Running { job, out, cancelled: false, error, started: Instant::now() });
                        } else if matches!(self.export, Some(ExportUi::Setup)) {
                            // Dialog cancelled: back to the settings.
                        },
                        DialogKind::Subtitles => if let Some(p) = paths.into_iter().next() { self.import_subtitles(&p) },
                        DialogKind::Still => if let Some(out) = paths.into_iter().next() {
                            let out = if out.extension().is_none() { out.with_extension("png") } else { out };
                            let (p, t) = (self.project.clone(), self.time());
                            self.workers.spawn(move || { let r = guard(|| crate::export::render_still(&p, t, &out)); Done::Still(out, r) });
                            self.toasts.info(crate::i18n::t("Capture de l’image…", "Capturing the picture…"));
                        },
                    }
                }
                Done::Saved(path, r) => {
                    let user_file = path != autosave_path();
                    if r.is_ok() && user_file { self.remember(&path); }
                    if Some(&path) == self.project_path.as_ref() || user_file {
                        match r { Ok(()) => self.toasts.ok(if crate::i18n::english() { format!("Saved: {}", path.display()) } else { format!("Enregistré : {}", path.display()) }), Err(e) => self.toasts.error(e) }
                    }
                }
                Done::Freeze(id, t, r) => {
                    self.freezing = false;
                    match r {
                        Ok(m) => match insert_freeze(&mut self.project, id, t, m, FREEZE_SECONDS) {
                            Some(nid) => { self.selected = Some(nid); self.request_media_assets(); self.mark(); self.toasts.ok(crate::i18n::t("Arrêt sur image inséré (2 s).", "Freeze frame inserted (2 s).")); }
                            None => self.toasts.info(crate::i18n::t("Le clip a changé : arrêt sur image annulé.", "The clip changed: freeze frame cancelled.")),
                        },
                        Err(e) => self.toasts.error(if crate::i18n::english() { format!("Cannot make a freeze frame: {e}") } else { format!("Arrêt sur image impossible : {e}") }),
                    }
                }
                Done::Still(path, r) => match r {
                    Ok(()) => self.toasts.ok(if crate::i18n::english() { format!("Picture saved: {}", path.display()) } else { format!("Image enregistrée : {}", path.display()) }),
                    Err(e) => self.toasts.error(if crate::i18n::english() { format!("Cannot capture: {e}") } else { format!("Capture impossible : {e}") }),
                },
                Done::Mics(m) => self.mics = Some(m),
                Done::Update(asked, r) => match r {
                    Ok(Some(u)) => {
                        if asked { self.toasts.ok(if crate::i18n::english() { format!("Raccord {} is available: « Update » button at the top.", u.version) } else { format!("Raccord {} est disponible : bouton « Mettre à jour » en haut.", u.version) }); }
                        self.update = Some(u);
                    }
                    Ok(None) => if asked { self.toasts.ok(if crate::i18n::english() { format!("Raccord {} is up to date.", env!("CARGO_PKG_VERSION")) } else { format!("Raccord {} est à jour.", env!("CARGO_PKG_VERSION")) }); },
                    Err(e) => if asked { self.toasts.error(e); },
                },
                Done::UpdateInstalled(r) => {
                    self.updating = false;
                    match r {
                        // The installer replaces Raccord and starts the new version: quit now.
                        Ok(()) if cfg!(windows) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                        Ok(()) => {}
                        Err(e) => self.toasts.error(e),
                    }
                }
                Done::Tools(v) => {
                    if v.is_empty() && (self.tools_recheck || !self.missing_tools.is_empty()) {
                        self.toasts.ok(crate::i18n::t("ffmpeg trouvé : tout est prêt.", "ffmpeg found: everything is ready."));
                        // What failed without ffmpeg (thumbnails, waveforms, preview pictures) is asked again.
                        self.media_failed.clear();
                        self.preview.forget_failures();
                        self.request_media_assets();
                    }
                    else if !v.is_empty() && self.tools_recheck { self.toasts.error(crate::i18n::t("ffmpeg est toujours introuvable. Après l’installation, relancez Raccord si besoin.", "ffmpeg is still missing. After installing it, restart Raccord if needed.")); }
                    self.missing_tools = v;
                    self.tools_recheck = false;
                }
                Done::KeyColor(id, path, r) => {
                    // Dropped when the clip is gone, no longer keyed, locked, or shows another file meanwhile.
                    let pos = find_clip(&self.project, id).filter(|&(ti, ci)| {
                        let c = &self.project.tracks[ti].clips[ci];
                        !self.project.tracks[ti].locked && c.effects.keyed() && c.media_id.and_then(|m| self.project.media(m)).is_some_and(|m| m.path == path)
                    });
                    match (pos, r) {
                        (Some((ti, ci)), Ok(rgb)) => {
                            let k = self.project.tracks[ti].clips[ci].effects.key.get_or_insert_default();
                            k.color = rgb;
                            let odd = k.screen().is_none();
                            self.mark();
                            if odd { self.toasts.info(crate::i18n::t("Couleur du fond détectée, ni verte ni bleue : vérifiez l’image.", "Background colour detected, neither green nor blue: check the picture.")); } else { self.toasts.ok(crate::i18n::t("Couleur du fond détectée.", "Background colour detected.")); }
                        }
                        (Some(_), Err(e)) => self.toasts.error(if crate::i18n::english() { format!("Cannot detect the background: {e}") } else { format!("Détection du fond impossible : {e}") }),
                        (None, _) => {}
                    }
                }
                Done::Recorded(r) => {
                    self.rec = None;
                    match r {
                        Ok(p) => { self.toasts.ok(crate::i18n::t("Enregistrement ajouté aux médias.", "Recording added to the media.")); self.import_user(vec![p]); self.library.tab = Tab::Medias; }
                        Err(e) => self.toasts.error(if crate::i18n::english() { format!("Recording: {e}") } else { format!("Enregistrement : {e}") }),
                    }
                }
            }
        }
    }

    fn shortcuts(&mut self, ctx: &Context) {
        if ctx.egui_wants_keyboard_input() { return; }
        let mut copy = false;
        let mut paste = false;
        let mut paste_attrs = false;
        ctx.input_mut(|i| {
            let alt = i.modifiers.alt;
            i.events.retain(|e| match e {
                Event::Copy => { copy = true; false }
                Event::Paste(_) if alt => { paste_attrs = true; false }
                Event::Paste(_) => { paste = true; false }
                _ => true,
            })
        });
        if copy { self.copy(ctx); }
        if paste { self.paste(); }
        if paste_attrs || ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::ALT, Key::V)) { self.paste_attributes(); }
        let k = |m: Modifiers, key: Key| ctx.input_mut(|i| i.consume_key(m, key));
        if k(Modifiers::COMMAND, Key::K) { self.open_palette(); }
        if k(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || k(Modifiers::COMMAND, Key::Y) { self.redo(); }
        if k(Modifiers::COMMAND, Key::Z) { self.undo(); }
        if k(Modifiers::COMMAND, Key::C) { self.copy(ctx); }
        if k(Modifiers::COMMAND, Key::V) { self.paste(); }
        if k(Modifiers::COMMAND, Key::D) { self.duplicate(); }
        if k(Modifiers::COMMAND, Key::A) { self.select_all(); }
        if k(Modifiers::COMMAND, Key::R) { self.toggle_reverse(); }
        if k(Modifiers::COMMAND, Key::L) { self.detach_audio_selected(); }
        if k(Modifiers::COMMAND | Modifiers::SHIFT, Key::S) { self.open_dialog(DialogKind::SaveAs); }
        if k(Modifiers::COMMAND, Key::S) { self.save(); }
        if k(Modifiers::COMMAND, Key::O) { self.open_dialog(DialogKind::Open); }
        if k(Modifiers::COMMAND, Key::I) { self.open_dialog(DialogKind::Import); }
        if k(Modifiers::COMMAND, Key::E) { self.start_export(); }
        if k(Modifiers::NONE, Key::Space) { self.toggle_play(); }
        if k(Modifiers::NONE, Key::K) { self.pause(); }
        if k(Modifiers::NONE, Key::L) { self.shuttle_key(1.0); }
        if k(Modifiers::NONE, Key::J) { self.shuttle_key(-1.0); }
        if k(Modifiers::NONE, Key::Semicolon) { self.lift_extract(false); }
        if k(Modifiers::NONE, Key::Quote) { self.lift_extract(true); }
        if k(Modifiers::SHIFT, Key::S) { self.split_everything(); }
        if k(Modifiers::NONE, Key::S) { self.split(); }
        if k(Modifiers::NONE, Key::Q) { self.ripple_trim_at(true); }
        if k(Modifiers::NONE, Key::W) { self.ripple_trim_at(false); }
        if k(Modifiers::SHIFT, Key::Z) { self.timeline.fit(&self.project); }
        if k(Modifiers::NONE, Key::Plus) || k(Modifiers::NONE, Key::Equals) { let t = self.time(); self.timeline.zoom_by(1.5, t); }
        if k(Modifiers::NONE, Key::Minus) { let t = self.time(); self.timeline.zoom_by(1.0 / 1.5, t); }
        if k(Modifiers::NONE, Key::N) {
            self.timeline.snap ^= true;
            self.toasts.info(if self.timeline.snap { crate::i18n::t("Magnétisme activé.", "Snapping on.") } else { crate::i18n::t("Magnétisme désactivé.", "Snapping off.") });
        }
        if k(Modifiers::NONE, Key::F1) { self.help_open ^= true; }
        if k(Modifiers::NONE, Key::G) { self.grid ^= true; }
        if k(Modifiers::NONE, Key::ArrowUp) { self.jump_edit(false); }
        if k(Modifiers::NONE, Key::ArrowDown) { self.jump_edit(true); }
        if k(Modifiers::NONE, Key::F) { self.freeze_frame(); }
        if k(Modifiers::SHIFT, Key::I) { self.go_to_mark(false); }
        if k(Modifiers::SHIFT, Key::O) { self.go_to_mark(true); }
        if k(Modifiers::NONE, Key::I) { self.set_in_out(false, self.time()); }
        if k(Modifiers::NONE, Key::O) { self.set_in_out(true, self.time()); }
        if k(Modifiers::SHIFT, Key::X) { self.clear_in_out(); }
        if k(Modifiers::SHIFT, Key::M) { self.remove_marker_near(self.time()); }
        if k(Modifiers::NONE, Key::M) { self.add_marker(self.time()); }
        if k(Modifiers::NONE, Key::Comma) { self.jump_marker(false); }
        if k(Modifiers::NONE, Key::Period) { self.jump_marker(true); }
        if k(Modifiers::SHIFT, Key::Delete) || k(Modifiers::SHIFT, Key::Backspace) { self.delete_selected(true); }
        if k(Modifiers::NONE, Key::Delete) || k(Modifiers::NONE, Key::Backspace) { self.delete_selected(false); }
        let f = 1.0 / self.fps() as f64;
        if k(Modifiers::ALT, Key::ArrowLeft) { self.nudge(-1.0); }
        if k(Modifiers::ALT, Key::ArrowRight) { self.nudge(1.0); }
        if k(Modifiers::SHIFT, Key::ArrowLeft) { self.step(-1.0); }
        if k(Modifiers::SHIFT, Key::ArrowRight) { self.step(1.0); }
        if k(Modifiers::NONE, Key::ArrowLeft) { self.step(-f); }
        if k(Modifiers::NONE, Key::ArrowRight) { self.step(f); }
        if k(Modifiers::NONE, Key::Home) { self.play = None; self.seek(0.0); }
        if k(Modifiers::NONE, Key::End) { self.play = None; self.seek(self.project.duration()); }
        if k(Modifiers::NONE, Key::Escape) {
            if self.notes_open { self.notes_open = false; } else if self.help_open { self.help_open = false; } else if self.lien_open { self.lien_open = false; } else { self.selected = None; }
        }
    }

    /// Clock button: the recent projects (name, folder on the right, full path on hover). A project moved
    /// or deleted since is shown greyed out.
    fn recent_menu(&mut self, ui: &mut egui::Ui) {
        let button = theme::icon_button(ui, icon::RECENT, crate::i18n::t("Projets récents", "Recent projects"));
        if std::mem::take(&mut self.open_recents) { egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&button)); }
        let (mut pick, mut clear) = (None, false);
        egui::Popup::menu(&button).show(|ui| {
            ui.set_min_width(280.0);
            theme::caption(ui, crate::i18n::t("Projets récents", "Recent projects"));
            if self.recents.is_empty() {
                ui.label(egui::RichText::new(crate::i18n::t("Les projets ouverts ou enregistrés apparaîtront ici.", "Projects you open or save will show up here.")).small().color(theme::TEXT_FAINT));
            }
            for p in &self.recents {
                let name = p.file_stem().map_or_else(|| p.display().to_string(), |s| s.to_string_lossy().to_string());
                let folder = p.parent().and_then(|d| d.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                let found = p.is_file();
                let label = if found { name } else { if crate::i18n::english() { format!("{name} (not found)") } else { format!("{name} (introuvable)") } };
                let item = egui::Button::new(label).shortcut_text(folder).min_size(vec2(280.0, 0.0));
                if ui.add_enabled(found, item).on_hover_text(p.display().to_string())
                    .on_disabled_hover_text(if crate::i18n::english() { format!("File not found: {}", p.display()) } else { format!("Fichier introuvable : {}", p.display()) }).clicked() { pick = Some(p.clone()); }
            }
            if !self.recents.is_empty() {
                ui.separator();
                if ui.button(crate::i18n::t("Effacer la liste", "Clear the list")).clicked() { clear = true; }
            }
        });
        if let Some(p) = pick { self.open_project(p); }
        if clear {
            self.recents.clear();
            self.save_recents();
        }
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            // Brand.
            let (r, _) = ui.allocate_exact_size(vec2(26.0, 26.0), egui::Sense::hover());
            ui.painter().rect_filled(r, CornerRadius::same(7), theme::BG3);
            let c = r.center();
            ui.painter().add(egui::Shape::convex_polygon(vec![c + vec2(-4.0, -7.0), c + vec2(7.0, 0.0), c + vec2(-4.0, 7.0)], theme::ACCENT, Stroke::NONE));
            ui.painter().line_segment([c + vec2(-6.0, 6.0), c + vec2(5.0, -7.0)], Stroke::new(2.0, theme::BG3));
            ui.add_space(6.0);
            ui.label(egui::RichText::new(APP_NAME).font(theme::semibold(16.0)).color(theme::TEXT));
            let name = self.project_path.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| crate::i18n::t("Sans titre", "Untitled").into());
            ui.add_space(8.0);
            ui.label(egui::RichText::new(name).color(theme::TEXT_DIM));
            ui.add_space(14.0);
            if theme::icon_button(ui, icon::NEW, crate::i18n::t("Nouveau projet", "New project")).clicked() { self.new_project(); }
            if theme::icon_button(ui, icon::OPEN, crate::i18n::t("Ouvrir un projet (Ctrl+O)", "Open a project (Ctrl+O)")).clicked() { self.open_dialog(DialogKind::Open); }
            self.recent_menu(ui);
            if theme::icon_button(ui, icon::SAVE, crate::i18n::t("Enregistrer (Ctrl+S) · Maj : enregistrer sous", "Save (Ctrl+S) · Shift: save as")).clicked() {
                if ui.input(|i| i.modifiers.shift) { self.open_dialog(DialogKind::SaveAs); } else { self.save(); }
            }
            ui.add_space(10.0);
            let can_undo = self.history.can_undo() || self.snapshot.is_some();
            if theme::icon_button_ex(ui, icon::UNDO, crate::i18n::t("Annuler (Ctrl+Z)", "Undo (Ctrl+Z)"), 30.0, false, can_undo).clicked() { self.undo(); }
            if theme::icon_button_ex(ui, icon::REDO, crate::i18n::t("Rétablir (Ctrl+Y)", "Redo (Ctrl+Y)"), 30.0, false, self.history.can_redo()).clicked() { self.redo(); }
            ui.add_space(10.0);
            ui.spacing_mut().item_spacing.x = 6.0;
            let cur = RESOLUTIONS.iter().find(|r| r.0 == self.project.width && r.1 == self.project.height)
                .map_or(format!("{} × {}", self.project.width, self.project.height), |r| crate::i18n::tr(r.2).to_string());
            egui::ComboBox::from_id_salt("res").selected_text(cur).width(170.0).show_ui(ui, |ui| {
                for (w, h, n) in RESOLUTIONS {
                    if ui.selectable_label(self.project.width == w && self.project.height == h, crate::i18n::tr(n)).clicked() {
                        self.project.width = w;
                        self.project.height = h;
                        self.mark();
                    }
                }
            }).response.on_hover_text(crate::i18n::t("Format du projet", "Project format"));
            egui::ComboBox::from_id_salt("fps").selected_text(if crate::i18n::english() { format!("{} fps", self.project.fps) } else { format!("{} i/s", self.project.fps) }).width(70.0).show_ui(ui, |ui| {
                for f in FPS {
                    if ui.selectable_label(self.project.fps == f, if crate::i18n::english() { format!("{f} fps") } else { format!("{f} i/s") }).clicked() { self.project.fps = f; self.mark(); }
                }
            }).response.on_hover_text(crate::i18n::t("Images par seconde", "Frames per second"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if cfg!(windows) { window_buttons(ui); ui.add_space(6.0); }
                if theme::button(ui, Some(icon::EXPORT), crate::i18n::t("Exporter", "Export"), true, true).on_hover_text(crate::i18n::t("Exporter la vidéo (Ctrl+E)", "Export the video (Ctrl+E)")).clicked() { self.start_export(); }
                if let Some(u) = self.update.clone() {
                    let label = if self.updating { crate::i18n::t("Mise à jour…", "Updating…").to_string() } else { if crate::i18n::english() { format!("Update ({})", u.version) } else { format!("Mettre à jour ({})", u.version) } };
                    let tip = if cfg!(windows) { crate::i18n::t("Télécharger et installer la nouvelle version, puis relancer Raccord", "Download and install the new version, then restart Raccord") } else { crate::i18n::t("Ouvrir la page de la nouvelle version", "Open the new version's page") };
                    let r = theme::button(ui, Some(icon::UPDATE), &label, false, !self.updating).on_hover_text(tip);
                    ui.painter().circle_filled(r.rect.right_top() + vec2(-5.0, 5.0), 3.5, theme::SUCCESS);
                    if r.clicked() { self.start_update(); }
                }
                let lang = if crate::i18n::english() { "EN" } else { "FR" };
                if ui.add(egui::Button::new(egui::RichText::new(lang).size(12.0).strong()).min_size(vec2(30.0, 26.0)))
                    .on_hover_text(crate::i18n::t("Langue : français · cliquer pour passer en anglais", "Language: English · click for French")).clicked() {
                    crate::i18n::choose(!crate::i18n::english());
                }
                if theme::icon_button_ex(ui, icon::INFO, crate::i18n::t("Raccourcis clavier (F1)", "Keyboard shortcuts (F1)"), 30.0, self.help_open, true).clicked() { self.help_open ^= true; }
                let ai_busy = self.ai_last.is_some_and(|t| t.elapsed() < Duration::from_secs(3));
                let tip = match (&self.link, self.ai_enabled) {
                    (Some(_), true) => crate::i18n::t("Lien IA (MCP) : piloter Raccord avec Claude · prêt", "AI link (MCP): drive Raccord with Claude · ready"),
                    (Some(_), false) => crate::i18n::t("Lien IA (MCP) : coupé", "AI link (MCP): off"),
                    (None, _) => crate::i18n::t("Lien IA (MCP) : indisponible", "AI link (MCP): unavailable"),
                };
                let lr = theme::icon_button_ex(ui, icon::LINK, tip, 30.0, self.lien_open || ai_busy, true);
                if ai_busy {
                    ui.painter().circle_filled(lr.rect.right_top() + vec2(-6.0, 6.0), 3.5, theme::SUCCESS);
                    ui.ctx().request_repaint_after(Duration::from_millis(250));
                }
                if lr.clicked() { self.lien_open ^= true; }
                if theme::icon_button_ex(ui, icon::SEARCH, crate::i18n::t("Chercher une action (Ctrl+K)", "Search for an action (Ctrl+K)"), 30.0, self.palette.open, true).clicked() { self.open_palette(); }
                if theme::button(ui, Some(icon::CAMERA), crate::i18n::t("Capturer l’image", "Capture the picture"), false, true).on_hover_text(crate::i18n::t("Enregistrer l’image sous la tête de lecture en PNG", "Save the picture under the playhead as PNG")).clicked() { self.capture_still(); }
                if let Some(r) = &self.rec {
                    let el = r.rec.as_ref().map_or(0.0, |r| r.elapsed());
                    let label = if r.stopping { crate::i18n::t("Finalisation…", "Finishing…").to_string() } else { if crate::i18n::english() { format!("Stop · {}", fmt_dur(el)) } else { format!("Arrêter · {}", fmt_dur(el)) } };
                    if theme::button(ui, Some(icon::STOP), &label, false, !r.stopping).on_hover_text(crate::i18n::t("Arrêter l’enregistrement de l’écran", "Stop the screen recording")).clicked() { self.stop_recording(); }
                    let pulse = (ui.input(|i| i.time) * 3.0).sin() as f32 * 0.5 + 0.5;
                    let (rr, _) = ui.allocate_exact_size(vec2(14.0, 14.0), egui::Sense::hover());
                    ui.painter().circle_filled(rr.center(), 4.0 + pulse * 1.5, theme::DANGER);
                    ui.ctx().request_repaint_after(Duration::from_millis(50));
                }
            });
        });
    }

    /// Playback, edit tools and preview zoom under the preview: one row, or two in a narrow window so
    /// that no tool is cut off.
    fn transport(&mut self, ui: &mut egui::Ui) {
        if ui.available_width() >= TRANSPORT_ONE_ROW {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                self.playback_controls(ui);
                ui.add_space(10.0);
                self.edit_tools(ui);
                self.preview_zoom(ui);
            });
        } else {
            ui.horizontal(|ui| { ui.spacing_mut().item_spacing.x = 2.0; self.playback_controls(ui); });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                self.edit_tools(ui);
                self.preview_zoom(ui);
            });
        }
    }

    /// Start, play / pause, end, time, level meter.
    fn playback_controls(&mut self, ui: &mut egui::Ui) {
        {
            let playing = self.play.is_some();
            if theme::icon_button(ui, icon::SKIP_BACK, crate::i18n::t("Début (Origine)", "Start (Home)")).clicked() { self.play = None; self.seek(0.0); }
            // Big round play button.
            let (r, resp) = ui.allocate_exact_size(vec2(38.0, 38.0), egui::Sense::click());
            let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.12);
            let pr = ui.ctx().animate_bool_with_time(resp.id.with("p"), resp.is_pointer_button_down_on(), 0.08);
            if h > 0.0 { ui.painter().add(egui::Shadow { offset: [0, 2], blur: 14, spread: 0, color: theme::ACCENT.gamma_multiply(0.35 * h) }.as_shape(r.shrink(2.0), CornerRadius::same(18))); }
            ui.painter().circle_filled(r.center(), 17.0 - pr * 1.5, theme::ACCENT.lerp_to_gamma(theme::ACCENT_HI, h));
            ui.painter().text(r.center() + vec2(if playing { 0.0 } else { 1.0 }, 0.0), Align2::CENTER_CENTER, if playing { icon::PAUSE } else { icon::PLAY }, theme::icon_font(15.0), theme::ON_ACCENT);
            if resp.on_hover_text(crate::i18n::t("Lecture / pause (Espace · J K L)", "Play / pause (Space · J K L)")).clicked() { self.toggle_play(); }
            if theme::icon_button(ui, icon::SKIP_FWD, crate::i18n::t("Fin (Fin)", "End (End)")).clicked() { self.play = None; self.seek(self.project.duration()); }
            ui.add_space(8.0);
            ui.label(egui::RichText::new(format_timecode(self.time(), self.fps())).font(FontId::monospace(15.0)).color(theme::TEXT));
            ui.label(egui::RichText::new(format!(" / {}", format_timecode(self.project.duration(), self.fps()))).font(FontId::monospace(12.0)).color(theme::TEXT_DIM));
            ui.add_space(8.0);
            // Level meter: peaks of the sound being played, falling back slowly.
            let lv = self.play.as_ref().and_then(|p| p.audio.as_ref()).map_or([0.0; 2], |a| a.levels());
            let fall = (-ui.input(|i| i.stable_dt).min(0.1) * 5.0).exp();
            for (v, l) in self.vu.iter_mut().zip(lv) { *v = l.max(*v * fall); }
            vu_meter(ui, self.vu);
            if self.vu.iter().any(|v| *v > 0.002) { ui.ctx().request_repaint(); }
        }
    }

    /// Split, delete, duplicate, freeze, markers.
    fn edit_tools(&mut self, ui: &mut egui::Ui) {
        {
            let sel = self.selected.is_some();
            if theme::icon_button(ui, icon::CUT, crate::i18n::t("Scinder à la tête de lecture (S)", "Split at the playhead (S)")).clicked() { self.split(); }
            if theme::icon_button_ex(ui, icon::DELETE, crate::i18n::t("Supprimer (Suppr) · Maj+Suppr : supprimer et resserrer", "Delete (Del) · Shift+Del: delete and close the gap"), 30.0, false, sel).clicked() {
                let ripple = ui.input(|i| i.modifiers.shift);
                self.delete_selected(ripple);
            }
            if theme::icon_button_ex(ui, icon::COPY, crate::i18n::t("Dupliquer (Ctrl+D)", "Duplicate (Ctrl+D)"), 30.0, false, sel).clicked() { self.duplicate(); }
            if theme::icon_button_ex(ui, icon::PHOTO, crate::i18n::t("Arrêt sur image de 2 s (F)", "2 s freeze frame (F)"), 30.0, self.freezing, !self.freezing).clicked() { self.freeze_frame(); }
            let voice = self.voice_recording();
            let tip = if voice { crate::i18n::t("Arrêter la voix off et la placer sur la timeline", "Stop the voice-over and put it on the timeline") } else { crate::i18n::t("Voix off : le micro enregistre pendant la lecture", "Voice-over: the microphone records during playback") };
            if theme::icon_button_ex(ui, icon::MIC, tip, 30.0, voice, true).clicked() { self.toggle_voice(); }
            ui.add_space(6.0);
            if theme::icon_button(ui, icon::FLAG, crate::i18n::t("Ajouter un marqueur (M) · Maj+M : retirer", "Add a marker (M) · Shift+M: remove")).clicked() { self.add_marker(self.time()); }
            if theme::icon_button_ex(ui, icon::PREV_MARK, crate::i18n::t("Marqueur précédent ( , )", "Previous marker ( , )"), 30.0, false, !self.project.markers.is_empty()).clicked() { self.jump_marker(false); }
            if theme::icon_button_ex(ui, icon::NEXT_MARK, crate::i18n::t("Marqueur suivant ( . )", "Next marker ( . )"), 30.0, false, !self.project.markers.is_empty()).clicked() { self.jump_marker(true); }
        }
    }

    /// Preview zoom and framing grid, at the right end of their row (the zoom used to cover the picture):
    /// four zoom buttons, or a short menu when they would cover the tools on the left.
    fn preview_zoom(&mut self, ui: &mut egui::Ui) {
        let zooms = [(PreviewZoom::Fit, crate::i18n::t("Ajuster", "Fit")), (PreviewZoom::Z50, "50 %"), (PreviewZoom::Z100, "100 %"), (PreviewZoom::Z200, "200 %")];
        // Room kept for the grid button, left of the zoom.
        const GRID_W: f32 = 36.0;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.available_width() >= theme::segmented_width(ui, &zooms) + 12.0 + GRID_W {
                theme::segmented(ui, "pzoom", &mut self.zoom, &zooms);
            } else if ui.available_width() >= 96.0 + GRID_W {
                let cur = zooms.iter().find(|z| z.0 == self.zoom).map_or(crate::i18n::t("Ajuster", "Fit"), |z| z.1);
                egui::ComboBox::from_id_salt("pzoom_menu").selected_text(cur).width(80.0).show_ui(ui, |ui| {
                    for (z, l) in zooms { ui.selectable_value(&mut self.zoom, z, l); }
                }).response.on_hover_text(crate::i18n::t("Zoom de l’aperçu", "Preview zoom"));
            }
            if ui.available_width() >= 32.0 {
                ui.add_space(4.0);
                if theme::icon_button_ex(ui, icon::GRID, crate::i18n::t("Grille de cadrage (G) : tiers, centre et zones de sécurité", "Framing grid (G): thirds, centre and safe areas"), 30.0, self.grid, true).clicked() { self.grid ^= true; }
            }
        });
    }

    fn preview_area(&mut self, ui: &mut egui::Ui, hovering_files: bool) {
        let avail = ui.available_rect_before_wrap();
        let (pw, ph) = (self.project.width as f32, self.project.height as f32);
        ui.painter().rect_filled(avail, CornerRadius::same(theme::R_MD), theme::BG0);
        let inner = avail.shrink(10.0);
        let rect = match self.zoom {
            PreviewZoom::Fit => inner,
            z => {
                let k = match z { PreviewZoom::Z50 => 0.5, PreviewZoom::Z200 => 2.0, _ => 1.0 } / ui.ctx().pixels_per_point();
                Rect::from_center_size(inner.center(), vec2(pw * k, ph * k))
            }
        };
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        child.set_clip_rect(inner.intersect(ui.clip_rect()));
        let canvas = self.preview.paint(&mut child, &self.project, self.playhead);
        if self.grid { crate::preview::paint_guides(&child.painter().with_clip_rect(canvas), canvas); }
        ui.allocate_rect(avail, egui::Sense::hover());
        if self.project.tracks.iter().all(|t| t.clips.is_empty()) {
            ui.painter().rect_filled(inner, CornerRadius::same(theme::R_SM), theme::BG0);
            let pulse = ui.ctx().animate_bool_with_time(Id::new("empty_pulse"), hovering_files || self.drag.is_some(), 0.25);
            let frame = theme::empty_state(ui.painter(), inner, pulse);
            self.empty_actions(ui, frame, inner);
        } else {
            let visible = inner.intersect(ui.clip_rect());
            self.preview_edit(ui, canvas, visible);
        }
    }

    fn handle_library(&mut self, actions: Vec<library::Action>) {
        use library::Action as A;
        for a in actions {
            match a {
                A::Import => self.open_dialog(DialogKind::Import),
                A::Record => if self.rec.is_some() { self.stop_recording() } else { self.open_recorder() },
                A::RemoveMedia(id) => self.remove_media(id),
                A::AppendMedia(id) => self.append_media(id),
                A::InsertMedia(id) => self.insert_media(id),
                A::ToggleAutoAdd => self.auto_add ^= true,
                A::Drag(p) => self.drag = Some(p),
                A::ApplyTransition(k) => self.apply_transition(None, k),
                A::ApplyTransitionAll(k) => self.apply_transition_all(k),
                A::ApplyPreset(p) => self.apply_preset(None, p),
                A::AddTitle(i) => { let t = self.time(); self.add_title(i, None, t); }
                A::AddShape(k) => { let t = self.time(); self.add_shape(k, None, t); }
                A::ImportSubtitles => self.open_dialog(DialogKind::Subtitles),
            }
        }
    }

    /// Runs a command of a clip's right-click menu on that clip (selected first).
    fn clip_cmd(&mut self, id: u64, cmd: timeline::ClipCmd, ctx: &Context) {
        use timeline::ClipCmd as C;
        if find_clip(&self.project, id).is_none() { return; }
        self.selected = Some(id);
        match cmd {
            C::Split => self.split(),
            C::Duplicate => self.duplicate(),
            C::Copy => self.copy(ctx),
            C::Reverse => self.toggle_reverse(),
            C::Freeze => self.freeze_frame(),
            C::DetachAudio => self.detach_audio_selected(),
            C::RemoveTransition => self.remove_transition(id),
            C::Delete => self.delete_selected(false),
            C::RippleDelete => self.delete_selected(true),
        }
    }

    fn detach_audio_selected(&mut self) {
        let Some((ti, _)) = self.selected.and_then(|id| find_clip(&self.project, id)) else { self.toasts.info(crate::i18n::t("Sélectionnez un clip vidéo avec du son.", "Select a video clip with sound.")); return };
        if self.track_locked(ti) { return; }
        match detach_audio(&mut self.project, self.selected.unwrap_or_default()) {
            Ok(_) => { self.mark(); self.toasts.ok(crate::i18n::t("Audio détaché sur une piste audio : réglez-le ou coupez-le à part.", "Audio detached to an audio track: adjust or cut it separately.")); }
            Err(e) => self.toasts.info(e),
        }
    }

    fn remove_transition(&mut self, id: u64) {
        let Some((ti, ci)) = find_clip(&self.project, id) else { return };
        if self.track_locked(ti) { return; }
        if self.project.tracks[ti].clips[ci].transition.take().is_some() { self.mark(); self.toasts.info(crate::i18n::t("Transition retirée.", "Transition removed.")); }
    }

    fn handle_timeline(&mut self, evs: Vec<timeline::Event>, ctx: &Context) {
        use timeline::Event as E;
        for e in evs {
            match e {
                E::Seek(t) => self.seek(t),
                E::Select(s) => { self.selected = s; self.x.multi.clear(); }
                E::ToggleSelect(id) => self.toggle_select(id),
                E::SelectMany(ids) => self.select_many(ids),
                E::Overlap => self.toasts.info(crate::i18n::t("Un clip chevauchait un autre clip : il est placé au premier espace libre.", "A clip overlapped another clip: it was placed in the first free space.")),
                E::ClipCmd(id, cmd) => self.clip_cmd(id, cmd, ctx),
                E::DropMedia { media, track, time } => self.add_media_clip(media, track, time),
                E::ToggleMute(ti) => if let Some(t) = self.project.tracks.get_mut(ti) { t.muted ^= true; self.mark(); },
                E::ToggleHidden(ti) => if let Some(t) = self.project.tracks.get_mut(ti) { t.hidden ^= true; self.mark(); },
                E::ToggleLocked(ti) => if let Some(t) = self.project.tracks.get_mut(ti) { t.locked ^= true; self.mark(); },
                E::Edited => self.mark(),
                E::DropTransition { clip, kind } => self.apply_transition(Some(clip), kind),
                E::DropPreset { clip, preset } => self.apply_preset(Some(clip), preset),
                E::DropShape { kind, track, time } => self.add_shape(kind, Some(track), time),
                E::DropTitle { track, time } => self.add_title(self.library.title_preset, Some(track), time),
                E::AddTrack(kind) => { add_track(&mut self.project, kind); self.mark(); }
                E::RemoveTrack(ti) => {
                    let n = self.project.tracks.get(ti).map_or(0, |t| t.clips.len());
                    match remove_track(&mut self.project, ti) {
                        Ok(()) => {
                            self.fix_selection();
                            self.clipboard = self.clipboard.take().map(|(t, c)| (t.min(self.project.tracks.len().saturating_sub(1)), c));
                            self.mark();
                            if n > 0 { self.toasts.info(if crate::i18n::english() { format!("Track deleted with {n} clip(s). Ctrl+Z to undo.") } else { format!("Piste supprimée avec {n} clip(s). Ctrl+Z pour annuler.") }); }
                        }
                        Err(e) => self.toasts.info(e),
                    }
                }
                E::AddMarker(t) => self.add_marker(t),
                E::SetInOut(out, t) => self.set_in_out(out, t),
                E::ClearInOut => self.clear_in_out(),
                E::RemoveMarker(i) => if i < self.project.markers.len() { self.project.markers.remove(i); self.mark(); },
            }
        }
    }

    fn export_dialog(&mut self, ctx: &Context) {
        let Some(ex) = &mut self.export else { return };
        let mut close = false;
        let mut choose_file = None;
        let modal = egui::Modal::new(Id::new("export_modal")).frame(egui::Frame::new().fill(theme::BG2).corner_radius(CornerRadius::same(12)).inner_margin(20).stroke(Stroke::new(1.0, theme::BORDER)));
        match ex {
            ExportUi::Setup => {
                let s = &mut self.export_settings;
                let (pw, ph) = (self.project.width, self.project.height);
                let dur = self.project.duration();
                let in_out = self.project.in_out();
                let fps = self.project.fps.max(1);
                modal.show(ctx, |ui| {
                    ui.set_width(440.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(icon::EXPORT).font(theme::icon_font(18.0)).color(theme::ACCENT));
                        ui.label(egui::RichText::new(crate::i18n::t("Exporter", "Export")).font(theme::semibold(18.0)));
                    });
                    let shown = s.range.map_or(dur, |(a, b)| b - a);
                    ui.label(egui::RichText::new(if crate::i18n::english() { format!("Duration {} · project {} × {}", fmt_dur(shown), pw, ph) } else { format!("Durée {} · projet {} × {}", fmt_dur(shown), pw, ph) }).small().color(theme::TEXT_DIM));
                    ui.add_space(theme::S3);
                    if let Some((a, b)) = in_out {
                        theme::caption(ui, crate::i18n::t("Partie exportée", "Exported part"));
                        let range_label = if crate::i18n::english() { format!("From {} to {}", format_timecode(a, fps), format_timecode(b, fps)) } else { format!("De {} à {}", format_timecode(a, fps), format_timecode(b, fps)) };
                        theme::segmented(ui, "ex_range", &mut s.range, &[(None, crate::i18n::t("Tout le montage", "The whole edit")), (Some((a, b)), range_label.as_str())]);
                        ui.label(egui::RichText::new(crate::i18n::t("Points de début et de fin : touches I et O, ou clic droit sur la règle.", "In and out points: keys I and O, or right click on the ruler.")).small().color(theme::TEXT_DIM));
                        ui.add_space(theme::S2);
                    }
                    theme::caption(ui, crate::i18n::t("Préréglages", "Presets"));
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                        for (name, desc, fmt, h, q) in EXPORT_PRESETS {
                            let on = s.format == fmt && s.quality == q && (fmt == Format::Mp3 || s.height == h);
                            if theme::chip(ui, crate::i18n::tr(name), on).on_hover_text(crate::i18n::tr(desc)).clicked() { s.format = fmt; s.height = h; s.quality = q; }
                        }
                    });
                    ui.add_space(theme::S2);
                    theme::caption(ui, "Format");
                    theme::segmented(ui, "ex_fmt", &mut s.format, &[(Format::Mp4, crate::i18n::t("Vidéo MP4", "MP4 video")), (Format::Gif, crate::i18n::t("GIF animé", "Animated GIF")), (Format::Mp3, crate::i18n::t("Audio MP3", "MP3 audio"))]);
                    ui.add_space(theme::S2);
                    if s.format != Format::Mp3 {
                        theme::caption(ui, crate::i18n::t("Résolution", "Resolution"));
                        theme::segmented(ui, "ex_h", &mut s.height, &[(0, crate::i18n::t("Projet", "Project")), (2160, "4K"), (1080, "1080p"), (720, "720p"), (480, "480p")]);
                        ui.add_space(theme::S2);
                    }
                    if s.format == Format::Mp4 && s.height == 1920 && pw >= ph {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new(crate::i18n::t("Le projet est horizontal : passez-le en vertical pour TikTok, Reels et Shorts.", "The project is horizontal: make it vertical for TikTok, Reels and Shorts.")).small().color(theme::warn()));
                            if ui.small_button(crate::i18n::t("Passer en 1080 × 1920", "Switch to 1080 × 1920")).clicked() { ui.data_mut(|d| d.insert_temp(Id::new("want_vertical"), true)); }
                        });
                        ui.add_space(theme::S2);
                    }
                    theme::caption(ui, crate::i18n::t("Qualité", "Quality"));
                    theme::segmented(ui, "ex_q", &mut s.quality, &[(Quality::Rapide, crate::i18n::t("Rapide", "Fast")), (Quality::Standard, "Standard"), (Quality::Haute, crate::i18n::t("Haute", "High"))]);
                    let hint = match (s.format, s.quality) {
                        (Format::Mp3, _) => crate::i18n::t("Seulement le son du montage.", "Only the edit's sound."),
                        (Format::Gif, _) => crate::i18n::t("Idéal pour un extrait court, sans son.", "Best for a short clip, without sound."),
                        (_, Quality::Rapide) => crate::i18n::t("Fichier plus lourd, export plus rapide.", "Bigger file, faster export."),
                        (_, Quality::Standard) => crate::i18n::t("Bon équilibre entre taille et qualité.", "Good balance between size and quality."),
                        (_, Quality::Haute) => crate::i18n::t("Meilleure image, export plus long.", "Best picture, longer export."),
                    };
                    ui.label(egui::RichText::new(hint).small().color(theme::TEXT_DIM));
                    if s.format == Format::Mp4 {
                        ui.add_space(theme::S2);
                        match crate::export::gpu_encoder_known() {
                            Some(Some(enc)) => {
                                theme::pill_toggle(ui, &mut s.gpu, &(if crate::i18n::english() { format!("Encode with the graphics card ({})", crate::export::encoder_label(enc)) } else { format!("Encoder avec la carte graphique ({})", crate::export::encoder_label(enc)) }))
                                    .on_hover_text(crate::i18n::t("Bien plus rapide. Si la carte refuse, l’export reprend tout seul sur le processeur.", "Much faster. If the card refuses, the export goes on by itself on the processor."));
                            }
                            Some(None) => { ui.label(egui::RichText::new(crate::i18n::t("Pas d’encodeur de carte graphique : l’export utilise le processeur.", "No graphics card encoder: the export uses the processor.")).small().color(theme::TEXT_DIM)); }
                            None => { ui.label(egui::RichText::new(crate::i18n::t("Recherche de la carte graphique…", "Looking for the graphics card…")).small().color(theme::TEXT_DIM)); }
                        }
                    }
                    if s.format != Format::Gif {
                        ui.add_space(theme::S2);
                        theme::pill_toggle(ui, &mut s.loudness, crate::i18n::t("Volume normalisé (−14 LUFS)", "Normalized loudness (−14 LUFS)"))
                            .on_hover_text(crate::i18n::t("Le son du fichier est mesuré, puis monté ou baissé d’un seul coup au niveau conseillé par YouTube et les plateformes d’écoute.", "The file's sound is measured, then raised or lowered at once to the level YouTube and streaming platforms recommend."));
                        ui.label(egui::RichText::new(crate::i18n::t("Appliqué au fichier exporté seulement : la lecture dans Raccord ne change pas.", "Applied to the exported file only: playback in Raccord does not change.")).small().color(theme::TEXT_DIM));
                    }
                    ui.add_space(theme::S4);
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if theme::button(ui, Some(icon::FOLDER), crate::i18n::t("Choisir le fichier…", "Choose the file…"), true, true).clicked() { choose_file = Some(s.format); }
                            if theme::button(ui, None, crate::i18n::t("Annuler", "Cancel"), false, true).clicked() { close = true; }
                        });
                    });
                });
            }
            ExportUi::Running { job, out, cancelled, error, started } => {
                let state = if let Some(e) = error { ExportState::Failed(e.clone()) } else if *cancelled { ExportState::Failed(crate::i18n::t("Export annulé.", "Export cancelled.").into()) } else {
                    job.as_ref().map_or(ExportState::Failed(crate::i18n::t("erreur interne", "internal error").into()), |j| guard(|| Ok(j.state())).unwrap_or(ExportState::Failed(crate::i18n::t("erreur interne", "internal error").into())))
                };
                modal.show(ctx, |ui| {
                    ui.set_width(440.0);
                    ui.label(egui::RichText::new(match state { ExportState::Running(_) => crate::i18n::t("Export en cours…", "Exporting…"), ExportState::Done => crate::i18n::t("Export terminé", "Export finished"), ExportState::Failed(_) => crate::i18n::t("Export interrompu", "Export stopped") }).font(theme::semibold(18.0)));
                    ui.add(egui::Label::new(egui::RichText::new(out.display().to_string()).small().color(theme::TEXT_DIM)).truncate());
                    ui.add_space(theme::S3);
                    match &state {
                        ExportState::Running(p) => {
                            let shown = ui.ctx().animate_value_with_time(Id::new("ex_prog"), *p, 0.3);
                            progress_bar(ui, shown, ui.input(|i| i.time) as f32);
                            let el = started.elapsed().as_secs_f64();
                            let eta = if *p > 0.03 { if crate::i18n::english() { format!(" · about {} left", fmt_dur(el / *p as f64 * (1.0 - *p as f64))) } else { format!(" · reste environ {}", fmt_dur(el / *p as f64 * (1.0 - *p as f64))) } } else { String::new() };
                            // Before ffmpeg encodes: what is being prepared (titles can take a while).
                            let stage = job.as_ref().map(|j| j.stage()).unwrap_or_default();
                            let text = if stage.is_empty() { format!("{:.0} %{eta}", p * 100.0) } else { stage };
                            ui.label(egui::RichText::new(text).small().color(theme::TEXT_DIM));
                            ui.add_space(theme::S2);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if theme::button(ui, Some(icon::CLOSE), crate::i18n::t("Annuler", "Cancel"), false, true).clicked() {
                                    if let Some(j) = job { let _ = guard(|| { j.cancel(); Ok(()) }); }
                                    *job = None;
                                    *cancelled = true;
                                }
                            });
                            ui.ctx().request_repaint_after(Duration::from_millis(33));
                        }
                        ExportState::Done => {
                            progress_bar(ui, 1.0, 0.0);
                            ui.add_space(theme::S2);
                            ui.horizontal(|ui| {
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if theme::button(ui, Some(icon::PLAY), crate::i18n::t("Lire", "Play"), true, true).clicked() { open_path(out); }
                                    if theme::button(ui, Some(icon::FOLDER), crate::i18n::t("Ouvrir le dossier", "Open the folder"), false, true).clicked() { reveal_path(out); }
                                    if theme::button(ui, None, crate::i18n::t("Fermer", "Close"), false, true).clicked() { close = true; }
                                });
                            });
                        }
                        ExportState::Failed(e) => {
                            ui.colored_label(theme::DANGER, e);
                            ui.add_space(theme::S2);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if theme::button(ui, None, crate::i18n::t("Fermer", "Close"), false, true).clicked() { close = true; }
                            });
                        }
                    }
                });
            }
        }
        if close { self.export = None; }
        if let Some(f) = choose_file { self.open_dialog(DialogKind::Export(f)); }
    }

    fn recorder_panel(&mut self, ctx: &Context) {
        if !self.rec_panel { return; }
        let mut close = false;
        let mut start = false;
        egui::Modal::new(Id::new("rec_modal")).frame(egui::Frame::new().fill(theme::BG2).corner_radius(CornerRadius::same(12)).inner_margin(20).stroke(Stroke::new(1.0, theme::BORDER))).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(icon::RECORD).font(theme::icon_font(18.0)).color(theme::DANGER));
                ui.label(egui::RichText::new(crate::i18n::t("Enregistrer l’écran", "Record the screen")).font(theme::semibold(18.0)));
            });
            ui.label(egui::RichText::new(crate::i18n::t("La vidéo est ajoutée aux médias à l’arrêt.", "The video is added to the media when you stop.")).small().color(theme::TEXT_DIM));
            ui.add_space(theme::S3);
            theme::caption(ui, crate::i18n::t("Zone", "Area"));
            let mut zone = 0;
            theme::segmented(ui, "rec_zone", &mut zone, &[(0, crate::i18n::t("Plein écran", "Full screen"))]);
            ui.add_space(theme::S2);
            theme::caption(ui, "Microphone");
            let mics = self.mics.clone().unwrap_or_default();
            let cur = self.rec_opts.microphone.clone().unwrap_or_else(|| crate::i18n::t("Aucun son", "No sound").into());
            egui::ComboBox::from_id_salt("rec_mic").selected_text(cur).width(360.0).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.rec_opts.microphone, None, crate::i18n::t("Aucun son", "No sound"));
                for m in &mics { ui.selectable_value(&mut self.rec_opts.microphone, Some(m.clone()), m); }
            });
            if mics.is_empty() { ui.label(egui::RichText::new(crate::i18n::t("Aucun microphone détecté.", "No microphone found.")).small().color(theme::TEXT_FAINT)); }
            ui.add_space(theme::S2);
            ui.horizontal(|ui| {
                theme::pill_toggle(ui, &mut self.rec_opts.cursor, crate::i18n::t("Afficher le curseur", "Show the cursor"));
                ui.add_space(12.0);
                theme::segmented(ui, "rec_fps", &mut self.rec_opts.fps, &[(30, crate::i18n::t("30 i/s", "30 fps")), (60, crate::i18n::t("60 i/s", "60 fps"))]);
            });
            ui.add_space(theme::S4);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::button(ui, Some(icon::RECORD), crate::i18n::t("Démarrer", "Start"), true, true).clicked() { start = true; }
                if theme::button(ui, None, crate::i18n::t("Annuler", "Cancel"), false, true).clicked() { close = true; }
            });
        });
        if close { self.rec_panel = false; }
        if start { self.start_recording(); }
    }

    /// Borderless window (Windows): the pointer near an edge or corner resizes it.
    fn resize_edges(&self, ctx: &Context) {
        use egui::{CursorIcon as C, ResizeDirection as D};
        if ctx.input(|i| i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false)) { return; }
        let Some(p) = ctx.input(|i| i.pointer.hover_pos()) else { return };
        let r = ctx.content_rect();
        let m = 5.0;
        let (l, rt, t, b) = (p.x - r.left() < m, r.right() - p.x < m, p.y - r.top() < m, r.bottom() - p.y < m);
        let d = match (l, rt, t, b) {
            (true, _, true, _) => (D::NorthWest, C::ResizeNorthWest),
            (_, true, true, _) => (D::NorthEast, C::ResizeNorthEast),
            (true, _, _, true) => (D::SouthWest, C::ResizeSouthWest),
            (_, true, _, true) => (D::SouthEast, C::ResizeSouthEast),
            (true, ..) => (D::West, C::ResizeWest),
            (_, true, ..) => (D::East, C::ResizeEast),
            (_, _, true, _) => (D::North, C::ResizeNorth),
            (_, _, _, true) => (D::South, C::ResizeSouth),
            _ => return,
        };
        ctx.set_cursor_icon(d.1);
        if ctx.input(|i| i.pointer.primary_pressed()) { ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(d.0)); }
    }

    fn notes_window(&mut self, ctx: &Context) {
        if !self.notes_open { return; }
        let mut close = false;
        egui::Modal::new(Id::new("notes_modal")).frame(egui::Frame::new().fill(theme::BG2).corner_radius(CornerRadius::same(12)).inner_margin(20).stroke(Stroke::new(1.0, theme::BORDER))).show(ctx, |ui| {
            ui.set_width(480.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(icon::UPDATE).font(theme::icon_font(18.0)).color(theme::ACCENT));
                ui.label(egui::RichText::new(if crate::i18n::english() { format!("What's new in Raccord {}", env!("CARGO_PKG_VERSION")) } else { format!("Nouveautés de Raccord {}", env!("CARGO_PKG_VERSION")) }).font(theme::semibold(18.0)));
            });
            // A long patch note scrolls, so « Fermer » always stays on screen.
            let max_h = (ctx.content_rect().height() - 150.0).max(120.0);
            egui::ScrollArea::vertical().id_salt("notes_scroll").max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
                for (title, items) in parse_notes(if crate::i18n::english() { PATCH_NOTES_EN } else { PATCH_NOTES }) {
                    ui.add_space(theme::S2);
                    ui.label(egui::RichText::new(title).font(theme::semibold(14.0)).color(theme::ACCENT_HI));
                    for it in items {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("•").color(theme::ACCENT));
                            ui.label(egui::RichText::new(it).color(theme::TEXT));
                        });
                    }
                }
            });
            ui.add_space(theme::S3);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::button(ui, None, crate::i18n::t("Fermer", "Close"), true, true).clicked() { close = true; }
            });
        });
        if close { self.notes_open = false; }
    }

    fn help_window(&mut self, ctx: &Context) {
        if !self.help_open { return; }
        let mut close = false;
        egui::Modal::new(Id::new("help_modal")).frame(egui::Frame::new().fill(theme::BG2).corner_radius(CornerRadius::same(12)).inner_margin(20).stroke(Stroke::new(1.0, theme::BORDER))).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(icon::INFO).font(theme::icon_font(18.0)).color(theme::ACCENT));
                ui.label(egui::RichText::new(crate::i18n::t("Raccourcis clavier", "Keyboard shortcuts")).font(theme::semibold(18.0)));
            });
            ui.add_space(theme::S2);
            // The list scrolls in a short window, so « Fermer » always stays on screen.
            let max_h = (ctx.content_rect().height() - 150.0).max(120.0);
            egui::ScrollArea::vertical().max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
                egui::Grid::new("help_grid").num_columns(2).spacing(vec2(16.0, 3.0)).striped(false).show(ui, |ui| {
                    for (k, a) in SHORTCUTS {
                        ui.label(egui::RichText::new(crate::i18n::tr(k)).font(FontId::monospace(12.5)).color(theme::ACCENT_HI));
                        ui.label(egui::RichText::new(crate::i18n::tr(a)).color(theme::TEXT));
                        ui.end_row();
                    }
                });
            });
            ui.add_space(theme::S3);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::button(ui, None, crate::i18n::t("Fermer", "Close"), true, true).clicked() { close = true; }
            });
        });
        if close { self.help_open = false; }
    }

    /// Screenshot mode, run from `App::logic`: eframe skips `App::ui` while the window is minimized
    /// or occluded, so driving this from `ui` left the capture (or the final Close) pending forever.
    fn screenshot_step(&mut self, ctx: &Context) {
        if self.shot.is_none() { return; }
        ctx.request_repaint();
        let assets_ready = self.project.media.iter().all(|m| {
            (m.kind == MediaType::Audio || self.thumbs.contains_key(&m.id) || self.media_failed.contains(&(m.id, false)))
                && (!(m.has_audio || m.kind == MediaType::Audio) || self.waves.contains_key(&m.id) || self.media_failed.contains(&(m.id, true)))
        });
        let ready = self.workers.idle() && self.importing == 0 && assets_ready && self.preview.ready(&self.project, self.playhead);
        let Some(shot) = &mut self.shot else { return };
        let step = shot.step(ready, Instant::now());
        if step != ShotStep::Close && step != ShotStep::GiveUp {
            // Keep running the ui (which loads the preview) and painting while hidden.
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
        }
        match step {
            ShotStep::Wait => {}
            ShotStep::StartPlay => self.start_play(),
            ShotStep::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            ShotStep::GiveUp => {
                eprintln!("Capture impossible : la fenêtre n'a pas été dessinée.");
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ShotStep::Capture => {
                let (out, done) = (shot.out.clone(), shot.done.clone());
                ctx.request_screenshot(move |img| {
                    let [w, h] = img.size();
                    match image::RgbaImage::from_raw(w as u32, h as u32, img.as_raw().to_vec()) {
                        Some(i) => if let Err(e) = i.save(&out) { eprintln!("Capture impossible : {e}") },
                        None => eprintln!("Capture impossible"),
                    }
                    done.store(true, Ordering::Release);
                });
            }
        }
    }
}

fn fmt_dur(d: f64) -> String { format!("{}:{:02}", (d / 60.0).floor() as i64, (d % 60.0).floor() as i64) }

/// Accent progress bar with a moving sheen.
fn progress_bar(ui: &mut egui::Ui, p: f32, time: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 10.0), egui::Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::same(5), theme::BG0);
    let fill = Rect::from_min_size(r.min, vec2(r.width() * p.clamp(0.0, 1.0), r.height()));
    ui.painter().rect_filled(fill, CornerRadius::same(5), theme::ACCENT);
    if p < 1.0 && fill.width() > 12.0 {
        let x = fill.left() + (time * 0.8).fract() * (fill.width() + 60.0) - 30.0;
        let sheen = Rect::from_center_size(pos2(x, fill.center().y), vec2(40.0, fill.height())).intersect(fill);
        ui.painter().rect_filled(sheen, CornerRadius::same(5), Color32::from_white_alpha(50));
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if let Some(r) = self.rec.as_mut().and_then(|r| r.rec.take()) { let _ = r.stop(); }
        // Never in tests (`no_state`), even one that turned autosave on.
        if self.autosave && !self.no_state {
            if let Some(s) = self.snapshot.take() { self.history.push(s); self.unsaved_autosave = true; }
            if self.unsaved_autosave { let _ = write_project(&autosave_path(), &self.project); }
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        // Not in `ui`: eframe skips `ui` while the window is minimized or occluded. The AI may edit
        // a minimized window, and its changes are saved like the others.
        self.screenshot_step(ctx);
        self.poll_link(ctx);
        if let Some(due) = self.autosave_due {
            if self.no_state {
                self.autosave_due = None;
            } else if Instant::now() >= due {
                self.autosave_due = None;
                self.unsaved_autosave = false;
                self.workers.save(autosave_path(), self.project.clone());
            } else {
                ctx.request_repaint_after(due - Instant::now());
            }
        }
    }
    fn raw_input_hook(&mut self, _ctx: &Context, raw_input: &mut egui::RawInput) {
        // A minimized window has no size (screen_rect None) and egui would then lay the ui out on a
        // huge default area: capture at the last real size, or the initial window size.
        if let Some(shot) = &mut self.shot {
            match raw_input.screen_rect {
                Some(r) => shot.screen = r,
                None => raw_input.screen_rect = Some(shot.screen),
            }
        }
    }
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        // Windows places a maximized borderless window a few pixels past the screen edges (where the
        // frame would be): the interface is drawn inside the visible part.
        let over = ui.ctx().input(|i| {
            let v = i.viewport();
            if cfg!(windows) && v.maximized == Some(true) { v.outer_rect.map_or(0.0, |r| (-r.min.x).max(0.0)) } else { 0.0 }
        });
        if over > 0.0 {
            ui.painter().rect_filled(ui.max_rect(), CornerRadius::ZERO, theme::BG1);
            let r = ui.max_rect().shrink(over);
            let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(r));
            inner.set_clip_rect(r);
            self.ui_body(&mut inner, frame);
        } else {
            self.ui_body(ui, frame);
        }
    }
}

impl App {
    fn ui_body(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let before = self.project.clone();
        self.drain(&ctx);
        self.poll_jobs(&ctx);
        self.x.win = ctx.input(|i| {
            let v = i.viewport();
            let ppp = v.native_pixels_per_point.unwrap_or(1.0);
            v.outer_rect.map(|r| ((r.min.x * ppp).round() as i32, (r.min.y * ppp).round() as i32, (r.width() * ppp).round() as u32 & !1, (r.height() * ppp).round() as u32 & !1))
        });
        if self.selected.is_none() { self.x.multi.clear(); }
        static WARM: std::sync::Once = std::sync::Once::new();
        WARM.call_once(|| { std::thread::spawn(|| { crate::export::gpu_encoder(); }); });
        if ctx.data_mut(|d| d.remove_temp::<bool>(Id::new("want_vertical"))).unwrap_or(false) { self.to_vertical(); }
        self.shortcuts(&ctx);
        self.sync_keys();

        // OS file drops.
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        // A dropped project (.json) opens; everything else is imported.
        let (projects, media): (Vec<PathBuf>, Vec<PathBuf>) = dropped.into_iter().partition(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")));
        if let Some(p) = projects.into_iter().next() { self.open_project(p); }
        if !media.is_empty() { self.import_user(media); }
        let hovering_files = ctx.input(|i| !i.raw.hovered_files.is_empty());

        // Playback clock.
        if self.play.is_some() {
            let t = self.time();
            let end = self.project.duration();
            if t >= end { self.play = None; self.playhead = end; } else { self.playhead = t; ctx.request_repaint(); }
        }
        if let Some((rate, last)) = self.shuttle {
            let now = Instant::now();
            let end = self.project.duration();
            let t = self.playhead + rate * now.duration_since(last).as_secs_f64();
            if t <= 0.0 || t >= end { self.playhead = t.clamp(0.0, end); self.shuttle = None; } else { self.playhead = t; self.shuttle = Some((rate, now)); ctx.request_repaint(); }
        }
        let playing = self.play.is_some();
        self.preview.update(&ctx, &self.project, self.playhead, playing, &mut self.workers);

        if cfg!(windows) { self.resize_edges(&ctx); }
        if self.outline && !ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
            ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::new("window_outline")))
                .rect_stroke(ctx.content_rect(), CornerRadius::ZERO, Stroke::new(1.0, theme::BORDER), egui::StrokeKind::Inside);
        }
        egui::Panel::top("top").frame(theme::panel_frame(theme::BG1, 8)).show(ui, |ui| {
            if cfg!(windows) {
                // The empty part of the bar moves the window; a double click maximizes it.
                let bar = ui.interact(ui.max_rect().expand(8.0), Id::new("title_drag"), egui::Sense::click_and_drag());
                if bar.double_clicked() { let m = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false)); ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!m)); }
                else if bar.drag_started() { ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag); }
            }
            self.top_bar(ui)
        });
        egui::Panel::bottom("timeline").resizable(true).default_size(310.0).frame(theme::panel_frame(theme::BG1, 6)).show(ui, |ui| {
            let fps = self.project.fps.max(1);
            let evs = self.timeline.show(ui, &mut self.project, timeline::Input {
                thumbs: &self.thumbs, waves: &self.waves, playhead: self.playhead, selected: self.selected, multi: &self.x.multi,
                fps, drag: self.drag, follow: playing,
            });
            self.handle_timeline(evs, &ctx);
        });
        egui::Panel::left("library").resizable(true).default_size(290.0).min_size(230.0).max_size(420.0).frame(theme::panel_frame(theme::BG1, 10)).show(ui, |ui| {
            let sel = self.selected.is_some_and(|id| find_clip(&self.project, id).is_some());
            let acts = library::show(ui, &mut self.library, library::Ctx {
                project: &self.project, thumbs: &self.thumbs, importing: self.importing, selected_clip: sel, recording: self.rec.is_some(), auto_add: self.auto_add,
            });
            self.handle_library(acts);
        });
        egui::Panel::right("inspector").resizable(true).default_size(310.0).min_size(260.0).max_size(420.0).frame(theme::panel_frame(theme::BG1, 10)).show(ui, |ui| {
            let scroll = self.shot.as_ref().and(self.inspector_scroll);
            let mut ix = crate::inspector::Extra { playhead: self.playhead, ..Default::default() };
            let shown = |p: &Project, s: Option<u64>| s.and_then(|id| find_clip(p, id)).map(|(t, i)| p.tracks[t].clips[i].clone());
            let old = shown(&self.project, self.selected);
            if self.x.multi.len() > 1 {
                ui.label(egui::RichText::new(if crate::i18n::english() { format!("{} clips selected: a setting changed here applies to all of them.", self.x.multi.len()) } else { format!("{} clips sélectionnés : un réglage changé ici s’applique à tous.", self.x.multi.len()) }).small().color(theme::ACCENT));
            }
            if crate::inspector::show(ui, &mut self.project, self.selected, &mut ix, scroll) {
                if let (Some(o), Some(n)) = (old, shown(&self.project, self.selected)) { self.propagate(&o, &n); }
                self.mark();
            }
            if ix.detect_key { self.detect_key(); }
            if ix.moved { self.toasts.info(crate::i18n::t("Le clip chevauchait un autre clip : il est placé au premier espace libre.", "The clip overlapped another clip: it was placed in the first free space.")); }
            if let Some(a) = ix.action { self.inspector_action(a); }
        });
        egui::CentralPanel::default().frame(theme::panel_frame(theme::BG_DEEP, 10)).show(ui, |ui| {
            if !self.missing_tools.is_empty() { self.tools_banner(ui); ui.add_space(6.0); }
            let transport_h = if ui.available_width() >= TRANSPORT_ONE_ROW { 46.0 } else { 82.0 };
            let h = ui.available_height() - transport_h;
            ui.allocate_ui(egui::vec2(ui.available_width(), h.max(50.0)), |ui| self.preview_area(ui, hovering_files));
            ui.add_space(6.0);
            self.transport(ui);
        });

        // Library drag ghost + end of drag.
        if let Some(d) = self.drag {
            if let Some(p) = ctx.pointer_hover_pos() {
                let (ic, text) = match d {
                    DragPayload::Media(mid) => (icon::VIDEO, self.project.media(mid).map(|m| m.name.clone()).unwrap_or_default()),
                    DragPayload::Transition(k) => (icon::TRANSITIONS, k.label().to_string()),
                    DragPayload::Preset(pr) => (icon::EFFECTS, pr.label().to_string()),
                    DragPayload::Shape(k) => (icon::SHAPES, k.label().to_string()),
                    DragPayload::Title => (icon::TEXT, library::title_presets().get(self.library.title_preset).map_or(crate::i18n::t("Titre", "Title"), |t| t.name).to_string()),
                };
                let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::new("ghost")));
                let g = painter.layout_no_wrap(text, FontId::proportional(13.0), Color32::WHITE);
                let r = Rect::from_min_size(p + vec2(14.0, 10.0), g.size() + vec2(36.0, 12.0));
                painter.add(egui::Shadow { offset: [0, 4], blur: 14, spread: 0, color: Color32::from_black_alpha(120) }.as_shape(r, CornerRadius::same(theme::R_SM)));
                painter.rect_filled(r, CornerRadius::same(theme::R_SM), theme::ACCENT_LO.gamma_multiply(0.95));
                painter.text(pos2(r.left() + 14.0, r.center().y), Align2::CENTER_CENTER, ic, theme::icon_font(13.0), Color32::WHITE);
                painter.galley(r.min + vec2(28.0, 6.0), g, Color32::WHITE);
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            }
            if ctx.input(|i| !i.pointer.primary_down()) { self.drag = None; }
        }
        if hovering_files {
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::new("filedrop")));
            let r = ctx.content_rect();
            painter.rect_filled(r, CornerRadius::ZERO, Color32::from_black_alpha(160));
            painter.rect_stroke(r.shrink(16.0), CornerRadius::same(14), Stroke::new(2.0, theme::ACCENT), egui::StrokeKind::Inside);
            painter.text(r.center() - vec2(0.0, 14.0), Align2::CENTER_CENTER, icon::IMPORT, theme::icon_font(34.0), theme::ACCENT);
            painter.text(r.center() + vec2(0.0, 26.0), Align2::CENTER_CENTER, crate::i18n::t("Déposez les fichiers pour les importer", "Drop the files to import them"), theme::semibold(22.0), Color32::WHITE);
        }
        self.export_dialog(&ctx);
        self.recorder_panel(&ctx);
        self.help_window(&ctx);
        self.notes_window(&ctx);
        self.lien_window(&ctx);
        self.palette_window(&ctx);
        self.jobs_panel(&ctx);
        self.model_dialog(&ctx);
        self.toasts.show(&ctx, 16.0);
        self.auto_key();

        // Undo snapshot: open at the first change, commit when the gesture ends.
        if self.modified {
            self.modified = false;
            if self.snapshot.is_none() { self.snapshot = Some(before); }
        }
        let busy = ctx.input(|i| i.pointer.any_down()) || ctx.egui_wants_keyboard_input() || self.timeline.is_dragging();
        if self.snapshot.is_some() && !busy { self.flush_snapshot(); }
        if self.rec.is_some() { ctx.request_repaint_after(Duration::from_millis(250)); }
    }
}

/// Parses `--screenshot out.png [project.json] [--at S] [--tab NAME] [--select ID] [--dialog export|record|toast|ffmpeg|recents|help|lien|palette] [--size WxH] [--grid] [--scroll Y]`.
pub fn parse_shot_args(args: &[String]) -> Option<ShotArgs> {
    let i = args.iter().position(|a| a == "--screenshot")?;
    let get = |flag: &str| args.iter().position(|a| a == flag).and_then(|j| args.get(j + 1)).cloned();
    Some(ShotArgs {
        out: PathBuf::from(args.get(i + 1).filter(|a| !a.starts_with("--")).cloned().unwrap_or_else(|| "capture.png".into())),
        project: args.get(i + 2).filter(|a| !a.starts_with("--") && i + 1 < args.len() && !args[i + 1].starts_with("--")).map(PathBuf::from),
        at: get("--at").and_then(|s| s.replace(',', ".").parse().ok()),
        tab: get("--tab").and_then(|s| Tab::parse(&s)),
        select: get("--select").and_then(|s| s.parse().ok()),
        dialog: get("--dialog"),
        size: get("--size").and_then(|s| {
            let (w, h) = s.split_once(['x', 'X'])?;
            Some([w.trim().parse().ok()?, h.trim().parse().ok()?])
        }),
        grid: args.iter().any(|a| a == "--grid"),
        scroll: get("--scroll").and_then(|s| s.parse().ok()),
    })
}

/// Smallest window: every panel keeps its controls on screen.
const MIN_WINDOW: [f32; 2] = [1000.0, 640.0];

/// Minimize, maximize and close, drawn like the rest of the bar (Windows, borderless window).
fn window_buttons(ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    // Segoe Fluent glyphs: close, restore / maximize, minimize.
    let items = [("\u{E8BB}", crate::i18n::t("Fermer", "Close"), true), (if max { "\u{E923}" } else { "\u{E922}" }, if max { crate::i18n::t("Restaurer", "Restore") } else { crate::i18n::t("Agrandir", "Maximize") }, false), ("\u{E921}", crate::i18n::t("Réduire", "Minimize"), false)];
    for (i, (g, tip, danger)) in items.into_iter().enumerate() {
        let (r, resp) = ui.allocate_exact_size(vec2(38.0, 30.0), egui::Sense::click());
        let h = ctx.animate_bool_with_time(resp.id, resp.hovered(), 0.1);
        let bg = if danger { theme::DANGER } else { theme::BG3 };
        ui.painter().rect_filled(r, CornerRadius::same(theme::R_SM), bg.gamma_multiply(h));
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, g, theme::icon_font(10.0), if danger && h > 0.5 { theme::TEXT } else { theme::TEXT_DIM.lerp_to_gamma(theme::TEXT, h) });
        if resp.on_hover_text(tip).clicked() {
            ctx.send_viewport_cmd(match i { 0 => egui::ViewportCommand::Close, 1 => egui::ViewportCommand::Maximized(!max), _ => egui::ViewportCommand::Minimized(true) });
        }
    }
}

/// Windows 11: rounded corners and a border in Raccord's colour for the borderless window, drawn by
/// the system (older Windows ignores the request and keeps square corners).
#[cfg(windows)]
fn round_corners(cc: &eframe::CreationContext) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    #[link(name = "dwmapi")]
    unsafe extern "system" { fn DwmSetWindowAttribute(hwnd: isize, attr: u32, value: *const std::ffi::c_void, size: u32) -> i32; }
    let Ok(h) = cc.window_handle() else { return false };
    let RawWindowHandle::Win32(w) = h.as_raw() else { return false };
    let hwnd = w.hwnd.get();
    // DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND; DWMWA_BORDER_COLOR as 0x00BBGGRR.
    let round: u32 = 2;
    let b = theme::BORDER;
    let border: u32 = u32::from(b.r()) | u32::from(b.g()) << 8 | u32::from(b.b()) << 16;
    // SAFETY: valid window handle from eframe, values are u32 as the API expects.
    unsafe {
        let ok = DwmSetWindowAttribute(hwnd, 33, (&raw const round).cast(), 4) == 0;
        DwmSetWindowAttribute(hwnd, 34, (&raw const border).cast(), 4);
        ok
    }
}

pub fn run() -> eframe::Result {
    crate::i18n::load();
    let args: Vec<String> = std::env::args().collect();
    let shot = parse_shot_args(&args);
    let size = shot.as_ref().and_then(|s| s.size).map_or(WINDOW_SIZE, |[w, h]| [w.max(MIN_WINDOW[0]), h.max(MIN_WINDOW[1])]);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title(APP_NAME).with_app_id(APP_NAME).with_inner_size(size).with_min_inner_size(MIN_WINDOW)
            .with_drag_and_drop(true).with_icon(Arc::new(theme::app_icon(64)))
            // Windows: Raccord draws its own title bar in its colours (see `window_frame`).
            .with_decorations(!cfg!(windows)),
        ..Default::default()
    };
    // `Raccord.exe projet.json` (« Ouvrir avec », or a project dropped on the program) opens that project.
    let open = if shot.is_some() { None } else { args.iter().skip(1).map(PathBuf::from).find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) && p.is_file()) };
    eframe::run_native(APP_NAME, options, Box::new(move |cc| {
        #[cfg(windows)]
        let rounded = round_corners(cc);
        let mut app = App::new(&cc.egui_ctx, shot);
        #[cfg(windows)]
        { app.outline = !rounded; }
        // Screenshots of the « Lien IA » window show a live link too.
        if app.shot.is_none() || app.lien_open { app.start_link(&cc.egui_ctx); }
        if let Some(p) = open { app.open_project(p); }
        Ok(Box::new(app))
    }))
}

#[cfg(test)]
impl App {
    /// App without window, autosave, recent projects or AI link, for tests.
    pub(crate) fn headless() -> Self {
        let mut app = App::new(&Context::default(), Some(ShotArgs { at: Some(0.0), ..Default::default() }));
        app.shot = None;
        app
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_undo_redo() {
        let mut h = History::default();
        let mut a = Project::default();
        a.fps = 24;
        let mut b = a.clone();
        b.fps = 60;
        h.push(a.clone());
        let back = h.undo(b.clone()).unwrap();
        assert_eq!(back.fps, 24);
        let fwd = h.redo(back).unwrap();
        assert_eq!(fwd.fps, 60);
        h.push(fwd);
        assert!(!h.can_redo());
    }

    /// Every non-ASCII character in the UI sources exists in the UI fonts (Segoe UI / Segoe UI Symbol),
    /// and every icon exists in the icon font.
    #[test]
    fn glyphs_exist() {
        let read = |f: &str| std::fs::read(Path::new(r"C:\Windows\Fonts").join(f)).ok();
        let (Some(a), Some(b)) = (read("segoeui.ttf"), read("seguisym.ttf")) else { return };
        let ic = theme::ICON_FONT_FILES.iter().find_map(|f| read(f)).expect("police d’icônes");
        use ab_glyph::Font;
        let fa = ab_glyph::FontRef::try_from_slice(&a).unwrap();
        let fb = ab_glyph::FontRef::try_from_slice(&b).unwrap();
        let fi = ab_glyph::FontRef::try_from_slice(&ic).unwrap();
        let sources = [include_str!("app.rs"), include_str!("app/ia.rs"), include_str!("app/manip.rs"), include_str!("app/palette.rs"), include_str!("lien.rs"), include_str!("library.rs"), include_str!("inspector.rs"), include_str!("theme.rs"), include_str!("model.rs"), include_str!("timeline.rs"), include_str!("subtitles.rs"), include_str!("export.rs"), include_str!("media.rs"), include_str!("preview.rs")];
        let mut all: String = sources.concat();
        for k in TransitionKind::ALL { all.push_str(k.label()); }
        for k in EffectPreset::ALL { all.push_str(k.label()); }
        for c in all.chars().filter(|c| !c.is_ascii()) {
            assert!(fa.glyph_id(c).0 != 0 || fb.glyph_id(c).0 != 0, "glyphe manquant : {c} U+{:04X}", c as u32);
        }
        for s in icon::ALL { for c in s.chars() { assert!(fi.glyph_id(c).0 != 0, "icône manquante : U+{:04X}", c as u32); } }
    }

    fn clip(id: u64, start: f64, len: f64) -> Clip { Clip { id, start, out: len, ..Default::default() } }

    #[test]
    fn ripple_delete_shifts_later_clips() {
        let mut p = Project::default();
        p.tracks[1].clips = vec![clip(1, 0.0, 2.0), clip(2, 2.0, 3.0), clip(3, 6.0, 1.0)];
        p.tracks[0].clips = vec![clip(4, 7.0, 1.0)];
        assert!(ripple_delete(&mut p, 2));
        let s: Vec<f64> = p.tracks[1].clips.iter().map(|c| c.start).collect();
        assert_eq!(s, vec![0.0, 3.0]);
        assert_eq!(p.tracks[0].clips[0].start, 7.0); // other tracks untouched
    }

    #[test]
    fn ripple_trim_head_and_tail() {
        let mut p = Project::default();
        p.media.push(Media { id: 50, name: "v".into(), path: "v".into(), kind: MediaType::Video, duration: 20.0, width: 4, height: 4, has_audio: true });
        p.tracks[1].clips = vec![Clip { id: 1, media_id: Some(50), start: 2.0, input: 1.0, out: 7.0, ..Default::default() }, clip(2, 8.0, 1.0)];
        assert!(ripple_trim(&mut p, 1, 3.0, true, 0.04)); // remove 2..3
        let c = &p.tracks[1].clips[0];
        assert_eq!((c.start, c.input, c.out), (2.0, 2.0, 7.0));
        assert_eq!(p.tracks[1].clips[1].start, 7.0);
        assert!(ripple_trim(&mut p, 1, 5.0, false, 0.04)); // remove 5..7
        assert_eq!(p.tracks[1].clips[0].out, 5.0);
        assert_eq!(p.tracks[1].clips[1].start, 5.0);
        assert!(!ripple_trim(&mut p, 1, 30.0, true, 0.04));
        // Reversed: the head shows `out`.
        p.tracks[1].clips[0].reverse = true;
        assert!(ripple_trim(&mut p, 1, 3.0, true, 0.04));
        assert_eq!((p.tracks[1].clips[0].input, p.tracks[1].clips[0].out), (2.0, 4.0));
    }

    #[test]
    fn transition_on_every_cut() {
        let mut p = Project::default();
        // V1: cut at 2 and at 2.5 (0.5 s clip), then a gap. V2 (locked): one cut.
        p.tracks[1].clips = vec![clip(1, 0.0, 2.0), clip(2, 2.0, 0.5), clip(3, 2.5, 3.0), clip(4, 7.0, 1.0)];
        p.tracks[0].clips = vec![clip(5, 0.0, 1.0), clip(6, 1.0, 1.0)];
        p.tracks[1].clips[0].transition = Some(Transition { kind: TransitionKind::Fade, duration: 0.4 });
        let n = set_transition_all(&mut p, TransitionKind::Radial, |ti| ti != 0);
        assert_eq!(n, 2);
        let tr = |ti: usize, ci: usize| p.tracks[ti].clips[ci].transition;
        // Kind changed, existing duration kept; the short clip limits the next one; gap and locked track untouched.
        assert_eq!(tr(1, 0).map(|t| (t.kind, t.duration)), Some((TransitionKind::Radial, 0.4)));
        assert_eq!(tr(1, 1).map(|t| (t.kind, t.duration)), Some((TransitionKind::Radial, 0.5)));
        assert!(tr(1, 2).is_none() && tr(1, 3).is_none() && tr(0, 0).is_none());
        assert_eq!(p.transitions().len(), 2);
    }

    #[test]
    fn patch_notes_parse() {
        let n = parse_notes("## Ajouts\n\n- a\n- b\n## Corrections\n## Vide\ntexte\n");
        assert_eq!(n, vec![("Ajouts".to_string(), vec!["a".to_string(), "b".to_string()])]);
        assert!(!parse_notes(PATCH_NOTES).is_empty());
        assert_eq!(parse_notes(PATCH_NOTES).iter().map(|n| n.1.len()).sum::<usize>(), parse_notes(PATCH_NOTES_EN).iter().map(|n| n.1.len()).sum::<usize>());
    }

    #[test]
    fn lift_and_extract() {
        let mut p = Project::default();
        p.tracks[0].clips = vec![clip(101, 0.0, 4.0), clip(102, 4.0, 4.0)];
        p.markers = vec![1.0, 5.0, 7.0];
        let mut lift = p.clone();
        assert_eq!(remove_range(&mut lift, 3.0, 5.0, false), 2);
        let spans: Vec<(f64, f64)> = lift.tracks[0].clips.iter().map(|c| (c.start, c.end())).collect();
        assert_eq!(spans, vec![(0.0, 3.0), (5.0, 8.0)]);
        assert_eq!(remove_range(&mut p, 3.0, 5.0, true), 2);
        let spans: Vec<(f64, f64)> = p.tracks[0].clips.iter().map(|c| (c.start, c.end())).collect();
        assert_eq!(spans, vec![(0.0, 3.0), (3.0, 6.0)]);
        assert_eq!(p.markers, vec![1.0, 5.0]);
    }

    #[test]
    fn insert_pushes_the_track() {
        let mut p = Project::default();
        p.tracks[0].clips = vec![clip(101, 0.0, 4.0), clip(102, 4.0, 2.0)];
        insert_gap(&mut p, 0, 3.0, 5.0);
        let spans: Vec<(f64, f64)> = p.tracks[0].clips.iter().map(|c| (c.start, c.end())).collect();
        assert_eq!(spans, vec![(0.0, 3.0), (8.0, 9.0), (9.0, 11.0)]);
    }

    #[test]
    fn in_out_points() {
        let mut p = Project::default();
        p.tracks[1].clips = vec![clip(1, 0.0, 10.0)];
        set_in_out(&mut p, false, 2.0);
        set_in_out(&mut p, true, 6.0);
        assert_eq!(p.in_out(), Some((2.0, 6.0)));
        // An in point after the out point removes the out point (and the other way round).
        set_in_out(&mut p, false, 7.0);
        assert_eq!((p.mark_in, p.mark_out), (Some(7.0), None));
        set_in_out(&mut p, true, 3.0);
        assert_eq!((p.mark_in, p.mark_out), (None, Some(3.0)));
        assert_eq!(p.in_out(), Some((0.0, 3.0)));
        // Clamped to the montage.
        set_in_out(&mut p, true, 99.0);
        assert_eq!(p.mark_out, Some(10.0));
    }

    #[test]
    fn detach_audio_moves_sound() {
        let mut p = Project::default();
        p.next_id = 100;
        p.media.push(Media { id: 50, name: "v".into(), path: "v".into(), kind: MediaType::Video, duration: 20.0, width: 4, height: 4, has_audio: true });
        p.media.push(Media { id: 51, name: "m".into(), path: "m".into(), kind: MediaType::Video, duration: 20.0, width: 4, height: 4, has_audio: false });
        let v = Clip { id: 1, media_id: Some(50), start: 2.0, input: 1.0, out: 5.0, speed: 2.0, volume: 0.7, fade_in: 0.3, reverse: true, denoise: true, bass: 4.0, ..Default::default() };
        p.tracks[1].clips = vec![v, Clip { id: 2, media_id: Some(51), start: 6.0, out: 2.0, ..Default::default() }];
        // A1 is busy at 2..3.5: the sound goes to A2.
        p.tracks[2].clips = vec![clip(3, 3.0, 4.0)];
        let nid = detach_audio(&mut p, 1).unwrap();
        let (ti, ci) = find_clip(&p, nid).unwrap();
        assert_eq!(ti, 3);
        let a = &p.tracks[ti].clips[ci];
        assert_eq!((a.media_id, a.start, a.input, a.out, a.speed, a.volume, a.fade_in, a.reverse, a.denoise, a.bass), (Some(50), 2.0, 1.0, 5.0, 2.0, 0.7, 0.3, true, true, 4.0));
        let v = &p.tracks[1].clips[0];
        assert_eq!((v.volume, v.denoise, v.bass), (0.0, false, 0.0));
        // Twice: refused. Silent media and audio clips: refused.
        assert!(detach_audio(&mut p, 1).is_err());
        assert!(detach_audio(&mut p, 2).is_err());
        assert!(detach_audio(&mut p, nid).is_err());
        // Every audio track busy or locked: a new audio track is added at the bottom.
        p.tracks[3].locked = true;
        p.tracks[1].clips[0].volume = 1.0;
        let n_tracks = p.tracks.len();
        let nid2 = detach_audio(&mut p, 1).unwrap();
        assert_eq!(p.tracks.len(), n_tracks + 1);
        assert_eq!(find_clip(&p, nid2).map(|(t, _)| t), Some(n_tracks));
        assert_eq!(p.tracks[n_tracks].kind, TrackKind::Audio);
    }

    #[test]
    fn edits_split_all_and_nudge() {
        let mut p = Project::default();
        p.tracks[1].clips = vec![clip(1, 0.0, 2.0), clip(2, 2.0, 3.0)];
        p.tracks[0].clips = vec![clip(3, 1.0, 3.0)];
        p.next_id = 100;
        assert_eq!(edit_points(&p), vec![0.0, 1.0, 2.0, 4.0, 5.0]);
        assert_eq!(next_edit(&p, 1.0, true, 0.01), Some(2.0));
        assert_eq!(next_edit(&p, 1.0, false, 0.01), Some(0.0));
        assert_eq!(next_edit(&p, 5.0, true, 0.01), None);
        let r = split_all(&mut p, 1.5);
        assert_eq!(r.len(), 2);
        assert!(!nudge_clip(&mut p, 2, -0.1)); // would overlap the clip before
        assert!(nudge_clip(&mut p, 2, 0.1));
        let got = find_clip(&p, 2).map(|(t, c)| p.tracks[t].clips[c].start).unwrap();
        assert!((got - 2.1).abs() < 1e-9, "got {got}");
    }

    #[test]
    fn subtitles_become_titles() {
        let mut p = Project::default();
        let cues = crate::subtitles::parse("1\n00:00:01,000 --> 00:00:02,000\nSalut\n\n2\n00:00:03,000 --> 00:00:05,000\nÇa va ?\n");
        let (ti, n) = add_subtitles(&mut p, &cues);
        assert_eq!((ti, n), (0, 2));
        assert_eq!(p.tracks[0].name, "Sous-titres");
        let c = &p.tracks[0].clips[1];
        assert_eq!((c.start, c.duration()), (3.0, 2.0));
        assert_eq!(c.title.as_ref().unwrap().content, "Ça va ?");
    }

    #[test]
    fn tracks_add_and_remove() {
        let mut p = Project::default();
        let i = add_track(&mut p, TrackKind::Video);
        assert_eq!((i, p.tracks[0].name.as_str()), (0, "V3"));
        let j = add_track(&mut p, TrackKind::Audio);
        assert_eq!(p.tracks[j].name, "A3");
        let mut q = Project::default();
        q.tracks.retain(|t| t.name == "V1" || t.name == "A1");
        assert!(remove_track(&mut q, 0).is_err());
        assert!(remove_track(&mut q, 1).is_err());
        assert!(remove_track(&mut p, 0).is_ok());
    }

    #[test]
    fn transition_duration_is_clamped() {
        let mut p = Project::default();
        p.tracks[1].clips = vec![clip(1, 0.0, 3.0), clip(2, 3.0, 0.6)];
        assert_eq!(set_transition(&mut p, 1, TransitionKind::WipeLeft), Some(true));
        assert!((p.tracks[1].clips[0].transition.unwrap().duration - 0.6).abs() < 1e-9);
        assert_eq!(p.transitions().len(), 1);
        p.tracks[2].clips = vec![clip(3, 0.0, 3.0)];
        assert_eq!(set_transition(&mut p, 3, TransitionKind::Fade), None); // audio track
    }

    #[test]
    fn freeze_inserts_and_shifts() {
        let mut p = Project::default();
        p.media.push(Media { id: 50, name: "v".into(), path: "v".into(), kind: MediaType::Video, duration: 10.0, width: 4, height: 4, has_audio: false });
        p.next_id = 100;
        p.tracks[1].clips = vec![Clip { id: 1, media_id: Some(50), out: 6.0, ..Default::default() }, clip(2, 6.0, 1.0)];
        let img = Media { id: 51, name: "f".into(), path: "f.png".into(), kind: MediaType::Image, duration: 0.0, width: 4, height: 4, has_audio: false };
        let nid = insert_freeze(&mut p, 1, 2.0, img, 2.0).unwrap();
        let v: Vec<(f64, f64)> = p.tracks[1].clips.iter().map(|c| (c.start, c.end())).collect();
        assert_eq!(v, vec![(0.0, 2.0), (2.0, 4.0), (4.0, 8.0), (8.0, 9.0)]);
        assert_eq!(p.tracks[1].clips[1].id, nid);
        assert_eq!(p.tracks[1].clips[2].input, 2.0);
    }

    #[test]
    fn autosave_migration() {
        let d = std::env::temp_dir().join(format!("raccord_test_{}", std::process::id()));
        let (new, old) = (d.join("Raccord/autosave.json"), d.join("Montage/autosave.json"));
        assert_eq!(autosave_to_load(&new, &old), None);
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, "{}").unwrap();
        assert_eq!(autosave_to_load(&new, &old), Some(old.clone()));
        std::fs::create_dir_all(new.parent().unwrap()).unwrap();
        std::fs::write(&new, "{}").unwrap();
        assert_eq!(autosave_to_load(&new, &old), Some(new.clone()));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn recent_projects() {
        let mut l = vec![];
        for i in 0..10 { push_recent(&mut l, Path::new(&format!(r"C:\p\{i}.json"))); }
        assert_eq!(l.len(), RECENT_MAX);
        assert_eq!((l[0].clone(), l[7].clone()), (PathBuf::from(r"C:\p\9.json"), PathBuf::from(r"C:\p\2.json")));
        // Opened again (another case on Windows): first, and only once.
        push_recent(&mut l, Path::new(r"C:\P\5.JSON"));
        assert_eq!(l.len(), RECENT_MAX);
        assert_eq!(l[0], PathBuf::from(r"C:\P\5.JSON"));
        assert_eq!(l.iter().filter(|p| p.to_string_lossy().to_lowercase().ends_with(r"\5.json")).count(), 1);
        assert_eq!(l[1], PathBuf::from(r"C:\p\9.json"));
        // The file round-trips through JSON.
        let back: Vec<PathBuf> = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
        assert_eq!(back, l);
    }

    #[test]
    fn shot_args() {
        let a: Vec<String> = ["x", "--screenshot", "o.png", "p.json", "--at", "4,5", "--tab", "effets", "--select", "12"].iter().map(|s| s.to_string()).collect();
        let s = parse_shot_args(&a).unwrap();
        assert_eq!(s.out, PathBuf::from("o.png"));
        assert_eq!(s.project, Some(PathBuf::from("p.json")));
        assert_eq!(s.at, Some(4.5));
        assert_eq!(s.tab, Some(Tab::Effets));
        assert_eq!(s.select, Some(12));
        assert_eq!((s.size, s.grid), (None, false));
        let b: Vec<String> = ["x", "--screenshot", "o.png", "--at", "1", "--size", "1000x640", "--grid"].iter().map(|s| s.to_string()).collect();
        let b = parse_shot_args(&b).unwrap();
        assert_eq!((b.project, b.size, b.grid, b.scroll), (None, Some([1000.0, 640.0]), true, None));
        let c: Vec<String> = ["x", "--screenshot", "o.png", "--scroll", "640"].iter().map(|s| s.to_string()).collect();
        assert_eq!(parse_shot_args(&c).unwrap().scroll, Some(640.0));
    }

    #[test]
    fn shot_steps() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mk = |play| Shot { out: PathBuf::new(), play, playing_since: None, started: t0, requested: None, done: Arc::new(AtomicBool::new(false)), screen: Rect::ZERO };
        let mut s = mk(false);
        assert_eq!(s.step(false, at(500)), ShotStep::Wait);
        assert_eq!(s.step(true, at(1000)), ShotStep::Wait); // ready, but let the ui settle
        assert_eq!(s.step(true, at(1300)), ShotStep::Capture);
        // One capture only, then wait for its callback (which needs a painted frame)...
        assert_eq!(s.step(true, at(1400)), ShotStep::Wait);
        assert_eq!(s.step(false, at(5000)), ShotStep::Wait);
        s.done.store(true, Ordering::Release);
        // ...and close once it is written, whatever the window state.
        assert_eq!(s.step(false, at(5100)), ShotStep::Close);
        // A capture that never comes back (window never painted) ends the run instead of hanging.
        let mut s = mk(false);
        assert_eq!(s.step(false, at(40_100)), ShotStep::Capture); // not ready after 40 s: capture anyway
        assert_eq!(s.step(false, at(50_000)), ShotStep::Wait);
        assert_eq!(s.step(false, at(56_000)), ShotStep::GiveUp);
        // `--play`: start playback when ready, capture 2 s later.
        let mut s = mk(true);
        assert_eq!(s.step(true, at(1300)), ShotStep::StartPlay);
        assert_eq!(s.step(true, at(2000)), ShotStep::Wait);
        assert_eq!(s.step(true, at(3400)), ShotStep::Capture);
    }
}
