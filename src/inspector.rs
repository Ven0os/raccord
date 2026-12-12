#![allow(deprecated)]
//! Inspector of the selected clip: collapsible sections.
use crate::model::{ChromaKey, Clip, Ease, EffectPreset, MediaType, Motion, Project, ShapeKind, TextAlign, TrackKind, Transition, TransitionGroup, TransitionKind};
use crate::theme::{self, icon, prop_label, section};
use crate::timeline::find_clip;
use eframe::egui::{self, DragValue, Slider, Ui};

/// Clamp a clip's fields to valid values (min duration 1/fps, speed range, fades, picture, effects...).
pub fn sanitize(c: &mut Clip, fps: u32, source_dur: Option<f64>) {
    let min = 1.0 / fps.max(1) as f64;
    c.speed = c.speed.clamp(0.25, 4.0);
    c.start = c.start.max(0.0);
    c.input = c.input.max(0.0);
    if let Some(d) = source_dur { c.out = c.out.min(d); c.input = c.input.min((d - min).max(0.0)); }
    if c.out < c.input + min { c.out = c.input + min; }
    c.fade_in = c.fade_in.clamp(0.0, c.duration());
    c.fade_out = c.fade_out.clamp(0.0, c.duration());
    c.volume = c.volume.clamp(0.0, 4.0);
    c.bass = if c.bass.is_finite() { c.bass.clamp(-12.0, 12.0) } else { 0.0 };
    c.treble = if c.treble.is_finite() { c.treble.clamp(-12.0, 12.0) } else { 0.0 };
    c.opacity = c.opacity.clamp(0.0, 1.0);
    c.scale = c.scale.clamp(0.01, 20.0);
    c.rotation = if c.rotation.is_finite() { c.rotation.clamp(-360.0, 360.0) } else { 0.0 };
    let e = &mut c.effects;
    e.brightness = e.brightness.clamp(-1.0, 1.0);
    e.contrast = e.contrast.clamp(0.0, 2.0);
    e.saturation = e.saturation.clamp(0.0, 3.0);
    e.hue = e.hue.clamp(-180.0, 180.0);
    e.blur = e.blur.clamp(0.0, 40.0);
    e.vignette = e.vignette.clamp(0.0, 1.0);
    e.temperature = if e.temperature.is_finite() { e.temperature.clamp(-1.0, 1.0) } else { 0.0 };
    e.tint = if e.tint.is_finite() { e.tint.clamp(-1.0, 1.0) } else { 0.0 };
    e.gamma = if e.gamma.is_finite() { e.gamma.clamp(0.2, 3.0) } else { 1.0 };
    e.sharpen = if e.sharpen.is_finite() { e.sharpen.clamp(0.0, 1.5) } else { 0.0 };
    e.crop = e.crop.map(|v| if v.is_finite() { v.clamp(0.0, 0.45) } else { 0.0 });
    if let Some(k) = &mut e.key {
        k.similarity = if k.similarity.is_finite() { k.similarity.clamp(0.01, 0.6) } else { 0.15 };
        k.blend = if k.blend.is_finite() { k.blend.clamp(0.0, 0.5) } else { 0.08 };
    }
    // Stills (images, titles, shapes) have no direction.
    if source_dur.is_none() { c.reverse = false; }
    if let Some(m) = &mut c.motion { m.end_scale = m.end_scale.clamp(0.01, 20.0); }
    let dur = c.duration();
    if let Some(t) = &mut c.transition { t.duration = t.duration.clamp(0.04_f64.min(dur), dur.max(0.04)); }
    if let Some(t) = &mut c.title { t.size = t.size.clamp(4.0, 1000.0); t.outline = t.outline.clamp(0.0, 50.0); }
    if let Some(s) = &mut c.shape { s.w = s.w.clamp(4.0, 8000.0); s.h = s.h.clamp(4.0, 8000.0); s.stroke = s.stroke.clamp(0.0, 200.0); }
}

/// Quick placements of a picture in the frame.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Placement { Fit, Fill, TopLeft, TopRight, BottomLeft, BottomRight }

impl Placement {
    pub const ALL: [Placement; 6] = [Placement::Fit, Placement::Fill, Placement::TopLeft, Placement::TopRight, Placement::BottomLeft, Placement::BottomRight];
    pub fn label(self) -> &'static str {
        match self { Placement::Fit => "Ajuster", Placement::Fill => "Remplir", Placement::TopLeft => "↖", Placement::TopRight => "↗", Placement::BottomLeft => "↙", Placement::BottomRight => "↘" }
    }
    pub fn hint(self) -> &'static str {
        match self {
            Placement::Fit => "Image entière, centrée (bandes si le format diffère)",
            Placement::Fill => "Remplit tout le cadre, quitte à rogner les bords",
            Placement::TopLeft => "Incrustation en haut à gauche",
            Placement::TopRight => "Incrustation en haut à droite",
            Placement::BottomLeft => "Incrustation en bas à gauche",
            Placement::BottomRight => "Incrustation en bas à droite",
        }
    }
    /// (scale, x, y) of a `sw` x `sh` picture in a `pw` x `ph` project. Corners keep a small scale
    /// (35 % unless the picture is already at most 60 %) with a margin of 4 % of the height.
    pub fn apply(self, pw: f32, ph: f32, sw: f32, sh: f32, scale: f32) -> (f32, f32, f32) {
        let (kx, ky) = (pw / sw.max(1.0), ph / sh.max(1.0));
        let fit = kx.min(ky);
        let corner = |dx: f32, dy: f32| {
            let s = if scale > 0.0 && scale <= 0.6 { scale } else { 0.35 };
            let (w, h, m) = (sw * fit * s, sh * fit * s, ph * 0.04);
            (s, dx * (pw / 2.0 - w / 2.0 - m), dy * (ph / 2.0 - h / 2.0 - m))
        };
        match self {
            Placement::Fit => (1.0, 0.0, 0.0),
            Placement::Fill => (kx.max(ky) / fit, 0.0, 0.0),
            Placement::TopLeft => corner(-1.0, -1.0),
            Placement::TopRight => corner(1.0, -1.0),
            Placement::BottomLeft => corner(-1.0, 1.0),
            Placement::BottomRight => corner(1.0, 1.0),
        }
    }
}

