//! Command palette (Ctrl+K): every action by its name, searched without caring about case or accents.
//! Enter runs the highlighted action; the arrows move; Échap closes.

use super::*;
use crate::model::ShapeKind;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cmd {
    Import, Open, Save, SaveAs, New, Export, Record, Still, PlayPause, GoStart, GoEnd, Split, SplitAll, TrimStart, TrimEnd,
    Delete, RippleDelete, Duplicate, Copy, Paste, Undo, Redo, Marker, MarkIn, MarkOut, ClearInOut, Freeze, Reverse, Detach,
    Grid, Snap, FitTimeline, VideoTrack, AudioTrack, Help, Lien, Lift, Extract, PasteAttrs, GoIn, GoOut, Update, Notes,
    Title(usize), Shape(ShapeKind), Transition(TransitionKind), TransitionAll(TransitionKind), Effect(EffectPreset),
}

pub struct Entry {
    pub cmd: Cmd,
    pub label: String,
    /// Shortcut shown on the right ("" = none).
    pub keys: &'static str,
    pub icon: &'static str,
    /// More words found by the search, not shown.
    pub extra: &'static str,
}

#[derive(Default)]
pub struct Palette {
    pub open: bool,
    pub query: String,
    pub sel: usize,
    /// The text field takes the keyboard on the next frame.
    pub focus: bool,
}

/// `s` in lower case without accents (and with straight apostrophes), for searching.
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        match c {
            'à' | 'â' | 'ä' | 'á' => out.push('a'),
            'é' | 'è' | 'ê' | 'ë' => out.push('e'),
            'î' | 'ï' | 'í' => out.push('i'),
            'ô' | 'ö' | 'ó' => out.push('o'),
            'ù' | 'û' | 'ü' | 'ú' => out.push('u'),
            'ç' => out.push('c'),
            'œ' => out.push_str("oe"),
            'æ' => out.push_str("ae"),
            '’' | '‘' => out.push('\''),
            c => out.push(c),
        }
    }
    out
}

