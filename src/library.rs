#![allow(deprecated)]
//! Left panel: media bin + transitions / effects / titles / annotations libraries.
use crate::compose::{self, Canvas};
use crate::model::{EffectPreset, Effects, Media, MediaType, Project, Shape, ShapeKind, TextAlign, Title, TransitionGroup, TransitionKind};
use crate::theme::{self, icon};
use crate::ui_types::DragPayload;
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Id, Pos2, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui, pos2, vec2};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tab { #[default] Medias, Transitions, Effets, Titres, Annotations }

impl Tab {
    pub const ALL: [Tab; 5] = [Tab::Medias, Tab::Transitions, Tab::Effets, Tab::Titres, Tab::Annotations];
    pub fn label(self) -> &'static str {
        match self { Tab::Medias => crate::i18n::t("Médias", "Media"), Tab::Transitions => "Transitions", Tab::Effets => crate::i18n::t("Effets", "Effects"), Tab::Titres => crate::i18n::t("Titres", "Titles"), Tab::Annotations => "Annotations" }
    }
    fn icon(self) -> &'static str {
        match self { Tab::Medias => icon::VIDEO, Tab::Transitions => icon::TRANSITIONS, Tab::Effets => icon::EFFECTS, Tab::Titres => icon::TEXT, Tab::Annotations => icon::SHAPES }
    }
    /// Parses a `--tab` argument (case and accents ignored).
    pub fn parse(s: &str) -> Option<Tab> {
        let s = s.to_lowercase().replace('é', "e");
        Tab::ALL.into_iter().find(|t| (t.label().to_lowercase().replace('é', "e").starts_with(&s) || format!("{t:?}").to_lowercase().starts_with(&s)) && !s.is_empty())
    }
}

/// What the library asks the app to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Import,
    Record,
    RemoveMedia(u64),
    AppendMedia(u64),
    /// Insert at the playhead, pushing the rest of the track.
    InsertMedia(u64),
    /// Turn on or off: imported media go straight into the montage.
    ToggleAutoAdd,
    Drag(DragPayload),
    ApplyTransition(TransitionKind),
    /// Same transition on every cut of the unlocked video tracks.
    ApplyTransitionAll(TransitionKind),
    ApplyPreset(EffectPreset),
    AddTitle(usize),
    AddShape(ShapeKind),
    /// Import a .srt / .vtt file as title clips.
    ImportSubtitles,
}

pub struct TitlePreset { pub name: &'static str, pub title: Title, /// Vertical offset as a fraction of the project height.
    pub y: f32 }

pub fn title_presets() -> Vec<TitlePreset> {
    let mut simple = Title::new(crate::i18n::t("Titre", "Title"));
    simple.font = "Segoe UI".into();
    let mut outline = Title::new(crate::i18n::t("Titre", "Title"));
    outline.outline = 6.0;
    outline.font = "Impact".into();
    let mut shadow = Title::new(crate::i18n::t("Titre", "Title"));
    shadow.shadow = true;
    let mut lower = Title::new(crate::i18n::t("Prénom Nom\nFonction", "First Last\nJob title"));
    lower.size = 48.0;
    lower.background = [20, 22, 26, 200];
    lower.font = "Segoe UI".into();
    let mut sub = Title::new(crate::i18n::t("Sous-titre", "Subtitle"));
    sub.size = 44.0;
    sub.background = [0, 0, 0, 150];
    let mut big = Title::new(crate::i18n::t("GRAND TITRE", "BIG TITLE"));
    big.size = 150.0;
    big.font = "Impact".into();
    big.color = [120, 214, 255, 255];
    big.outline = 4.0;
    let mut quote = Title::new(crate::i18n::t("« Une belle citation »\n— Auteur", "« A fine quote »\n— Author"));
    quote.font = "Times New Roman".into();
    quote.italic = true;
    quote.size = 64.0;
    quote.align = TextAlign::Right;
    quote.shadow = true;
    let mut bubble = Title::new(crate::i18n::t("Ajoute un titre, un fondu et prépare l’export.", "Adds a title, a fade and gets the export ready."));
    bubble.font = "Segoe UI".into();
    bubble.size = 40.0;
    bubble.color = [235, 245, 255, 255];
    bubble.background = [10, 18, 40, 225];
    bubble.border = [96, 205, 255, 255];
    bubble.border_width = 3.0;
    bubble.radius = 26.0;
    bubble.align = TextAlign::Left;
    bubble.label = crate::i18n::t("VOUS", "YOU").into();
    bubble.bold = false;
    bubble.anim = Some(crate::model::TextAnim { kind: crate::model::AnimKind::Typewriter, start: 0.2, duration: 1.4, cursor: true, at: None });
    let mut steps = Title::new(crate::i18n::t("Étape un\nÉtape deux\nÉtape trois", "Step one\nStep two\nStep three"));
    steps.font = "Segoe UI".into();
    steps.size = 40.0;
    steps.color = [235, 245, 255, 255];
    steps.background = [10, 18, 40, 225];
    steps.border = [60, 215, 140, 255];
    steps.border_width = 3.0;
    steps.radius = 26.0;
    steps.align = TextAlign::Left;
    steps.label = crate::i18n::t("IA", "AI").into();
    steps.label_color = [60, 215, 140, 255];
    steps.bullets = true;
    steps.anim = Some(crate::model::TextAnim { kind: crate::model::AnimKind::Lines, start: 0.2, duration: 0.35, cursor: false, at: None });
    vec![
        TitlePreset { name: "Titre simple", title: simple, y: 0.0 },
        TitlePreset { name: "Titre avec contour", title: outline, y: 0.0 },
        TitlePreset { name: "Titre ombré", title: shadow, y: 0.0 },
        TitlePreset { name: "Bas de page", title: lower, y: 0.30 },
        TitlePreset { name: "Sous-titre", title: sub, y: 0.40 },
        TitlePreset { name: "Grand titre", title: big, y: 0.0 },
        TitlePreset { name: "Citation", title: quote, y: 0.0 },
        TitlePreset { name: "Bulle de message", title: bubble, y: 0.25 },
        TitlePreset { name: "Liste cochée", title: steps, y: 0.25 },
    ]
}