/// A value typed in a number box: decimal comma or point, spaces and unit ignored before and after
/// ("12,5 %" gives 12.5, "+3 dB" gives 3, "×2" gives 2).
fn parse_num(s: &str) -> Option<f64> {
    let t: String = s.chars().filter(|c| !c.is_whitespace()).map(|c| match c { ',' => '.', '−' => '-', c => c }).collect();
    let numeric = |c: char| c.is_ascii_digit() || matches!(c, '.' | '-' | '+');
    let t = &t[t.find(numeric).unwrap_or(t.len())..];
    t[..t.find(|c| !numeric(c)).unwrap_or(t.len())].parse().ok()
}

/// egui's number text with a decimal comma ("-0" shows as "0").
fn comma(v: f64, decimals: std::ops::RangeInclusive<usize>) -> String {
    let s = egui::emath::format_with_decimals_in_range(v, decimals);
    let s = match s.strip_prefix('-') { Some(r) if r.bytes().all(|b| b == b'0' || b == b'.') => r.to_string(), _ => s };
    s.replace('.', ",")
}

/// Number boxes in French: decimal comma on display; typing takes a comma or a point, with or without the unit.
trait French: Sized {
    fn fr(self) -> Self;
    /// A 0..1 value shown and typed as a percentage.
    fn percent(self) -> Self;
}
impl French for Slider<'_> {
    fn fr(self) -> Self { self.custom_formatter(comma).custom_parser(parse_num) }
    fn percent(self) -> Self { self.custom_formatter(|v, _| format!("{:.0} %", v * 100.0)).custom_parser(|s| parse_num(s).map(|v| v / 100.0)) }
}
impl French for DragValue<'_> {
    fn fr(self) -> Self { self.custom_formatter(comma).custom_parser(parse_num) }
    fn percent(self) -> Self { self.custom_formatter(|v, _| format!("{:.0} %", v * 100.0)).custom_parser(|s| parse_num(s).map(|v| v / 100.0)) }
}

fn ease_label(e: Ease) -> &'static str {
    match e { Ease::Linear => "Linéaire", Ease::In => "Accélération", Ease::Out => "Décélération", Ease::InOut => "Douce" }
}

fn row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> bool) -> bool {
    ui.horizontal(|ui| { prop_label(ui, label); add(ui) }).inner
}

fn color_row(ui: &mut Ui, label: &str, c: &mut [u8; 4]) -> bool {
    row(ui, label, |ui| ui.color_edit_button_srgba_unmultiplied(c).changed())
}