/// Every action of the palette, in the order shown for an empty search.
pub fn entries() -> Vec<Entry> {
    let e = |cmd, label: &str, keys, icon, extra| Entry { cmd, label: label.to_string(), keys, icon, extra };
    let mut v = vec![
        e(Cmd::Import, "Importer des médias…", "Ctrl+I", icon::IMPORT, "ajouter fichier video son image"),
        e(Cmd::Export, "Exporter la vidéo…", "Ctrl+E", icon::EXPORT, "rendu mp4 gif mp3 enregistrer film"),
        e(Cmd::PlayPause, "Lecture / pause", "Espace", icon::PLAY, "lire jouer play"),
        e(Cmd::Split, "Scinder le clip", "S", icon::CUT, "couper diviser"),
        e(Cmd::SplitAll, "Scinder toutes les pistes", "Maj+S", icon::CUT, "couper diviser tout"),
        e(Cmd::Lift, "Retirer entre entrée et sortie", ";", icon::DELETE, "lift lever supprimer plage garder trou"),
        e(Cmd::Extract, "Extraire entre entrée et sortie", "'", icon::CUT, "extract supprimer plage refermer resserrer"),
        e(Cmd::PasteAttrs, "Coller les attributs", "Ctrl+Alt+V", icon::COPY, "effets cadrage opacite son appliquer"),
        e(Cmd::GoIn, "Aller au point d’entrée", "Maj+I", icon::PREV_MARK, "debut in"),
        e(Cmd::GoOut, "Aller au point de sortie", "Maj+O", icon::NEXT_MARK, "fin out"),
        e(Cmd::Notes, "Nouveautés de cette version", "", icon::INFO, "patch note changelog version mise a jour"),
        e(Cmd::Update, "Rechercher une mise à jour", "", icon::UPDATE, "version nouvelle telecharger installer"),
        e(Cmd::TrimStart, "Couper le début jusqu’à la tête de lecture", "Q", icon::CUT, "raccourcir rogner resserrer"),
        e(Cmd::TrimEnd, "Couper la fin jusqu’à la tête de lecture", "W", icon::CUT, "raccourcir rogner resserrer"),
        e(Cmd::Delete, "Supprimer le clip", "Suppr", icon::DELETE, "effacer retirer"),
        e(Cmd::RippleDelete, "Supprimer le clip et resserrer la piste", "Maj+Suppr", icon::DELETE, "effacer trou"),
        e(Cmd::Duplicate, "Dupliquer le clip", "Ctrl+D", icon::COPY, "copie"),
        e(Cmd::Copy, "Copier le clip", "Ctrl+C", icon::COPY, ""),
        e(Cmd::Paste, "Coller à la tête de lecture", "Ctrl+V", icon::COPY, ""),
        e(Cmd::Undo, "Annuler", "Ctrl+Z", icon::UNDO, "retour"),
        e(Cmd::Redo, "Rétablir", "Ctrl+Y", icon::REDO, "refaire"),
        e(Cmd::Save, "Enregistrer le projet", "Ctrl+S", icon::SAVE, "sauvegarder"),
        e(Cmd::SaveAs, "Enregistrer le projet sous…", "Ctrl+Maj+S", icon::SAVE, "sauvegarder copie"),
        e(Cmd::Open, "Ouvrir un projet…", "Ctrl+O", icon::OPEN, "charger"),
        e(Cmd::New, "Nouveau projet", "", icon::NEW, "vide"),
        e(Cmd::Record, "Enregistrer l’écran…", "", icon::RECORD, "capture video ecran micro"),
        e(Cmd::Still, "Capturer l’image (PNG)…", "", icon::CAMERA, "photo instantane"),
        e(Cmd::GoStart, "Aller au début", "Origine", icon::SKIP_BACK, ""),
        e(Cmd::GoEnd, "Aller à la fin", "Fin", icon::SKIP_FWD, ""),
        e(Cmd::Marker, "Ajouter un marqueur", "M", icon::FLAG, "repere"),
        e(Cmd::MarkIn, "Début de la partie à exporter", "I", icon::FLAG, "point entree"),
        e(Cmd::MarkOut, "Fin de la partie à exporter", "O", icon::FLAG, "point sortie"),
        e(Cmd::ClearInOut, "Tout exporter (effacer début et fin de partie)", "Maj+X", icon::FLAG, "entree sortie"),
        e(Cmd::Freeze, "Arrêt sur image", "F", icon::PHOTO, "figer pause image fixe"),
        e(Cmd::Reverse, "Inverser le clip (lecture à l’envers)", "Ctrl+R", icon::REDO, "envers rembobiner"),
        e(Cmd::Detach, "Détacher l’audio du clip", "Ctrl+L", icon::MUSIC, "son separer"),
        e(Cmd::Grid, "Grille de cadrage", "G", icon::GRID, "tiers zones securite guides"),
        e(Cmd::Snap, "Activer ou couper le magnétisme", "N", icon::FIT, "aimant accrocher"),
        e(Cmd::FitTimeline, "Afficher tout le montage", "Maj+Z", icon::FIT, "zoom timeline"),
        e(Cmd::VideoTrack, "Ajouter une piste vidéo", "", icon::ADD, ""),
        e(Cmd::AudioTrack, "Ajouter une piste audio", "", icon::ADD, "son"),
        e(Cmd::Lien, "Lien IA (MCP) : piloter Raccord avec Claude…", "", icon::LINK, "intelligence artificielle assistant chat"),
        e(Cmd::Help, "Raccourcis clavier", "F1", icon::INFO, "aide clavier"),
    ];
    for (i, p) in library::title_presets().iter().enumerate() {
        v.push(Entry { cmd: Cmd::Title(i), label: format!("Titre : {}", p.name), keys: "", icon: icon::TEXT, extra: "texte ajouter" });
    }
    for k in ShapeKind::ALL {
        v.push(Entry { cmd: Cmd::Shape(k), label: format!("Forme : {}", k.label()), keys: "", icon: icon::SHAPES, extra: "annotation ajouter" });
    }
    for k in EffectPreset::ALL {
        v.push(Entry { cmd: Cmd::Effect(k), label: format!("Effet : {}", k.label()), keys: "", icon: icon::EFFECTS, extra: "filtre couleur image" });
    }
    for k in TransitionKind::ALL {
        v.push(Entry { cmd: Cmd::Transition(k), label: format!("Transition : {}", k.label()), keys: "", icon: icon::TRANSITIONS, extra: "clip selectionne coupe" });
    }
    for k in TransitionKind::ALL {
        v.push(Entry { cmd: Cmd::TransitionAll(k), label: format!("Transition sur toutes les coupes : {}", k.label()), keys: "", icon: icon::TRANSITIONS, extra: "partout" });
    }
    v
}