#[derive(Default)]
pub struct Library {
    pub tab: Tab,
    /// Title preset used by the last title drag (DragPayload::Title has no data).
    pub title_preset: usize,
    pub transition: Option<TransitionKind>,
    pub thumbs: TransThumbs,
    /// Media bin filter: words typed in the search box, and media kind (None = all kinds).
    pub search: String,
    pub kind: Option<MediaType>,
}

/// Lowercase without accents, for forgiving searches ("video" finds "Vidéo").
fn fold(s: &str) -> String {
    s.chars().flat_map(char::to_lowercase).map(|c| match c {
        'à' | 'â' | 'ä' | 'á' | 'ã' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'î' | 'ï' | 'í' | 'ì' => 'i',
        'ô' | 'ö' | 'ó' | 'ò' | 'õ' => 'o',
        'ù' | 'û' | 'ü' | 'ú' => 'u',
        'ç' => 'c',
        'ÿ' => 'y',
        'ñ' => 'n',
        c => c,
    }).collect()
}

/// Does media `m` pass the bin filter? Every word of `query` must appear in its name.
pub fn media_matches(m: &Media, query: &str, kind: Option<MediaType>) -> bool {
    if kind.is_some_and(|k| k != m.kind) { return false; }
    let name = fold(&m.name);
    fold(query).split_whitespace().all(|w| name.contains(w))
}

pub struct Ctx<'a> {
    pub project: &'a Project,
    pub thumbs: &'a HashMap<u64, TextureHandle>,
    pub importing: usize,
    pub selected_clip: bool,
    pub recording: bool,
    /// Imported media go straight into the montage.
    pub auto_add: bool,
}

pub fn show(ui: &mut Ui, lib: &mut Library, c: Ctx) -> Vec<Action> {
    let mut out = vec![];
    tab_strip(ui, lib);
    ui.add_space(theme::S2);
    // The import row and the search stay in place while the media list scrolls.
    if lib.tab == Tab::Medias { media_toolbar(ui, lib, &c, &mut out); }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        match lib.tab {
            Tab::Medias => medias(ui, lib, &c, &mut out),
            Tab::Transitions => transitions(ui, lib, &c, &mut out),
            Tab::Effets => effects(ui, &c, &mut out),
            Tab::Titres => titles(ui, lib, &mut out),
            Tab::Annotations => shapes(ui, &mut out),
        }
    });
    out
}

fn tab_strip(ui: &mut Ui, lib: &mut Library) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 46.0), Sense::hover());
    let cw = w / Tab::ALL.len() as f32;
    let cur = Tab::ALL.iter().position(|t| *t == lib.tab).unwrap_or(0);
    let ux = ui.ctx().animate_value_with_time(Id::new("lib_tab_x"), rect.left() + cur as f32 * cw, 0.18);
    ui.painter().line_segment([pos2(rect.left(), rect.bottom() - 0.5), pos2(rect.right(), rect.bottom() - 0.5)], Stroke::new(1.0, theme::BORDER));
    ui.painter().rect_filled(Rect::from_min_size(pos2(ux + 10.0, rect.bottom() - 2.5), vec2(cw - 20.0, 2.5)), CornerRadius::same(2), theme::ACCENT);
    for (i, t) in Tab::ALL.into_iter().enumerate() {
        let r = Rect::from_min_size(pos2(rect.left() + i as f32 * cw, rect.top()), vec2(cw, rect.height() - 3.0));
        let resp = ui.interact(r, Id::new(("lib_tab", i)), Sense::click()).on_hover_text(t.label());
        if resp.clicked() { lib.tab = t; }
        let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.12);
        let on = t == lib.tab;
        let col = if on { theme::ACCENT_HI } else { theme::TEXT_DIM.lerp_to_gamma(Color32::WHITE, h) };
        ui.painter().text(r.center() - vec2(0.0, 7.0), Align2::CENTER_CENTER, t.icon(), theme::icon_font(16.0), col);
        let label = if t == Tab::Annotations { crate::i18n::t("Formes", "Shapes") } else { t.label() };
        ui.painter().text(r.center() + vec2(0.0, 12.0), Align2::CENTER_CENTER, label, FontId::proportional(10.5), if on { theme::TEXT } else { col });
    }
}