/// Returns true if the project changed. `detect_key` is set when the user asks to read the key colour
/// of the selected clip from its picture (the app decodes the frame on a worker). `scroll`: scroll the
/// properties to this offset (screenshot mode, to show the lower sections).
pub fn show(ui: &mut Ui, p: &mut Project, selected: Option<u64>, detect_key: &mut bool, scroll: Option<f32>) -> bool {
    ui.label(egui::RichText::new("Inspecteur").font(theme::semibold(15.0)).color(theme::TEXT));
    ui.add_space(theme::S1);
    let Some((ti, ci)) = selected.and_then(|id| find_clip(p, id)) else {
        ui.add_space(40.0);
        ui.vertical_centered(|ui| {
            ui.label(egui::RichText::new(icon::SETTINGS).font(theme::icon_font(28.0)).color(theme::TEXT_FAINT));
            ui.add_space(6.0);
            ui.label(egui::RichText::new("Aucun clip sélectionné").color(theme::TEXT_DIM));
            ui.label(egui::RichText::new("Cliquez sur un clip de la timeline\npour régler ses propriétés.").small().color(theme::TEXT_FAINT));
        });
        return false;
    };
    let fps = p.fps;
    let (pw, ph) = (p.width as f32, p.height as f32);
    let media = p.tracks[ti].clips[ci].media_id.and_then(|id| p.media(id)).cloned();
    let before = p.tracks[ti].clips[ci].clone();
    let locked = p.tracks[ti].locked;
    let mut c = before.clone();
    let is_title = c.title.is_some();
    let is_shape = c.shape.is_some();
    let kind = media.as_ref().map(|m| m.kind);
    let still = is_title || is_shape || kind == Some(MediaType::Image);
    let video_track = p.tracks[ti].kind == TrackKind::Video;
    let visual = video_track && (is_title || is_shape || kind != Some(MediaType::Audio));
    let audible = !is_title && !is_shape && kind != Some(MediaType::Image) && media.as_ref().is_none_or(|m| m.has_audio || m.kind == MediaType::Audio);
    // Next clip on the track that starts exactly at this clip's end (a transition can live there).
    let next_len = p.tracks[ti].clips.iter().find(|b| b.id != c.id && (b.start - c.end()).abs() < 1e-3).map(|b| b.duration());

    let (name, ic) = if is_title { ("Titre".to_string(), icon::TEXT) } else if let Some(s) = &c.shape { (format!("Annotation · {}", s.kind.label()), icon::SHAPES) }
        else { (media.as_ref().map_or("Média manquant".into(), |m| m.name.clone()), match kind { Some(MediaType::Audio) => icon::MUSIC, Some(MediaType::Image) => icon::PHOTO, _ => icon::VIDEO }) };
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(ic).font(theme::icon_font(16.0)).color(theme::ACCENT));
            ui.add(egui::Label::new(egui::RichText::new(&name).font(theme::semibold(13.5))).truncate());
        });
        ui.label(egui::RichText::new(format!("Piste {} · {} s", p.tracks[ti].name, comma(c.duration(), 0..=2))).small().color(theme::TEXT_DIM));
    });
    if locked {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(icon::LOCK).font(theme::icon_font(13.0)).color(theme::TEXT_DIM));
            ui.label(egui::RichText::new("Piste verrouillée : déverrouillez-la pour modifier.").small().color(theme::TEXT_DIM));
        });
    }
    ui.add_space(theme::S1);
    let mut timing = false;
    let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
    if let Some(y) = scroll { area = area.vertical_scroll_offset(y); }
    area.show(ui, |ui| {
        ui.add_enabled_ui(!locked, |ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 96.0 - 90.0).clamp(60.0, 200.0);
            ui.set_max_width(ui.available_width());
            section(ui, "sec_time", icon::FLAG, "Temps", true, |ui| {
                timing |= row(ui, "Début", |ui| ui.add(DragValue::new(&mut c.start).speed(0.05).range(0.0..=1e6).max_decimals(3).fr().suffix(" s")).changed());
                if still {
                    let mut d = c.out - c.input;
                    if row(ui, "Durée", |ui| ui.add(DragValue::new(&mut d).speed(0.05).range(1.0 / fps as f64..=1e5).max_decimals(3).fr().suffix(" s")).changed()) { c.out = c.input + d; timing = true; }
                } else {
                    let sd = media.as_ref().map_or(1e6, |m| m.duration);
                    timing |= row(ui, "Entrée", |ui| ui.add(DragValue::new(&mut c.input).speed(0.02).range(0.0..=sd).max_decimals(3).fr().suffix(" s"))
                        .on_hover_text("Point du média où le clip commence").changed());
                    timing |= row(ui, "Sortie", |ui| ui.add(DragValue::new(&mut c.out).speed(0.02).range(0.0..=sd).max_decimals(3).fr().suffix(" s"))
                        .on_hover_text("Point du média où le clip s’arrête").changed());
                    timing |= row(ui, "Vitesse", |ui| ui.add(Slider::new(&mut c.speed, 0.25..=4.0).logarithmic(true).max_decimals(2).fr().suffix("×")).changed());
                    ui.horizontal_wrapped(|ui| {
                        prop_label(ui, "Ralenti");
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.spacing_mut().button_padding.x = 5.0;
                        for (v, l) in [(0.25, "×0,25"), (0.5, "×0,5"), (1.0, "×1"), (2.0, "×2")] {
                            if ui.small_button(l).on_hover_text("Vitesse constante").clicked() { c.speed = v; timing = true; }
                        }
                    });
                    row(ui, "Inverser", |ui| theme::pill_toggle(ui, &mut c.reverse, "").on_hover_text("Lecture à l’envers (Ctrl+R)").changed());
                }
                row(ui, "Fondu entrée", |ui| ui.add(DragValue::new(&mut c.fade_in).speed(0.02).range(0.0..=1e5).max_decimals(2).fr().suffix(" s")).changed());
                row(ui, "Fondu sortie", |ui| ui.add(DragValue::new(&mut c.fade_out).speed(0.02).range(0.0..=1e5).max_decimals(2).fr().suffix(" s")).changed());
            });
            if video_track && (c.transition.is_some() || next_len.is_some()) {
                section(ui, "sec_tr", icon::TRANSITIONS, "Transition", c.transition.is_some(), |ui| {
                    if next_len.is_none() {
                        ui.label(egui::RichText::new("Inactive : le clip suivant ne touche pas celui-ci.").small().color(theme::warn()));
                    }
                    let max = c.duration().min(next_len.unwrap_or(f64::MAX)).max(0.05);
                    match &mut c.transition {
                        None => {
                            if theme::button(ui, Some(icon::ADD), "Ajouter une transition", false, true).clicked() {
                                c.transition = Some(Transition { kind: TransitionKind::Fade, duration: 1.0f64.min(max) });
                            }
                        }
                        Some(t) => {
                            row(ui, "Type", |ui| {
                                let mut ch = false;
                                egui::ComboBox::from_id_salt("insp_tr_kind").selected_text(t.kind.label()).width(150.0).height(420.0).show_ui(ui, |ui| {
                                    for g in TransitionGroup::ALL {
                                        ui.label(egui::RichText::new(g.label()).small().strong().color(theme::ACCENT));
                                        for k in TransitionKind::ALL.into_iter().filter(|k| k.group() == g) {
                                            ch |= ui.selectable_value(&mut t.kind, k, k.label()).changed();
                                        }
                                        ui.add_space(2.0);
                                    }
                                });
                                ch
                            });
                            row(ui, "Durée", |ui| ui.add(Slider::new(&mut t.duration, 0.05..=max).max_decimals(2).fr().suffix(" s")).changed());
                            let mut rm = false;
                            if theme::button(ui, Some(icon::DELETE), "Retirer la transition", false, true).clicked() { rm = true; }
                            if rm { c.transition = None; }
                        }
                    }
                });
            }
            if visual {
                section(ui, "sec_img", icon::PHOTO, "Image", true, |ui| {
                    if let Some(m) = media.as_ref().filter(|m| m.width > 0 && m.height > 0) {
                        let (sw, sh) = (m.width as f32, m.height as f32);
                        // Two rows: whole frame, then the four corners (picture in picture).
                        for (label, set) in [("Cadre", &Placement::ALL[..2]), ("Incrustation", &Placement::ALL[2..])] {
                            ui.horizontal_wrapped(|ui| {
                                prop_label(ui, label);
                                for &pl in set {
                                    if ui.small_button(pl.label()).on_hover_text(pl.hint()).clicked() {
                                        (c.scale, c.x, c.y) = pl.apply(pw, ph, sw, sh, c.scale);
                                        c.rotation = 0.0;
                                    }
                                }
                            });
                        }
                    }
                    row(ui, "Échelle", |ui| ui.add(Slider::new(&mut c.scale, 0.05..=5.0).logarithmic(true).max_decimals(2).fr().suffix("×")).changed());
                    row(ui, "Position X", |ui| ui.add(DragValue::new(&mut c.x).speed(1.0).max_decimals(1).fr().suffix(" px")).changed());
                    row(ui, "Position Y", |ui| ui.add(DragValue::new(&mut c.y).speed(1.0).max_decimals(1).fr().suffix(" px")).changed());
                    row(ui, "Rotation", |ui| ui.add(Slider::new(&mut c.rotation, -180.0..=180.0).max_decimals(1).fr().suffix("°")).changed());
                    row(ui, "Opacité", |ui| ui.add(Slider::new(&mut c.opacity, 0.0..=1.0).step_by(0.01).percent()).changed());
                    if theme::button(ui, Some(icon::UNDO), "Réinitialiser", false, true).clicked() { c.scale = 1.0; c.x = 0.0; c.y = 0.0; c.rotation = 0.0; c.opacity = 1.0; }
                });
                section(ui, "sec_motion", icon::ZOOM_IN, "Mouvement", c.motion.is_some(), |ui| {
                    let mut on = c.motion.is_some();
                    if theme::pill_toggle(ui, &mut on, "Zoom / panoramique").changed() {
                        c.motion = on.then_some(Motion { end_scale: c.scale * 1.3, end_x: c.x, end_y: c.y, ease: Ease::InOut });
                    }
                    if let Some(m) = &mut c.motion {
                        ui.label(egui::RichText::new("Du réglage « Image » au début, vers ces valeurs à la fin :").small().color(theme::TEXT_DIM));
                        row(ui, "Échelle finale", |ui| ui.add(Slider::new(&mut m.end_scale, 0.05..=5.0).logarithmic(true).max_decimals(2).fr().suffix("×")).changed());
                        row(ui, "X final", |ui| ui.add(DragValue::new(&mut m.end_x).speed(1.0).max_decimals(1).fr().suffix(" px")).changed());
                        row(ui, "Y final", |ui| ui.add(DragValue::new(&mut m.end_y).speed(1.0).max_decimals(1).fr().suffix(" px")).changed());
                        row(ui, "Courbe", |ui| {
                            let mut ch = false;
                            egui::ComboBox::from_id_salt("insp_ease").selected_text(ease_label(m.ease)).show_ui(ui, |ui| {
                                for e in [Ease::Linear, Ease::In, Ease::Out, Ease::InOut] { ch |= ui.selectable_value(&mut m.ease, e, ease_label(e)).changed(); }
                            });
                            ch
                        });
                    }
                    if c.motion.is_some() && theme::button(ui, Some(icon::FLAG), "Utiliser la position actuelle comme fin", false, true).clicked() {
                        let (s, x, y) = (c.scale, c.x, c.y);
                        if let Some(m) = &mut c.motion { m.end_scale = s; m.end_x = x; m.end_y = y; }
                    }
                });
                if !is_shape && !is_title {
                    let cropped = c.effects.cropped();
                    section(ui, "sec_crop", icon::CROP, "Rognage", cropped, |ui| {
                        ui.label(egui::RichText::new("Les bords rognés deviennent transparents : la piste du dessous apparaît.").small().color(theme::TEXT_DIM));
                        for (i, label) in [(0, "Gauche"), (2, "Droite"), (1, "Haut"), (3, "Bas")] {
                            row(ui, label, |ui| ui.add(Slider::new(&mut c.effects.crop[i], 0.0..=0.45).step_by(0.01).percent()).changed());
                        }
                        if theme::button(ui, Some(icon::UNDO), "Retirer le rognage", false, cropped).clicked() { c.effects.crop = [0.0; 4]; }
                    });
                    let keyed = c.effects.keyed();
                    section(ui, "sec_key", icon::EYEDROPPER, "Fond vert", keyed, |ui| {
                        ui.label(egui::RichText::new("Fond vert ou bleu : sa couleur devient transparente, la piste du dessous apparaît.").small().color(theme::TEXT_DIM));
                        let mut on = keyed;
                        if theme::pill_toggle(ui, &mut on, "Retirer le fond").changed() {
                            c.effects.key = on.then(ChromaKey::default);
                            // The real screen colour is read from the picture right away.
                            *detect_key |= on;
                        }
                        if let Some(k) = &mut c.effects.key {
                            row(ui, "Couleur", |ui| {
                                let mut ch = ui.color_edit_button_srgb(&mut k.color).on_hover_text("Couleur du fond à retirer").changed();
                                for (rgb, label) in [(ChromaKey::GREEN, "Vert"), (ChromaKey::BLUE, "Bleu")] {
                                    if ui.small_button(label).on_hover_text(format!("Fond {} de studio", label.to_lowercase())).clicked() { k.color = rgb; ch = true; }
                                }
                                ch
                            });
                            if theme::button(ui, Some(icon::EYEDROPPER), "Détecter la couleur du fond", false, true)
                                .on_hover_text("Prend la couleur la plus présente sur les bords de l’image, à la tête de lecture").clicked() { *detect_key = true; }
                            row(ui, "Tolérance", |ui| ui.add(Slider::new(&mut k.similarity, 0.01..=0.6).step_by(0.01).percent())
                                .on_hover_text("Plus haut : plus de nuances du fond disparaissent (trop haut : le sujet aussi)").changed());
                            row(ui, "Douceur", |ui| ui.add(Slider::new(&mut k.blend, 0.0..=0.5).step_by(0.01).percent())
                                .on_hover_text("Bord progressif entre le sujet et le fond").changed());
                            if k.screen().is_some() {
                                row(ui, "Reflets", |ui| theme::pill_toggle(ui, &mut k.despill, "").on_hover_text("Retire la lueur verte (ou bleue) renvoyée par le fond sur le sujet").changed());
                            }
                            // The toggle above turns the key off; this only brings the sliders back.
                            let defaults = ChromaKey { color: k.color, ..ChromaKey::default() };
                            if theme::button(ui, Some(icon::UNDO), "Réglages par défaut", false, *k != defaults)
                                .on_hover_text("Tolérance, douceur et reflets d’origine ; la couleur du fond reste").clicked() { *k = defaults; }
                        }
                    });
                    let e0 = c.effects;
                    let colour_set = e0.brightness != 0.0 || e0.contrast != 1.0 || e0.saturation != 1.0 || e0.hue != 0.0 || e0.temperature != 0.0 || e0.tint != 0.0 || e0.gamma != 1.0;
                    section(ui, "sec_color", icon::EFFECTS, "Couleur", colour_set, |ui| {
                        let e = &mut c.effects;
                        row(ui, "Température", |ui| ui.add(Slider::new(&mut e.temperature, -1.0..=1.0).max_decimals(2).fr()).on_hover_text("Froid (bleu) à chaud (orangé)").changed());
                        row(ui, "Nuance", |ui| ui.add(Slider::new(&mut e.tint, -1.0..=1.0).max_decimals(2).fr()).on_hover_text("Vert à magenta").changed());
                        row(ui, "Luminosité", |ui| ui.add(Slider::new(&mut e.brightness, -1.0..=1.0).max_decimals(2).fr()).changed());
                        row(ui, "Contraste", |ui| ui.add(Slider::new(&mut e.contrast, 0.0..=2.0).max_decimals(2).fr()).changed());
                        row(ui, "Gamma", |ui| ui.add(Slider::new(&mut e.gamma, 0.2..=3.0).logarithmic(true).max_decimals(2).fr()).on_hover_text("Éclaircit ou assombrit les tons moyens").changed());
                        row(ui, "Saturation", |ui| ui.add(Slider::new(&mut e.saturation, 0.0..=3.0).max_decimals(2).fr()).changed());
                        row(ui, "Teinte", |ui| ui.add(Slider::new(&mut e.hue, -180.0..=180.0).max_decimals(0).fr().suffix("°")).changed());
                        if theme::button(ui, Some(icon::UNDO), "Réinitialiser la couleur", false, colour_set).clicked() {
                            e.brightness = 0.0; e.contrast = 1.0; e.saturation = 1.0; e.hue = 0.0; e.temperature = 0.0; e.tint = 0.0; e.gamma = 1.0;
                        }
                    });
                    section(ui, "sec_fx", icon::EFFECTS, "Effets", !c.effects.look_neutral(), |ui| {
                        let e = &mut c.effects;
                        row(ui, "Flou", |ui| ui.add(Slider::new(&mut e.blur, 0.0..=40.0).max_decimals(1).fr().suffix(" px")).changed());
                        row(ui, "Netteté", |ui| ui.add(Slider::new(&mut e.sharpen, 0.0..=1.5).max_decimals(2).fr()).changed());
                        row(ui, "Vignettage", |ui| ui.add(Slider::new(&mut e.vignette, 0.0..=1.0).max_decimals(2).fr()).changed());
                        ui.horizontal_wrapped(|ui| {
                            theme::pill_toggle(ui, &mut e.grayscale, "N&B");
                            theme::pill_toggle(ui, &mut e.sepia, "Sépia");
                        });
                        ui.horizontal_wrapped(|ui| {
                            theme::pill_toggle(ui, &mut e.flip_h, "Miroir H");
                            theme::pill_toggle(ui, &mut e.flip_v, "Miroir V");
                        });
                        ui.add_space(4.0);
                        theme::caption(ui, "Préréglages");
                        ui.horizontal_wrapped(|ui| {
                            for pr in EffectPreset::ALL {
                                if pr == EffectPreset::Aucun { continue; }
                                if ui.small_button(pr.label()).clicked() { pr.apply(e); }
                            }
                        });
                        if theme::button(ui, Some(icon::UNDO), "Réinitialiser les effets", false, !e.look_neutral()).clicked() { EffectPreset::Aucun.apply(e); }
                    });
                }
            }
            if audible {
                section(ui, "sec_audio", icon::VOLUME, "Audio", true, |ui| {
                    row(ui, "Volume", |ui| ui.add(Slider::new(&mut c.volume, 0.0..=4.0).step_by(0.05).percent()).changed());
                    row(ui, "Fondu entrée", |ui| ui.add(DragValue::new(&mut c.fade_in).speed(0.02).range(0.0..=1e5).max_decimals(2).fr().suffix(" s")).changed());
                    row(ui, "Fondu sortie", |ui| ui.add(DragValue::new(&mut c.fade_out).speed(0.02).range(0.0..=1e5).max_decimals(2).fr().suffix(" s")).changed());
                    row(ui, "Débruitage", |ui| theme::pill_toggle(ui, &mut c.denoise, "").on_hover_text("Réduit le souffle et les bruits de fond").changed());
                    row(ui, "Niveau égal", |ui| theme::pill_toggle(ui, &mut c.normalize, "").on_hover_text("Égalise le volume : les passages faibles sont remontés").changed());
                    let db = |v: f64, _| if v.abs() < 0.05 { "0 dB".to_string() } else { format!("{v:+.0} dB") };
                    row(ui, "Graves", |ui| ui.add(Slider::new(&mut c.bass, -12.0..=12.0).step_by(1.0).custom_formatter(db).custom_parser(parse_num))
                        .on_hover_text("Sons graves : voix plus chaude (+) ou moins sourde (-)").changed());
                    row(ui, "Aigus", |ui| ui.add(Slider::new(&mut c.treble, -12.0..=12.0).step_by(1.0).custom_formatter(db).custom_parser(parse_num))
                        .on_hover_text("Sons aigus : voix plus claire (+) ou moins sifflante (-)").changed());
                    // Presets wrap on their own line so the panel never grows wider than it is.
                    ui.add_space(2.0);
                    theme::caption(ui, "Préréglages");
                    ui.horizontal_wrapped(|ui| {
                        if ui.small_button("Fondus 0,5 s").on_hover_text("Fondu d’entrée et de sortie de 0,5 s").clicked() { c.fade_in = 0.5; c.fade_out = 0.5; }
                        if ui.small_button("Voix claire").on_hover_text("Graves -3 dB, aigus +4 dB, niveau égal").clicked() { c.bass = -3.0; c.treble = 4.0; c.normalize = true; }
                        if ui.small_button("Muet").clicked() { c.volume = 0.0; }
                        if ui.small_button("Son d’origine").on_hover_text("Volume 100 %, graves et aigus à 0").clicked() { c.volume = 1.0; c.bass = 0.0; c.treble = 0.0; }
                    });
                });
            }
            if let Some(t) = &mut c.title {
                section(ui, "sec_title", icon::TEXT, "Titre", true, |ui| {
                    ui.add(egui::TextEdit::multiline(&mut t.content).desired_rows(3).desired_width(f32::INFINITY));
                    row(ui, "Taille", |ui| ui.add(Slider::new(&mut t.size, 8.0..=400.0).logarithmic(true).max_decimals(0).fr().suffix(" px")).changed());
                    color_row(ui, "Couleur", &mut t.color);
                    row(ui, "Police", |ui| {
                        let mut ch = false;
                        egui::ComboBox::from_id_salt("insp_font").selected_text(t.font.clone()).show_ui(ui, |ui| {
                            for f in crate::title::FONTS { ch |= ui.selectable_value(&mut t.font, f.to_string(), f).changed(); }
                        });
                        ch
                    });
                    row(ui, "Style", |ui| {
                        let b = ui.toggle_value(&mut t.bold, egui::RichText::new("  G  ").strong()).on_hover_text("Gras");
                        let i = ui.toggle_value(&mut t.italic, egui::RichText::new("  I  ").italics()).on_hover_text("Italique");
                        b.changed() || i.changed()
                    });
                    if t.content.contains('\n') {
                        row(ui, "Alignement", |ui| theme::segmented(ui, "insp_align", &mut t.align, &[(TextAlign::Left, "Gauche"), (TextAlign::Center, "Centre"), (TextAlign::Right, "Droite")]));
                    }
                    row(ui, "Fond", |ui| {
                        let mut on = t.background[3] > 0;
                        let mut ch = false;
                        if theme::pill_toggle(ui, &mut on, "").changed() { t.background = if on { [0, 0, 0, 160] } else { [0, 0, 0, 0] }; ch = true; }
                        if on { ch |= ui.color_edit_button_srgba_unmultiplied(&mut t.background).changed(); }
                        ch
                    });
                    row(ui, "Contour", |ui| ui.add(Slider::new(&mut t.outline, 0.0..=20.0).max_decimals(1).fr().suffix(" px")).changed());
                    if t.outline > 0.0 { color_row(ui, "Couleur contour", &mut t.outline_color); }
                    row(ui, "Ombre", |ui| theme::pill_toggle(ui, &mut t.shadow, "").changed());
                    if t.background[3] > 0 || t.border[3] > 0 {
                        row(ui, "Coins arrondis", |ui| ui.add(Slider::new(&mut t.radius, 0.0..=80.0).max_decimals(0).fr().suffix(" px")).changed());
                    }
                    row(ui, "Bordure", |ui| {
                        let mut on = t.border[3] > 0 && t.border_width > 0.0;
                        let mut ch = false;
                        if theme::pill_toggle(ui, &mut on, "").changed() {
                            if on { t.border = [96, 205, 255, 255]; t.border_width = t.border_width.max(3.0); } else { t.border = [0; 4]; }
                            ch = true;
                        }
                        if on {
                            ch |= ui.color_edit_button_srgba_unmultiplied(&mut t.border).changed();
                            ch |= ui.add(DragValue::new(&mut t.border_width).speed(0.2).range(0.5..=30.0).max_decimals(1).suffix(" px")).changed();
                        }
                        ch
                    });
                    row(ui, "Étiquette", |ui| ui.add(egui::TextEdit::singleline(&mut t.label).hint_text("ex. VOUS").desired_width(140.0)).changed());
                    if !t.label.is_empty() { color_row(ui, "Couleur étiquette", &mut t.label_color); }
                    row(ui, "Coches", |ui| theme::pill_toggle(ui, &mut t.bullets, "").changed());
                    row(ui, "Halo", |ui| ui.add(Slider::new(&mut t.glow, 0.0..=1.0).max_decimals(2).fr()).changed());
                    row(ui, "Espacement", |ui| ui.add(Slider::new(&mut t.spacing, 0.0..=60.0).max_decimals(0).fr().suffix(" px")).changed());
                    row(ui, "Apparition", |ui| {
                        use crate::model::{AnimKind, TextAnim};
                        let mut kind = t.anim.map(|a| Some(a.kind)).unwrap_or(None);
                        let ch = theme::segmented(ui, "insp_anim", &mut kind, &[(None, "Aucune"), (Some(AnimKind::Typewriter), "Frappe"), (Some(AnimKind::Letters), "Lettres"), (Some(AnimKind::Lines), "Lignes"), (Some(AnimKind::Counter), "Compteur")]);
                        if ch {
                            t.anim = kind.map(|k| TextAnim { kind: k, start: 0.2, duration: match k { AnimKind::Typewriter | AnimKind::Counter => 1.5, AnimKind::Letters => 0.05, AnimKind::Lines => 0.4 }, cursor: k == AnimKind::Typewriter, at: None });
                        }
                        ch
                    });
                    if let Some(a) = &mut t.anim {
                        row(ui, "Départ", |ui| ui.add(DragValue::new(&mut a.start).speed(0.02).range(0.0..=60.0).max_decimals(2).suffix(" s")).changed());
                        let lab = match a.kind { crate::model::AnimKind::Typewriter => "Durée de frappe", crate::model::AnimKind::Counter => "Durée du comptage",
                            crate::model::AnimKind::Letters => "Écart entre lettres", crate::model::AnimKind::Lines => "Écart entre lignes" };
                        row(ui, lab, |ui| ui.add(DragValue::new(&mut a.duration).speed(0.02).range(0.0..=60.0).max_decimals(2).suffix(" s")).changed());
                        if a.kind == crate::model::AnimKind::Typewriter { row(ui, "Curseur", |ui| theme::pill_toggle(ui, &mut a.cursor, "").changed()); }
                    }
                });
            }
            if let Some(s) = &mut c.shape {
                section(ui, "sec_shape", icon::SHAPES, "Annotation", true, |ui| {
                    row(ui, "Forme", |ui| {
                        let mut ch = false;
                        egui::ComboBox::from_id_salt("insp_shape").selected_text(s.kind.label()).show_ui(ui, |ui| {
                            for k in ShapeKind::ALL { ch |= ui.selectable_value(&mut s.kind, k, k.label()).changed(); }
                        });
                        ch
                    });
                    row(ui, "Largeur", |ui| ui.add(DragValue::new(&mut s.w).speed(2.0).range(4.0..=8000.0).max_decimals(0).fr().suffix(" px")).changed());
                    row(ui, "Hauteur", |ui| ui.add(DragValue::new(&mut s.h).speed(2.0).range(4.0..=8000.0).max_decimals(0).fr().suffix(" px")).changed());
                    if s.kind != ShapeKind::Highlight {
                        row(ui, "Épaisseur", |ui| ui.add(Slider::new(&mut s.stroke, 0.0..=60.0).max_decimals(0).fr().suffix(" px")).changed());
                        color_row(ui, "Trait", &mut s.color);
                    }
                    color_row(ui, "Remplissage", &mut s.fill);
                });
            }
        });
    });
    if locked { return false; }
    let src = if still { None } else { media.as_ref().map(|m| m.duration) };
    sanitize(&mut c, fps, src);
    if timing {
        // Keep clips from overlapping: move to the nearest free spot.
        c.start = p.free_start(ti, c.start, c.duration(), Some(c.id));
    }
    let changed = serde_json::to_string(&c).ok() != serde_json::to_string(&before).ok();
    if changed {
        p.tracks[ti].clips[ci] = c;
        crate::timeline::sort_track(p, ti);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placements() {
        // 4:3 picture in a 16:9 frame: contain fit by height.
        assert_eq!(Placement::Fit.apply(1920.0, 1080.0, 640.0, 480.0, 0.3), (1.0, 0.0, 0.0));
        let (s, x, y) = Placement::Fill.apply(1920.0, 1080.0, 640.0, 480.0, 1.0);
        assert!((s - 4.0 / 3.0).abs() < 1e-5 && x == 0.0 && y == 0.0);
        // Corner: 35 % of the fitted 1440 x 1080, 43.2 px from the edges.
        let (s, x, y) = Placement::TopLeft.apply(1920.0, 1080.0, 640.0, 480.0, 1.0);
        let (w, h) = (1440.0 * 0.35, 1080.0 * 0.35);
        assert!((s - 0.35).abs() < 1e-6);
        assert!((x - -(960.0 - w / 2.0 - 43.2)).abs() < 1e-3 && (y - -(540.0 - h / 2.0 - 43.2)).abs() < 1e-3);
        // A small picture keeps its scale; the opposite corner mirrors the offsets.
        let (s2, x2, y2) = Placement::BottomRight.apply(1920.0, 1080.0, 640.0, 480.0, 0.5);
        assert!(s2 == 0.5 && x2 > 0.0 && y2 > 0.0);
        let r = crate::preview::layer_rect(eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(1920.0, 1080.0)), 1920.0, 1080.0, 640.0, 480.0, s2, x2, y2);
        assert!((r.right() - (1920.0 - 43.2)).abs() < 1e-3 && (r.bottom() - (1080.0 - 43.2)).abs() < 1e-3);
    }

    #[test]
    fn typed_values() {
        assert_eq!(parse_num("12,5 %"), Some(12.5));
        assert_eq!(parse_num(" 80% "), Some(80.0));
        assert_eq!(parse_num("+3 dB"), Some(3.0));
        assert_eq!(parse_num("−4"), Some(-4.0));
        assert_eq!(parse_num("×0,25"), Some(0.25));
        assert_eq!(parse_num("1 920 px"), Some(1920.0));
        assert_eq!(parse_num("2.5s"), Some(2.5));
        assert_eq!(parse_num("abc"), None);
        assert_eq!(parse_num(""), None);
        // Shown with a decimal comma, never "-0".
        assert_eq!(comma(1.5, 0..=3), "1,5");
        assert_eq!(comma(-0.0, 0..=2), "0");
        assert_eq!(comma(-0.0001, 0..=2), "0,00");
        assert_eq!(comma(-12.25, 2..=2), "-12,25");
        for v in [0.0, 1.5, -3.25, 1920.0] { assert_eq!(parse_num(&comma(v, 0..=3)), Some(v)); }
        // Crop: each border 0..45 %, never NaN; the look reset keeps it, its own reset clears it.
        let mut c = Clip { out: 2.0, ..Default::default() };
        c.effects.crop = [0.9, -1.0, f32::NAN, 0.2];
        sanitize(&mut c, 30, None);
        assert_eq!(c.effects.crop, [0.45, 0.0, 0.0, 0.2]);
        c.effects.grayscale = true;
        assert!(!c.effects.look_neutral() && c.effects.cropped());
        EffectPreset::Aucun.apply(&mut c.effects);
        assert!(c.effects.look_neutral() && c.effects.cropped() && !c.effects.is_neutral());
    }

    #[test]
    fn sanitize_bounds() {
        let mut c = Clip { id: 1, media_id: Some(1), start: -2.0, input: 3.0, out: 2.0, volume: 9.0, fade_in: 50.0, fade_out: 0.0, speed: 10.0, scale: 1.0, x: 0.0, y: 0.0, opacity: 2.0, title: None, ..Default::default() };
        sanitize(&mut c, 10, Some(10.0));
        assert_eq!(c.start, 0.0);
        assert_eq!(c.speed, 4.0);
        assert!((c.out - 3.1).abs() < 1e-9);
        assert!(c.fade_in <= c.duration() + 1e-9);
        assert_eq!(c.opacity, 1.0);
        assert_eq!(c.volume, 4.0);
    }

    #[test]
    fn sanitize_new_ranges() {
        let mut c = Clip { out: 2.0, rotation: 900.0, ..Default::default() };
        c.effects.brightness = 3.0;
        c.effects.blur = -1.0;
        c.effects.saturation = 9.0;
        c.effects.hue = 400.0;
        c.motion = Some(Motion { end_scale: 0.0, end_x: 0.0, end_y: 0.0, ease: Ease::Linear });
        c.transition = Some(Transition { kind: TransitionKind::Fade, duration: 10.0 });
        c.shape = Some(crate::model::Shape { w: 0.0, ..crate::model::Shape::new(ShapeKind::Arrow) });
        sanitize(&mut c, 30, None);
        assert_eq!(c.rotation, 360.0);
        assert_eq!(c.effects.brightness, 1.0);
        assert_eq!(c.effects.blur, 0.0);
        assert_eq!(c.effects.saturation, 3.0);
        assert_eq!(c.effects.hue, 180.0);
        assert!(c.motion.unwrap().end_scale > 0.0);
        assert!((c.transition.unwrap().duration - 2.0).abs() < 1e-9);
        assert_eq!(c.shape.unwrap().w, 4.0);
        // Colour fields and reverse on a still.
        let mut c = Clip { out: 2.0, reverse: true, ..Default::default() };
        c.effects.temperature = 5.0;
        c.effects.gamma = 0.0;
        c.effects.sharpen = f32::NAN;
        sanitize(&mut c, 30, None);
        assert_eq!((c.effects.temperature, c.effects.gamma, c.effects.sharpen, c.reverse), (1.0, 0.2, 0.0, false));
    }
}