/// Entries holding every word of `query` (case and accents ignored), best first: label starting
/// with the query, then a label word starting with the first word, then the others, each in list order.
pub fn search<'a>(all: &'a [Entry], query: &str) -> Vec<&'a Entry> {
    let q = fold(query.trim());
    let words: Vec<&str> = q.split_whitespace().collect();
    if words.is_empty() { return all.iter().collect(); }
    let mut hits: Vec<(u8, usize, &Entry)> = all.iter().enumerate().filter_map(|(i, e)| {
        let label = fold(&e.label);
        let hay = format!("{label} {} {}", fold(e.extra), fold(e.keys));
        if !words.iter().all(|w| hay.contains(w)) { return None; }
        let rank = if label.starts_with(&q) { 0 } else if label.split(|c: char| !c.is_alphanumeric()).any(|lw| lw.starts_with(words[0])) { 1 } else { 2 };
        Some((rank, i, e))
    }).collect();
    hits.sort_by_key(|(r, i, _)| (*r, *i));
    hits.into_iter().map(|(_, _, e)| e).collect()
}

impl App {
    pub(super) fn open_palette(&mut self) {
        self.palette = Palette { open: true, focus: true, ..Default::default() };
    }

    pub(super) fn run_cmd(&mut self, cmd: Cmd, ctx: &Context) {
        let t = self.time();
        match cmd {
            Cmd::Import => self.open_dialog(DialogKind::Import),
            Cmd::Open => self.open_dialog(DialogKind::Open),
            Cmd::Save => self.save(),
            Cmd::SaveAs => self.open_dialog(DialogKind::SaveAs),
            Cmd::New => self.new_project(),
            Cmd::Export => self.start_export(),
            Cmd::Record => self.open_recorder(),
            Cmd::Still => self.capture_still(),
            Cmd::PlayPause => self.toggle_play(),
            Cmd::GoStart => { self.play = None; self.seek(0.0); }
            Cmd::GoEnd => { self.play = None; self.seek(self.project.duration()); }
            Cmd::Split => self.split(),
            Cmd::SplitAll => self.split_everything(),
            Cmd::Lift => self.lift_extract(false),
            Cmd::Extract => self.lift_extract(true),
            Cmd::PasteAttrs => self.paste_attributes(),
            Cmd::Notes => self.notes_open = true,
            Cmd::GoIn => self.go_to_mark(false),
            Cmd::GoOut => self.go_to_mark(true),
            Cmd::Update => if self.update.is_some() { self.start_update() } else {
                self.toasts.info("Recherche d’une mise à jour…");
                self.workers.spawn(|| Done::Update(true, crate::update::check()));
            },
            Cmd::TrimStart => self.ripple_trim_at(true),
            Cmd::TrimEnd => self.ripple_trim_at(false),
            Cmd::Delete => self.delete_selected(false),
            Cmd::RippleDelete => self.delete_selected(true),
            Cmd::Duplicate => self.duplicate(),
            Cmd::Copy => self.copy(ctx),
            Cmd::Paste => self.paste(),
            Cmd::Undo => self.undo(),
            Cmd::Redo => self.redo(),
            Cmd::Marker => self.add_marker(t),
            Cmd::MarkIn => self.set_in_out(false, t),
            Cmd::MarkOut => self.set_in_out(true, t),
            Cmd::ClearInOut => self.clear_in_out(),
            Cmd::Freeze => self.freeze_frame(),
            Cmd::Reverse => self.toggle_reverse(),
            Cmd::Detach => self.detach_audio_selected(),
            Cmd::Grid => self.grid ^= true,
            Cmd::Snap => {
                self.timeline.snap ^= true;
                self.toasts.info(if self.timeline.snap { "Magnétisme activé." } else { "Magnétisme désactivé." });
            }
            Cmd::FitTimeline => self.timeline.fit(&self.project),
            Cmd::VideoTrack | Cmd::AudioTrack => {
                add_track(&mut self.project, if cmd == Cmd::VideoTrack { TrackKind::Video } else { TrackKind::Audio });
                self.mark();
            }
            Cmd::Help => self.help_open = true,
            Cmd::Lien => self.lien_open = true,
            Cmd::Title(i) => self.add_title(i, None, t),
            Cmd::Shape(k) => self.add_shape(k, None, t),
            Cmd::Transition(k) => self.apply_transition(None, k),
            Cmd::TransitionAll(k) => self.apply_transition_all(k),
            Cmd::Effect(p) => self.apply_preset(None, p),
        }
    }