fn header(ui: &mut Ui, title: &str, hint: &str) {
    ui.label(egui::RichText::new(title).font(theme::semibold(15.0)).color(theme::TEXT));
    ui.label(egui::RichText::new(hint).small().color(theme::TEXT_DIM));
    ui.add_space(theme::S1);
}

/// Grid of cards; `paint` draws each card's thumbnail. Returns per-card responses.
fn card_grid<T: Copy>(ui: &mut Ui, id: &str, items: &[T], thumb_h: f32, label: impl Fn(T) -> String, mut paint: impl FnMut(&Ui, Rect, T, f32), selected: impl Fn(T) -> bool) -> Vec<egui::Response> {
    let cols = if ui.available_width() > 330.0 { 3 } else { 2 };
    let gap = theme::S2;
    let cw = ((ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32).floor();
    let mut out = vec![];
    for row in items.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for &it in row {
                let (rect, r) = ui.allocate_exact_size(vec2(cw, thumb_h + 30.0), Sense::click_and_drag());
                let r = r.on_hover_cursor(egui::CursorIcon::Grab);
                let h = ui.ctx().animate_bool_with_time(r.id.with(id), r.hovered(), 0.14);
                let sel = selected(it);
                let lift = h * 1.5;
                let rect = rect.translate(vec2(0.0, -lift));
                ui.painter().rect(rect, CornerRadius::same(theme::R_MD), theme::BG2.lerp_to_gamma(theme::BG3, h),
                    Stroke::new(if sel { 1.5 } else { 1.0 }, if sel { theme::ACCENT } else { theme::BORDER.lerp_to_gamma(theme::TEXT_FAINT, h) }), StrokeKind::Inside);
                let th = Rect::from_min_size(rect.min + vec2(5.0, 5.0), vec2(cw - 10.0, thumb_h));
                paint(ui, th, it, h);
                let font = FontId::proportional(11.5);
                let text = fit_text(ui.painter(), &label(it), &font, cw - 10.0);
                ui.painter().text(pos2(rect.center().x, th.bottom() + 13.0), Align2::CENTER_CENTER, text, font, if sel { theme::ACCENT_HI } else { theme::TEXT });
                out.push(r);
            }
        });
        ui.add_space(gap - ui.spacing().item_spacing.y);
    }
    out
}

/// `s` shortened with an ellipsis so that it fits `max_w` points in `font` (measured, not guessed).
fn fit_text(p: &egui::Painter, s: &str, font: &FontId, max_w: f32) -> String {
    let width = |t: &str| p.layout_no_wrap(t.to_string(), font.clone(), Color32::WHITE).size().x;
    if width(s) <= max_w { return s.to_string(); }
    let chars: Vec<char> = s.chars().collect();
    for n in (1..chars.len()).rev() {
        let t = format!("{}…", chars[..n].iter().collect::<String>().trim_end());
        if width(&t) <= max_w { return t; }
    }
    "…".into()
}

fn truncate(s: &str, w: f32) -> String {
    let max = (w / 6.2) as usize;
    if s.chars().count() <= max { s.to_string() } else { format!("{}…", s.chars().take(max.saturating_sub(1)).collect::<String>()) }
}

/* ---------------- Médias ---------------- */

/// Search and kind filter appear once the bin holds this many media (or while a filter is on).
const FILTER_FROM: usize = 2;

fn filter_shown(lib: &Library, c: &Ctx) -> bool {
    c.project.media.len() >= FILTER_FROM || !lib.search.trim().is_empty() || lib.kind.is_some()
}

fn media_toolbar(ui: &mut Ui, lib: &mut Library, c: &Ctx, out: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        if theme::button(ui, Some(icon::IMPORT), crate::i18n::t("Importer", "Import"), true, true).on_hover_text(crate::i18n::t("Importer des vidéos, sons ou images (Ctrl+I)", "Import videos, sounds or images (Ctrl+I)")).clicked() { out.push(Action::Import); }
        let rec = theme::icon_button_ex(ui, icon::RECORD, if c.recording { crate::i18n::t("Enregistrement en cours", "Recording") } else { crate::i18n::t("Enregistrer l’écran", "Record the screen") }, 30.0, c.recording, true);
        if rec.clicked() { out.push(Action::Record); }
    });
    let mut auto = c.auto_add;
    if ui.checkbox(&mut auto, egui::RichText::new(crate::i18n::t("Ajouter au montage à l’import", "Add to the edit on import")).small()).on_hover_text(crate::i18n::t("Chaque fichier importé est placé à la fin du montage, dans l’ordre choisi", "Each imported file goes at the end of the edit, in the order chosen")).changed() { out.push(Action::ToggleAutoAdd); }
    if c.importing > 0 {
        ui.horizontal(|ui| { ui.add(egui::Spinner::new().size(12.0).color(theme::ACCENT)); ui.label(egui::RichText::new(crate::i18n::t("Import en cours…", "Importing…")).small().color(theme::TEXT_DIM)); });
    }
    if filter_shown(lib, c) {
        ui.add_space(theme::S1);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(icon::SEARCH).font(theme::icon_font(13.0)).color(theme::TEXT_DIM));
            let clear_w = if lib.search.is_empty() { 0.0 } else { 26.0 };
            ui.add(egui::TextEdit::singleline(&mut lib.search).hint_text(crate::i18n::t("Rechercher un média", "Search for a media")).desired_width((ui.available_width() - clear_w).max(40.0)));
            if !lib.search.is_empty() && theme::icon_button_ex(ui, icon::CLOSE, crate::i18n::t("Effacer la recherche", "Clear the search"), 22.0, false, true).clicked() { lib.search.clear(); }
        });
        ui.add_space(2.0);
        theme::segmented(ui, "media_kind", &mut lib.kind, &[(None, crate::i18n::t("Tout", "All")), (Some(MediaType::Video), crate::i18n::t("Vidéos", "Videos")), (Some(MediaType::Audio), crate::i18n::t("Sons", "Sounds")), (Some(MediaType::Image), crate::i18n::t("Images", "Pictures"))]);
    }
    ui.add_space(theme::S2);
}

