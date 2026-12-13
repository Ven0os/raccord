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
        e(Cmd::Import, crate::i18n::t("Importer des médias…", "Import media…"), "Ctrl+I", icon::IMPORT, crate::i18n::t("ajouter fichier video son image", "add file video sound image ajouter")),
        e(Cmd::Export, crate::i18n::t("Exporter la vidéo…", "Export the video…"), "Ctrl+E", icon::EXPORT, crate::i18n::t("rendu mp4 gif mp3 enregistrer film", "render mp4 gif mp3 save movie")),
        e(Cmd::PlayPause, crate::i18n::t("Lecture / pause", "Play / pause"), crate::i18n::t("Espace", "Space"), icon::PLAY, crate::i18n::t("lire jouer play", "play read lire")),
        e(Cmd::Split, crate::i18n::t("Scinder le clip", "Split the clip"), "S", icon::CUT, crate::i18n::t("couper diviser", "cut divide")),
        e(Cmd::SplitAll, crate::i18n::t("Scinder toutes les pistes", "Split all tracks"), crate::i18n::t("Maj+S", "Shift+S"), icon::CUT, crate::i18n::t("couper diviser tout", "cut divide all")),
        e(Cmd::Lift, crate::i18n::t("Retirer entre entrée et sortie", "Lift between in and out"), ";", icon::DELETE, crate::i18n::t("lift lever supprimer plage garder trou", "lift remove range keep gap")),
        e(Cmd::Extract, crate::i18n::t("Extraire entre entrée et sortie", "Extract between in and out"), "'", icon::CUT, crate::i18n::t("extract supprimer plage refermer resserrer", "extract remove range close gap")),
        e(Cmd::PasteAttrs, crate::i18n::t("Coller les attributs", "Paste attributes"), "Ctrl+Alt+V", icon::COPY, crate::i18n::t("effets cadrage opacite son appliquer", "effects framing opacity sound apply")),
        e(Cmd::GoIn, crate::i18n::t("Aller au point d’entrée", "Go to the in point"), crate::i18n::t("Maj+I", "Shift+I"), icon::PREV_MARK, crate::i18n::t("debut in", "start in")),
        e(Cmd::GoOut, crate::i18n::t("Aller au point de sortie", "Go to the out point"), crate::i18n::t("Maj+O", "Shift+O"), icon::NEXT_MARK, crate::i18n::t("fin out", "end out")),
        e(Cmd::Notes, crate::i18n::t("Nouveautés de cette version", "What's new in this version"), "", icon::INFO, crate::i18n::t("patch note changelog version mise a jour", "patch notes changelog version update")),
        e(Cmd::Update, crate::i18n::t("Rechercher une mise à jour", "Check for an update"), "", icon::UPDATE, crate::i18n::t("version nouvelle telecharger installer", "version new download install")),
        e(Cmd::TrimStart, crate::i18n::t("Couper le début jusqu’à la tête de lecture", "Trim the start up to the playhead"), "Q", icon::CUT, crate::i18n::t("raccourcir rogner resserrer", "shorten trim ripple")),
        e(Cmd::TrimEnd, crate::i18n::t("Couper la fin jusqu’à la tête de lecture", "Trim the end up to the playhead"), "W", icon::CUT, crate::i18n::t("raccourcir rogner resserrer", "shorten trim ripple")),
        e(Cmd::Delete, crate::i18n::t("Supprimer le clip", "Delete the clip"), crate::i18n::t("Suppr", "Del"), icon::DELETE, crate::i18n::t("effacer retirer", "erase remove")),
        e(Cmd::RippleDelete, crate::i18n::t("Supprimer le clip et resserrer la piste", "Delete the clip and close the gap"), crate::i18n::t("Maj+Suppr", "Shift+Del"), icon::DELETE, crate::i18n::t("effacer trou", "erase gap")),
        e(Cmd::Duplicate, crate::i18n::t("Dupliquer le clip", "Duplicate the clip"), "Ctrl+D", icon::COPY, "copie"),
        e(Cmd::Copy, crate::i18n::t("Copier le clip", "Copy the clip"), "Ctrl+C", icon::COPY, ""),
        e(Cmd::Paste, crate::i18n::t("Coller à la tête de lecture", "Paste at the playhead"), "Ctrl+V", icon::COPY, ""),
        e(Cmd::Undo, crate::i18n::t("Annuler", "Cancel"), "Ctrl+Z", icon::UNDO, "retour"),
        e(Cmd::Redo, crate::i18n::t("Rétablir", "Redo"), "Ctrl+Y", icon::REDO, "refaire"),
        e(Cmd::Save, crate::i18n::t("Enregistrer le projet", "Save the project"), "Ctrl+S", icon::SAVE, "sauvegarder"),
        e(Cmd::SaveAs, crate::i18n::t("Enregistrer le projet sous…", "Save the project as…"), crate::i18n::t("Ctrl+Maj+S", "Ctrl+Shift+S"), icon::SAVE, crate::i18n::t("sauvegarder copie", "save copy")),
        e(Cmd::Open, crate::i18n::t("Ouvrir un projet…", "Open a project…"), "Ctrl+O", icon::OPEN, "charger"),
        e(Cmd::New, crate::i18n::t("Nouveau projet", "New project"), "", icon::NEW, "vide"),
        e(Cmd::Record, crate::i18n::t("Enregistrer l’écran…", "Record the screen…"), "", icon::RECORD, crate::i18n::t("capture video ecran micro", "capture video screen microphone")),
        e(Cmd::Still, crate::i18n::t("Capturer l’image (PNG)…", "Capture the picture (PNG)…"), "", icon::CAMERA, crate::i18n::t("photo instantane", "photo snapshot still")),
        e(Cmd::GoStart, crate::i18n::t("Aller au début", "Go to the start"), crate::i18n::t("Origine", "Home"), icon::SKIP_BACK, ""),
        e(Cmd::GoEnd, crate::i18n::t("Aller à la fin", "Go to the end"), crate::i18n::t("Fin", "End"), icon::SKIP_FWD, ""),
        e(Cmd::Marker, crate::i18n::t("Ajouter un marqueur", "Add a marker"), "M", icon::FLAG, "repere"),
        e(Cmd::MarkIn, crate::i18n::t("Début de la partie à exporter", "Start of the part to export"), "I", icon::FLAG, crate::i18n::t("point entree", "in point")),
        e(Cmd::MarkOut, crate::i18n::t("Fin de la partie à exporter", "End of the part to export"), "O", icon::FLAG, crate::i18n::t("point sortie", "out point")),
        e(Cmd::ClearInOut, crate::i18n::t("Tout exporter (effacer début et fin de partie)", "Export everything (clear the start and end of the part)"), crate::i18n::t("Maj+X", "Shift+X"), icon::FLAG, crate::i18n::t("entree sortie", "in out")),
        e(Cmd::Freeze, crate::i18n::t("Arrêt sur image", "Freeze frame"), "F", icon::PHOTO, crate::i18n::t("figer pause image fixe", "freeze pause still picture")),
        e(Cmd::Reverse, crate::i18n::t("Inverser le clip (lecture à l’envers)", "Reverse the clip (play backwards)"), "Ctrl+R", icon::REDO, crate::i18n::t("envers rembobiner", "backwards rewind")),
        e(Cmd::Detach, crate::i18n::t("Détacher l’audio du clip", "Detach the clip's audio"), "Ctrl+L", icon::MUSIC, crate::i18n::t("son separer", "sound separate")),
        e(Cmd::Grid, crate::i18n::t("Grille de cadrage", "Framing grid"), "G", icon::GRID, crate::i18n::t("tiers zones securite guides", "thirds safe areas guides")),
        e(Cmd::Snap, crate::i18n::t("Activer ou couper le magnétisme", "Turn snapping on or off"), "N", icon::FIT, crate::i18n::t("aimant accrocher", "magnet snap")),
        e(Cmd::FitTimeline, crate::i18n::t("Afficher tout le montage", "Show the whole edit"), crate::i18n::t("Maj+Z", "Shift+Z"), icon::FIT, "zoom timeline"),
        e(Cmd::VideoTrack, crate::i18n::t("Ajouter une piste vidéo", "Add a video track"), "", icon::ADD, ""),
        e(Cmd::AudioTrack, crate::i18n::t("Ajouter une piste audio", "Add an audio track"), "", icon::ADD, "son"),
        e(Cmd::Lien, crate::i18n::t("Lien IA (MCP) : piloter Raccord avec Claude…", "AI link (MCP): drive Raccord with Claude…"), "", icon::LINK, crate::i18n::t("intelligence artificielle assistant chat", "artificial intelligence assistant chat")),
        e(Cmd::Help, crate::i18n::t("Raccourcis clavier", "Keyboard shortcuts"), "F1", icon::INFO, crate::i18n::t("aide clavier", "help keyboard")),
    ];
    for (i, p) in library::title_presets().iter().enumerate() {
        v.push(Entry { cmd: Cmd::Title(i), label: (if crate::i18n::english() { format!("Title: {}", crate::i18n::tr(p.name)) } else { format!("Titre : {}", p.name) }), keys: "", icon: icon::TEXT, extra: crate::i18n::t("texte ajouter", "text add") });
    }
    for k in ShapeKind::ALL {
        v.push(Entry { cmd: Cmd::Shape(k), label: (if crate::i18n::english() { format!("Shape: {}", k.label()) } else { format!("Forme : {}", k.label()) }), keys: "", icon: icon::SHAPES, extra: crate::i18n::t("annotation ajouter", "annotation add") });
    }
    for k in EffectPreset::ALL {
        v.push(Entry { cmd: Cmd::Effect(k), label: (if crate::i18n::english() { format!("Effect: {}", k.label()) } else { format!("Effet : {}", k.label()) }), keys: "", icon: icon::EFFECTS, extra: crate::i18n::t("filtre couleur image", "filter colour picture") });
    }
    for k in TransitionKind::ALL {
        v.push(Entry { cmd: Cmd::Transition(k), label: (if crate::i18n::english() { format!("Transition: {}", k.label()) } else { format!("Transition : {}", k.label()) }), keys: "", icon: icon::TRANSITIONS, extra: crate::i18n::t("clip selectionne coupe", "selected clip cut") });
    }
    for k in TransitionKind::ALL {
        v.push(Entry { cmd: Cmd::TransitionAll(k), label: (if crate::i18n::english() { format!("Transition on every cut: {}", k.label()) } else { format!("Transition sur toutes les coupes : {}", k.label()) }), keys: "", icon: icon::TRANSITIONS, extra: "partout" });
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
                self.toasts.info(crate::i18n::t("Recherche d’une mise à jour…", "Checking for an update…"));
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
                self.toasts.info(if self.timeline.snap { crate::i18n::t("Magnétisme activé.", "Snapping on.") } else { crate::i18n::t("Magnétisme désactivé.", "Snapping off.") });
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
                    let te = ui.add(egui::TextEdit::singleline(&mut self.palette.query).hint_text(crate::i18n::t("Rechercher une action : scinder, fondu, exporter…", "Search for an action: split, fade, export…"))
                        .font(FontId::proportional(15.0)).frame(egui::Frame::NONE).desired_width(f32::INFINITY));
                    if std::mem::take(&mut self.palette.focus) { te.request_focus(); }
                    if te.changed() { self.palette.sel = 0; }
                });
                ui.separator();
                if hits.is_empty() {
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new(crate::i18n::t("Aucune action ne correspond.", "No action matches.")).color(theme::TEXT_FAINT));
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