    pub(super) fn palette_window(&mut self, ctx: &Context) {
        if !self.palette.open { return; }
        let all = entries();
        let hits = search(&all, &self.palette.query);
        let mut run = None;
        let modal = egui::Modal::new(Id::new("palette_modal"))
            .frame(egui::Frame::new().fill(theme::BG2).corner_radius(CornerRadius::same(12)).inner_margin(12).stroke(Stroke::new(1.0, theme::BORDER)))
            .show(ctx, |ui| {
                ui.set_width(540.0);
                // The arrows and Enter belong to the list, not to the text field.
                let (down, up, enter) = ui.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::ArrowDown), i.consume_key(Modifiers::NONE, Key::ArrowUp), i.consume_key(Modifiers::NONE, Key::Enter)));
                let n = hits.len();
                let moved = down || up;
                if down && n > 0 { self.palette.sel = (self.palette.sel + 1).min(n - 1); }
                if up { self.palette.sel = self.palette.sel.saturating_sub(1); }
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(icon::SEARCH).font(theme::icon_font(16.0)).color(theme::TEXT_DIM));
                    let te = ui.add(egui::TextEdit::singleline(&mut self.palette.query).hint_text("Rechercher une action : scinder, fondu, exporter…")
                        .font(FontId::proportional(15.0)).frame(egui::Frame::NONE).desired_width(f32::INFINITY));
                    if std::mem::take(&mut self.palette.focus) { te.request_focus(); }
                    if te.changed() { self.palette.sel = 0; }
                });
                ui.separator();
                if hits.is_empty() {
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new("Aucune action ne correspond.").color(theme::TEXT_FAINT));
                    ui.add_space(6.0);
                }
                egui::ScrollArea::vertical().max_height(380.0).auto_shrink([false, true]).show(ui, |ui| {
                    for (i, e) in hits.iter().enumerate().take(80) {
                        let on = i == self.palette.sel;
                        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), egui::Sense::click());
                        if r.hovered() && ui.input(|inp| inp.pointer.delta() != egui::Vec2::ZERO) { self.palette.sel = i; }
                        if on {
                            ui.painter().rect_filled(rect, CornerRadius::same(theme::R_SM), theme::accent_soft(0.22));
                            if moved { r.scroll_to_me(None); }
                        }
                        let fg = if on { theme::TEXT } else { theme::TEXT_DIM };
                        ui.painter().text(pos2(rect.left() + 16.0, rect.center().y), Align2::CENTER_CENTER, e.icon, theme::icon_font(14.0), if on { theme::ACCENT } else { theme::TEXT_FAINT });
                        ui.painter().text(pos2(rect.left() + 34.0, rect.center().y), Align2::LEFT_CENTER, &e.label, FontId::proportional(13.5), fg);
                        if !e.keys.is_empty() {
                            ui.painter().text(pos2(rect.right() - 10.0, rect.center().y), Align2::RIGHT_CENTER, e.keys, FontId::monospace(12.0), theme::TEXT_FAINT);
                        }
                        if r.clicked() { run = Some(e.cmd); }
                    }
                });
                if enter { run = run.or_else(|| hits.get(self.palette.sel).map(|e| e.cmd)); }
            });
        if run.is_some() || modal.should_close() { self.palette.open = false; }
        if let Some(c) = run { self.run_cmd(c, ctx); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_search() {
        let all = entries();
        let first = |q: &str| search(&all, q).first().map(|e| e.label.clone()).unwrap_or_default();
        assert_eq!(first("annul"), "Annuler");
        assert_eq!(first("RETABLIR"), "Rétablir");
        assert_eq!(first("fondu noir"), "Transition : Fondu au noir");
        assert_eq!(first("exp"), "Exporter la vidéo…");
        assert_eq!(first("ctrl+e"), "Exporter la vidéo…");
        assert_eq!(first("ia"), "Lien IA (MCP) : piloter Raccord avec Claude…");
        assert!(search(&all, "noir et blanc").iter().any(|e| e.cmd == Cmd::Effect(EffectPreset::NoirBlanc)));
        assert!(search(&all, "zzz").is_empty());
        assert_eq!(search(&all, "  ").len(), all.len());
        // Every transition can be found by its own name, on the selected clip first.
        for k in TransitionKind::ALL { assert_eq!(search(&all, k.label())[0].cmd, Cmd::Transition(k), "{}", k.label()); }
        assert_eq!(fold("Œuvre Déjà l’été"), "oeuvre deja l'ete");
    }
}