fn medias(ui: &mut Ui, lib: &mut Library, c: &Ctx, out: &mut Vec<Action>) {
    if c.project.media.is_empty() {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| {
            ui.label(egui::RichText::new(icon::FOLDER).font(theme::icon_font(30.0)).color(theme::TEXT_FAINT));
            ui.add_space(6.0);
            ui.label(egui::RichText::new(crate::i18n::t("Aucun média", "No media")).color(theme::TEXT_DIM));
            ui.label(egui::RichText::new(crate::i18n::t("Glissez des fichiers ici\nou cliquez sur « Importer »", "Drag files here\nor click « Import »")).small().color(theme::TEXT_FAINT));
        });
        return;
    }
    let filtering = filter_shown(lib, c);
    let shown: Vec<&Media> = c.project.media.iter().filter(|m| !filtering || media_matches(m, &lib.search, lib.kind)).collect();
    if shown.len() < c.project.media.len() {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(if crate::i18n::english() { format!("{} of {}", shown.len(), c.project.media.len()) } else { format!("{} sur {}", shown.len(), c.project.media.len()) }).small().color(theme::TEXT_DIM));
            if ui.small_button(crate::i18n::t("Tout afficher", "Show all")).clicked() { lib.search.clear(); lib.kind = None; }
        });
        if shown.is_empty() {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| ui.label(egui::RichText::new(crate::i18n::t("Aucun média ne correspond.", "No media matches.")).color(theme::TEXT_DIM)));
            return;
        }
    }
    for m in shown {
        let w = ui.available_width();
        let (rect, r) = ui.allocate_exact_size(vec2(w, 52.0), Sense::click_and_drag());
        let h = ui.ctx().animate_bool_with_time(r.id.with("h"), r.hovered(), 0.12);
        ui.painter().rect(rect, CornerRadius::same(theme::R_MD), theme::BG2.lerp_to_gamma(theme::BG3, h), Stroke::new(1.0, theme::BORDER.lerp_to_gamma(theme::TEXT_FAINT, h)), StrokeKind::Inside);
        let th = Rect::from_min_size(rect.min + vec2(5.0, 5.0), vec2(74.0, 42.0));
        ui.painter().rect_filled(th, CornerRadius::same(theme::R_SM), theme::BG0);
        if let Some(t) = c.thumbs.get(&m.id) {
            let [tw, thh] = t.size();
            let rr = crate::preview::fit_canvas(th, tw as f32, thh as f32);
            ui.painter().image(t.id(), rr, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        } else {
            let ic = match m.kind { MediaType::Audio => icon::MUSIC, MediaType::Image => icon::PHOTO, MediaType::Video => icon::VIDEO };
            ui.painter().text(th.center(), Align2::CENTER_CENTER, ic, theme::icon_font(18.0), if m.kind == MediaType::Audio { theme::ACCENT } else { theme::TEXT_FAINT });
        }
        let kind = match m.kind { MediaType::Video => crate::i18n::t("Vidéo", "Video"), MediaType::Audio => "Audio", MediaType::Image => crate::i18n::t("Image", "Picture") };
        let info = if m.kind == MediaType::Image { format!("{kind} · {} × {}", m.width, m.height) } else { format!("{kind} · {}", fmt_dur(m.duration)) };
        let tx = th.right() + 10.0;
        ui.painter().text(pos2(tx, rect.top() + 17.0), Align2::LEFT_CENTER, truncate(&m.name, rect.right() - tx - 62.0), theme::semibold(13.0), theme::TEXT);
        ui.painter().text(pos2(tx, rect.top() + 35.0), Align2::LEFT_CENTER, info, FontId::proportional(11.5), theme::TEXT_DIM);
        // Remove button appears on hover.
        let br = Rect::from_center_size(pos2(rect.right() - 18.0, rect.center().y), vec2(24.0, 24.0));
        if h > 0.01 {
            let rb = ui.interact(br, Id::new(("media_rm", m.id)), Sense::click()).on_hover_text(crate::i18n::t("Supprimer le média", "Delete the media"));
            let bh = ui.ctx().animate_bool_with_time(rb.id, rb.hovered(), 0.1);
            ui.painter().rect_filled(br, CornerRadius::same(theme::R_SM), theme::DANGER.gamma_multiply(0.25 * bh));
            ui.painter().text(br.center(), Align2::CENTER_CENTER, icon::DELETE, theme::icon_font(13.0), theme::TEXT_DIM.lerp_to_gamma(theme::DANGER, bh).gamma_multiply(h));
            if rb.clicked() { out.push(Action::RemoveMedia(m.id)); }
            let ar = br.translate(vec2(-28.0, 0.0));
            let ra = ui.interact(ar, Id::new(("media_add", m.id)), Sense::click()).on_hover_text(crate::i18n::t("Insérer à la tête de lecture (la suite de la piste se décale)", "Insert at the playhead (the rest of the track moves along)"));
            let ah = ui.ctx().animate_bool_with_time(ra.id, ra.hovered(), 0.1);
            ui.painter().rect_filled(ar, CornerRadius::same(theme::R_SM), theme::ACCENT.gamma_multiply(0.18 + 0.3 * ah));
            ui.painter().text(ar.center(), Align2::CENTER_CENTER, icon::ADD, theme::icon_font(13.0), theme::ACCENT_HI.gamma_multiply(h));
            if ra.clicked() { out.push(Action::InsertMedia(m.id)); }
        }
        let r = r.on_hover_text(crate::i18n::t("Glissez sur une piste · double-clic : à la fin du montage · + : à la tête de lecture", "Drag onto a track · double click: at the end of the edit · +: at the playhead"));
        if r.drag_started() { out.push(Action::Drag(DragPayload::Media(m.id))); }
        if r.double_clicked() { out.push(Action::AppendMedia(m.id)); }
        ui.add_space(2.0);
    }
}

fn fmt_dur(d: f64) -> String { format!("{}:{:02}", (d / 60.0).floor() as i64, (d % 60.0).floor() as i64) }

/* ---------------- Transitions ---------------- */

/// Size the thumbnails are rendered at (drawn scaled into the cards).
const THUMB_W: usize = 192;
const THUMB_H: usize = 108;

/// Transition thumbnails, rendered by the same compositor as the preview and the export formulas:
/// one still per kind, plus the animated one under the pointer.
#[derive(Default)]
pub struct TransThumbs {
    pair: Option<(Canvas, Canvas)>,
    still: HashMap<TransitionKind, TextureHandle>,
    live: Option<(TransitionKind, u32, TextureHandle)>,
}

fn canvas_image(c: &Canvas) -> egui::ColorImage { egui::ColorImage::from_rgba_premultiplied([c.w, c.h], c.as_bytes()) }

impl TransThumbs {
    fn pair(&mut self) -> &(Canvas, Canvas) { self.pair.get_or_insert_with(|| compose::demo_pair(THUMB_W, THUMB_H)) }

    /// Still frame at 42 % of the transition.
    pub fn still(&mut self, ctx: &egui::Context, k: TransitionKind) -> egui::TextureId {
        if let Some(t) = self.still.get(&k) { return t.id(); }
        let (a, b) = self.pair();
        let img = canvas_image(&compose::xfade(k, 0.58, a, b));
        let tex = ctx.load_texture(format!("tr_{}", k.xfade()), img, egui::TextureOptions::LINEAR);
        let id = tex.id();
        self.still.insert(k, tex);
        id
    }

    /// The transition playing in a loop (`time` in seconds).
    pub fn live(&mut self, ctx: &egui::Context, k: TransitionKind, time: f64) -> egui::TextureId {
        let u = crate::model::Ease::InOut.apply(((time * 0.7) % 1.3).min(1.0));
        let p = (1.0 - u) as f32;
        let frame = (p * 2000.0) as u32;
        if let Some((kk, f, tex)) = &self.live { if *kk == k && *f == frame { return tex.id(); } }
        let (a, b) = self.pair();
        let img = canvas_image(&compose::xfade(k, p, a, b));
        match &mut self.live {
            Some((kk, f, tex)) => { tex.set(img, egui::TextureOptions::LINEAR); *kk = k; *f = frame; tex.id() }
            None => {
                let tex = ctx.load_texture("tr_live", img, egui::TextureOptions::LINEAR);
                let id = tex.id();
                self.live = Some((k, frame, tex));
                id
            }
        }
    }
}

fn transitions(ui: &mut Ui, lib: &mut Library, c: &Ctx, out: &mut Vec<Action>) {
    header(ui, "Transitions", crate::i18n::t("Glissez une transition sur la coupe entre deux clips qui se touchent. Survolez pour la voir jouer.", "Drag a transition onto the cut between two touching clips. Hover to see it play."));
    let time = ui.input(|i| i.time);
    let mut any_hover = false;
    let sel = lib.transition;
    for g in TransitionGroup::ALL {
        let kinds: Vec<TransitionKind> = TransitionKind::ALL.into_iter().filter(|k| k.group() == g).collect();
        ui.add_space(theme::S1);
        ui.label(egui::RichText::new(format!("{}  ·  {}", g.label(), kinds.len())).font(theme::semibold(12.0)).color(theme::TEXT_DIM));
        ui.add_space(2.0);
        let thumbs = &mut lib.thumbs;
        let rs = card_grid(ui, g.label(), &kinds, 52.0, |k| k.label().to_string(), |ui, r, k, h| {
            let tex = if h > 0.01 { any_hover = true; thumbs.live(ui.ctx(), k, time) } else { thumbs.still(ui.ctx(), k) };
            ui.painter().image(tex, r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            ui.painter().rect_stroke(r, CornerRadius::same(theme::R_SM), Stroke::new(1.0, theme::BORDER), StrokeKind::Inside);
        }, |k| sel == Some(k));
        for (r, k) in rs.into_iter().zip(kinds) {
            let r = r.on_hover_text(if crate::i18n::english() { format!("{} — drag onto a cut, double click to apply it to the selected clip", k.label()) } else { format!("{} — glissez sur une coupe, double-cliquez pour l’appliquer au clip sélectionné", k.label()) });
            if r.drag_started() { lib.transition = Some(k); out.push(Action::Drag(DragPayload::Transition(k))); }
            if r.clicked() { lib.transition = Some(k); }
            if r.double_clicked() { out.push(Action::ApplyTransition(k)); }
        }
    }
    if any_hover { ui.ctx().request_repaint(); }
    ui.add_space(theme::S2);
    let can = c.selected_clip && lib.transition.is_some();
    ui.horizontal_wrapped(|ui| {
        let b = theme::button(ui, Some(icon::TRANSITIONS), crate::i18n::t("Appliquer à la sélection", "Apply to the selection"), true, can)
            .on_hover_text(crate::i18n::t("Ajoute la transition choisie à la fin du clip sélectionné", "Adds the chosen transition at the end of the selected clip"))
            .on_disabled_hover_text(crate::i18n::t("Choisissez une transition et sélectionnez un clip", "Choose a transition and select a clip"));
        if b.clicked() { if let Some(k) = lib.transition { out.push(Action::ApplyTransition(k)); } }
        let b = theme::button(ui, None, crate::i18n::t("Toutes les coupes", "Every cut"), false, lib.transition.is_some())
            .on_hover_text(crate::i18n::t("Met la transition choisie sur chaque coupe des pistes vidéo non verrouillées", "Puts the chosen transition on every cut of the unlocked video tracks"))
            .on_disabled_hover_text(crate::i18n::t("Choisissez d’abord une transition", "Choose a transition first"));
        if b.clicked() { if let Some(k) = lib.transition { out.push(Action::ApplyTransitionAll(k)); } }
    });
}

/* ---------------- Effets ---------------- */

fn fx_color(c: [f32; 3], e: &Effects) -> Color32 {
    let [mut r, mut g, mut b] = c;
    // Hue rotation (approximate, in YIQ).
    if e.hue != 0.0 {
        let a = e.hue.to_radians();
        let (y, i, q) = (0.299 * r + 0.587 * g + 0.114 * b, 0.596 * r - 0.274 * g - 0.322 * b, 0.211 * r - 0.523 * g + 0.312 * b);
        let (i2, q2) = (i * a.cos() - q * a.sin(), i * a.sin() + q * a.cos());
        r = y + 0.956 * i2 + 0.621 * q2; g = y - 0.272 * i2 - 0.647 * q2; b = y - 1.106 * i2 + 1.703 * q2;
    }
    // White balance / tint gains (same as export::effect_parts).
    let (te, ti) = (e.temperature, e.tint);
    r *= 1.0 + 0.18 * te + 0.06 * ti; g *= 1.0 + 0.02 * te - 0.14 * ti; b *= 1.0 - 0.18 * te + 0.06 * ti;
    if e.gamma != 1.0 { let gm = 1.0 / e.gamma.max(0.2); r = r.max(0.0).powf(gm); g = g.max(0.0).powf(gm); b = b.max(0.0).powf(gm); }
    let l = 0.299 * r + 0.587 * g + 0.114 * b;
    let s = if e.grayscale { 0.0 } else { e.saturation };
    r = l + (r - l) * s; g = l + (g - l) * s; b = l + (b - l) * s;
    if e.sepia {
        let (r0, g0, b0) = (r, g, b);
        r = 0.393 * r0 + 0.769 * g0 + 0.189 * b0; g = 0.349 * r0 + 0.686 * g0 + 0.168 * b0; b = 0.272 * r0 + 0.534 * g0 + 0.131 * b0;
    }
    let f = |v: f32| (((v - 0.5) * e.contrast + 0.5 + e.brightness).clamp(0.0, 1.0) * 255.0) as u8;
    Color32::from_rgb(f(r), f(g), f(b))
}

/// Small landscape swatch rendered through an effect preset.
fn paint_effect(p: &egui::Painter, r: Rect, preset: EffectPreset) {
    let mut e = Effects::default();
    preset.apply(&mut e);
    let p = p.with_clip_rect(r.intersect(p.clip_rect()));
    let blur = e.blur > 0.0;
    let sky_top = fx_color([0.30, 0.55, 0.92], &e);
    let sky_bot = fx_color([0.98, 0.72, 0.52], &e);
    let n = 8;
    for i in 0..n {
        let t = i as f32 / n as f32;
        let rr = Rect::from_min_max(pos2(r.left(), r.top() + t * r.height()), pos2(r.right(), r.top() + (t + 1.0 / n as f32) * r.height() + 1.0));
        p.rect_filled(rr, CornerRadius::ZERO, sky_top.lerp_to_gamma(sky_bot, t));
    }
    let mirror = |x: f32| if e.flip_h { r.right() - (x - r.left()) } else { x };
    let sun = pos2(mirror(r.left() + r.width() * 0.72), r.top() + r.height() * 0.38);
    let sun_c = fx_color([1.0, 0.86, 0.35], &e);
    if blur { for k in 0..4 { p.circle_filled(sun, r.height() * (0.16 + k as f32 * 0.05), sun_c.gamma_multiply(0.25)); } } else { p.circle_filled(sun, r.height() * 0.16, sun_c); }
    let hill = |pts: Vec<Pos2>, col: [f32; 3]| {
        let pts: Vec<Pos2> = pts.into_iter().map(|q| pos2(mirror(q.x), q.y)).collect();
        let c = fx_color(col, &e);
        p.add(egui::Shape::convex_polygon(pts, if blur { c.gamma_multiply(0.85) } else { c }, Stroke::NONE));
    };
    let (l, t, w, h) = (r.left(), r.top(), r.width(), r.height());
    hill(vec![pos2(l, t + h), pos2(l, t + h * 0.62), pos2(l + w * 0.35, t + h * 0.48), pos2(l + w * 0.7, t + h * 0.7), pos2(l + w * 0.7, t + h)], [0.20, 0.45, 0.33]);
    hill(vec![pos2(l + w * 0.3, t + h), pos2(l + w * 0.55, t + h * 0.66), pos2(r.right(), t + h * 0.56), pos2(r.right(), t + h)], [0.14, 0.33, 0.26]);
    if e.vignette > 0.0 {
        for k in 0..6 {
            let inset = k as f32 * 2.5;
            p.rect_stroke(r.shrink(inset), CornerRadius::same(4), Stroke::new(3.0, Color32::from_black_alpha((e.vignette * 90.0 / (k as f32 + 1.0)) as u8)), StrokeKind::Inside);
        }
    }
    if preset == EffectPreset::Aucun {
        p.text(r.right_top() + vec2(-12.0, 12.0), Align2::CENTER_CENTER, icon::UNDO, theme::icon_font(12.0), Color32::WHITE);
    }
}

fn effects(ui: &mut Ui, c: &Ctx, out: &mut Vec<Action>) {
    header(ui, crate::i18n::t("Effets", "Effects"), if c.selected_clip { crate::i18n::t("Cliquez pour l’appliquer au clip sélectionné, ou glissez-le sur un clip.", "Click to apply it to the selected clip, or drag it onto a clip.") } else { crate::i18n::t("Glissez un effet sur un clip de la timeline.", "Drag an effect onto a timeline clip.") });
    let rs = card_grid(ui, "fx", &EffectPreset::ALL, 52.0, |k| k.label().to_string(), |ui, r, k, _| {
        paint_effect(ui.painter(), r, k);
    }, |_| false);
    for (r, k) in rs.iter().zip(EffectPreset::ALL) {
        if r.drag_started() { out.push(Action::Drag(DragPayload::Preset(k))); }
        if r.clicked() { out.push(Action::ApplyPreset(k)); }
    }
}

/* ---------------- Titres ---------------- */

fn paint_title(p: &egui::Painter, r: Rect, t: &Title, y: f32) {
    p.rect_filled(r, CornerRadius::same(theme::R_SM), Color32::from_rgb(52, 74, 108));
    let p = p.with_clip_rect(r.intersect(p.clip_rect()));
    let col = Color32::from_rgba_unmultiplied(t.color[0], t.color[1], t.color[2], t.color[3]);
    let text = t.content.lines().next().unwrap_or("").to_string();
    let mk = |size: f32| if t.font == "Impact" || t.size > 120.0 { theme::semibold(size) } else { FontId::proportional(size) };
    // Size relative to the project text size, shrunk to fit the card.
    let mut size = (t.size / 96.0 * 17.0).clamp(10.0, 26.0);
    let w = p.layout_no_wrap(text.clone(), mk(size), col).size().x;
    if w > r.width() - 14.0 { size *= (r.width() - 14.0) / w; }
    let font = mk(size);
    let c = pos2(r.center().x, r.center().y + y * r.height());
    let g = p.layout_no_wrap(text.clone(), font.clone(), col);
    let br = Rect::from_center_size(c, g.size() + vec2(10.0, 4.0));
    if t.background[3] > 0 {
        p.rect_filled(br, CornerRadius::same(3), Color32::from_rgba_unmultiplied(t.background[0], t.background[1], t.background[2], t.background[3]));
    }
    if t.shadow { p.text(c + vec2(2.0, 2.0), Align2::CENTER_CENTER, &text, font.clone(), Color32::from_black_alpha(170)); }
    if t.outline > 0.0 {
        let oc = Color32::from_rgba_unmultiplied(t.outline_color[0], t.outline_color[1], t.outline_color[2], 255);
        for d in [vec2(-1.0, 0.0), vec2(1.0, 0.0), vec2(0.0, -1.0), vec2(0.0, 1.0), vec2(-1.0, -1.0), vec2(1.0, 1.0), vec2(1.0, -1.0), vec2(-1.0, 1.0)] {
            p.text(c + d * 1.4, Align2::CENTER_CENTER, &text, font.clone(), oc);
        }
    }
    p.text(c, Align2::CENTER_CENTER, &text, font, col);
}

fn titles(ui: &mut Ui, lib: &mut Library, out: &mut Vec<Action>) {
    header(ui, crate::i18n::t("Titres", "Titles"), crate::i18n::t("Cliquez pour ajouter à la tête de lecture, ou glissez sur une piste vidéo.", "Click to add at the playhead, or drag onto a video track."));
    if theme::button(ui, Some(icon::IMPORT), crate::i18n::t("Importer des sous-titres…", "Import subtitles…"), false, true)
        .on_hover_text(crate::i18n::t("Fichier .srt ou .vtt : chaque réplique devient un titre sur une nouvelle piste", ".srt or .vtt file: each line becomes a title on a new track")).clicked() { out.push(Action::ImportSubtitles); }
    ui.add_space(theme::S2);
    let presets = title_presets();
    let idx: Vec<usize> = (0..presets.len()).collect();
    let rs = card_grid(ui, "ti", &idx, 52.0, |i| crate::i18n::tr(presets[i].name).to_string(), |ui, r, i, _| paint_title(ui.painter(), r, &presets[i].title, presets[i].y), |_| false);
    for (r, i) in rs.iter().zip(idx) {
        if r.drag_started() { lib.title_preset = i; out.push(Action::Drag(DragPayload::Title)); }
        if r.clicked() { out.push(Action::AddTitle(i)); }
    }
}

/* ---------------- Annotations ---------------- */

pub fn paint_shape(p: &egui::Painter, r: Rect, s: &Shape) {
    let col = Color32::from_rgba_unmultiplied(s.color[0], s.color[1], s.color[2], s.color[3]);
    let fill = Color32::from_rgba_unmultiplied(s.fill[0], s.fill[1], s.fill[2], s.fill[3]);
    let k = (r.width() / s.w.max(1.0)).min(r.height() / s.h.max(1.0));
    let sr = Rect::from_center_size(r.center(), vec2(s.w, s.h) * k);
    let st = Stroke::new((s.stroke * k).max(1.5), col);
    match s.kind {
        ShapeKind::Rectangle => { p.rect(sr, CornerRadius::same(2), fill, st, StrokeKind::Inside); }
        ShapeKind::Highlight => { p.rect_filled(sr, CornerRadius::same(3), fill); }
        ShapeKind::Ellipse => { p.add(egui::epaint::EllipseShape { center: sr.center(), radius: sr.size() / 2.0, fill, stroke: st, angle: 0.0 }); }
        ShapeKind::Arrow => {
            let (a, b) = (pos2(sr.left(), sr.center().y), pos2(sr.right(), sr.center().y));
            let head = (sr.height() * 0.5).min(sr.width() * 0.35);
            p.line_segment([a, b - vec2(head * 0.6, 0.0)], st);
            p.add(egui::Shape::convex_polygon(vec![b, b + vec2(-head, -head * 0.6), b + vec2(-head, head * 0.6)], col, Stroke::NONE));
        }
    }
}

fn shapes(ui: &mut Ui, out: &mut Vec<Action>) {
    header(ui, "Annotations", crate::i18n::t("Formes pour attirer l’attention : cliquez ou glissez sur une piste vidéo.", "Shapes to draw attention: click or drag onto a video track."));
    let rs = card_grid(ui, "sh", &ShapeKind::ALL, 52.0, |k| k.label().to_string(), |ui, r, k, _| {
        ui.painter().rect_filled(r, CornerRadius::same(theme::R_SM), Color32::from_rgb(30, 42, 62));
        // Show a fake "content" line under the highlight so it reads as a highlighter.
        if k == ShapeKind::Highlight {
            for i in 0..3 { ui.painter().rect_filled(Rect::from_min_size(r.min + vec2(10.0, 12.0 + i as f32 * 11.0), vec2(r.width() - 20.0 - i as f32 * 14.0, 4.0)), CornerRadius::same(2), Color32::from_gray(150)); }
        }
        paint_shape(ui.painter(), r.shrink(9.0), &Shape::new(k));
    }, |_| false);
    for (r, k) in rs.iter().zip(ShapeKind::ALL) {
        if r.drag_started() { out.push(Action::Drag(DragPayload::Shape(k))); }
        if r.clicked() { out.push(Action::AddShape(k)); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tab_parse() {
        assert_eq!(Tab::parse("effets"), Some(Tab::Effets));
        assert_eq!(Tab::parse("Médias"), Some(Tab::Medias));
        assert_eq!(Tab::parse("trans"), Some(Tab::Transitions));
        assert_eq!(Tab::parse(""), None);
    }
    #[test]
    fn media_search() {
        let v = Media { id: 1, name: "Vidéo Été 2024.MP4".into(), path: "x".into(), kind: MediaType::Video, duration: 1.0, width: 1, height: 1, has_audio: false };
        // Case, accents and word order do not matter; every word must match.
        for q in ["", "  ", "video", "VIDÉO", "ete video", "2024 mp4", "été"] { assert!(media_matches(&v, q, None), "{q:?}"); }
        for q in ["audio", "video 2025", "étéé"] { assert!(!media_matches(&v, q, None), "{q:?}"); }
        assert!(media_matches(&v, "video", Some(MediaType::Video)));
        assert!(!media_matches(&v, "", Some(MediaType::Audio)));
        assert_eq!(fold("Ça Œuvre À Noël"), "ca œuvre a noel");
    }
    #[test]
    fn presets_are_distinct() {
        let p = title_presets();
        assert!(p.len() >= 4);
        assert!(p.iter().any(|t| t.title.outline > 0.0) && p.iter().any(|t| t.title.shadow));
    }
}
