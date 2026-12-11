#![allow(deprecated)]
//! Visual theme, icon font, animated widgets.
//! Night-blue / slate palette with ONE cool accent (glacier cyan), soft bluish shadows,
//! 6/8 px radii, Segoe UI + Segoe icon font.
use eframe::egui::{
    self, Align2, Color32, Context, CornerRadius, FontFamily, FontId, Id, Margin, Pos2, Rect, Response, Sense, Shadow, Stroke, StrokeKind, TextStyle, Ui,
    Vec2, pos2, vec2,
};
#[cfg(not(target_os = "macos"))]
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/* ---------------- palette ---------------- */

pub const BG_DEEP: Color32 = Color32::from_rgb(9, 13, 21); // behind the preview
pub const BG0: Color32 = Color32::from_rgb(11, 16, 26); // deepest: preview surround, text fields
pub const BG1: Color32 = Color32::from_rgb(16, 22, 34); // panels (night blue)
pub const BG2: Color32 = Color32::from_rgb(23, 31, 47); // cards, buttons (slate)
pub const BG3: Color32 = Color32::from_rgb(32, 43, 64); // hovered
pub const BG4: Color32 = Color32::from_rgb(43, 57, 84); // pressed
pub const BORDER: Color32 = Color32::from_rgb(36, 49, 72);
pub const BORDER_HI: Color32 = Color32::from_rgb(62, 88, 126);
pub const TEXT: Color32 = Color32::from_rgb(226, 235, 247);
pub const TEXT_DIM: Color32 = Color32::from_rgb(140, 160, 190);
pub const TEXT_FAINT: Color32 = Color32::from_rgb(90, 108, 136);
pub const ACCENT: Color32 = Color32::from_rgb(86, 204, 242); // glacier cyan
pub const ACCENT_HI: Color32 = Color32::from_rgb(160, 230, 255);
pub const ACCENT_LO: Color32 = Color32::from_rgb(34, 136, 196);
/// Text and icons drawn on the accent (filled buttons).
pub const ON_ACCENT: Color32 = Color32::from_rgb(8, 24, 40);
pub const DANGER: Color32 = Color32::from_rgb(240, 96, 116);
pub const SUCCESS: Color32 = Color32::from_rgb(94, 214, 170);
/// Shadow tint: a very dark blue rather than black, so shadows stay soft on the slate panels.
const SHADOW: Color32 = Color32::from_rgb(2, 6, 16);

pub fn accent_soft(a: f32) -> Color32 { ACCENT.gamma_multiply(a) }
/// Shadow colour at opacity `a` (0..1).
pub fn shadow(a: f32) -> Color32 { Color32::from_rgba_unmultiplied(SHADOW.r(), SHADOW.g(), SHADOW.b(), (a.clamp(0.0, 1.0) * 255.0) as u8) }

/* ---------------- metrics ---------------- */

pub const R_SM: u8 = 6;
pub const R_MD: u8 = 8;
/// Spacing scale.
pub const S1: f32 = 4.0;
pub const S2: f32 = 8.0;
pub const S3: f32 = 12.0;
pub const S4: f32 = 16.0;

/* ---------------- icons (Segoe Fluent Icons / MDL2 codepoints, verified on a contact sheet) ---------------- */

/// The icon palette: a few glyphs are kept for later screens (the test checks them all).
#[cfg(not(target_os = "macos"))]
#[cfg_attr(not(test), allow(dead_code))]
pub mod icon {
    pub const PLAY: &str = "\u{E768}";
    pub const PAUSE: &str = "\u{E769}";
    pub const SKIP_BACK: &str = "\u{E892}";
    pub const SKIP_FWD: &str = "\u{E893}";
    pub const CUT: &str = "\u{E8C6}";
    pub const DELETE: &str = "\u{E74D}";
    pub const UNDO: &str = "\u{E7A7}";
    pub const REDO: &str = "\u{E7A6}";
    pub const SAVE: &str = "\u{E74E}";
    pub const OPEN: &str = "\u{E838}";
    pub const RECENT: &str = "\u{E81C}";
    pub const NEW: &str = "\u{E8A5}";
    pub const IMPORT: &str = "\u{E896}";
    pub const EXPORT: &str = "\u{E898}";
    pub const RECORD: &str = "\u{E7C8}";
    pub const STOP: &str = "\u{E71A}";
    pub const CAMERA: &str = "\u{E722}";
    pub const VIDEO: &str = "\u{E714}";
    pub const PHOTO: &str = "\u{E91B}";
    pub const MUSIC: &str = "\u{EC4F}";
    pub const MIC: &str = "\u{E720}";
    pub const ZOOM_IN: &str = "\u{E8A3}";
    pub const ZOOM_OUT: &str = "\u{E71F}";
    pub const FIT: &str = "\u{E9A6}";
    pub const EYE: &str = "\u{E7B3}";
    pub const EYE_OFF: &str = "\u{ED1A}";
    pub const LOCK: &str = "\u{E72E}";
    pub const UNLOCK: &str = "\u{E785}";
    pub const VOLUME: &str = "\u{E767}";
    pub const MUTE: &str = "\u{E74F}";
    pub const ADD: &str = "\u{E710}";
    pub const REMOVE: &str = "\u{E738}";
    pub const CLOSE: &str = "\u{E711}";
    pub const FLAG: &str = "\u{E7C1}";
    pub const TEXT: &str = "\u{E8D2}";
    pub const SHAPES: &str = "\u{F157}";
    pub const EFFECTS: &str = "\u{E790}";
    pub const TRANSITIONS: &str = "\u{E8AB}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const COPY: &str = "\u{E8C8}";
    pub const CHEVRON_DOWN: &str = "\u{E70D}";
    pub const CHEVRON_RIGHT: &str = "\u{E76C}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const CHECK: &str = "\u{E73E}";
    pub const INFO: &str = "\u{E946}";
    pub const WARNING: &str = "\u{E7BA}";
    pub const PREV_MARK: &str = "\u{E76B}";
    pub const NEXT_MARK: &str = "\u{E76C}";
    pub const SEARCH: &str = "\u{E721}";
    pub const CROP: &str = "\u{E7A8}";
    pub const EYEDROPPER: &str = "\u{EF3C}";
    pub const GRID: &str = "\u{F0E2}";
    pub const LINK: &str = "\u{E71B}";
    pub const UPDATE: &str = "\u{E895}";

    /// Every icon the UI draws with the "icons" family (checked by a test).
    pub const ALL: &[&str] = &[
        PLAY, PAUSE, SKIP_BACK, SKIP_FWD, CUT, DELETE, UNDO, REDO, SAVE, OPEN, NEW, IMPORT, EXPORT, RECORD, STOP, CAMERA, VIDEO, PHOTO, MUSIC, MIC,
        ZOOM_IN, ZOOM_OUT, FIT, EYE, EYE_OFF, LOCK, UNLOCK, VOLUME, MUTE, ADD, REMOVE, CLOSE, FLAG, TEXT, SHAPES, EFFECTS, TRANSITIONS, SETTINGS,
        COPY, CHEVRON_DOWN, CHEVRON_RIGHT, FOLDER, CHECK, INFO, WARNING, PREV_MARK, NEXT_MARK, RECENT, SEARCH, CROP, EYEDROPPER, GRID, LINK, UPDATE,
    ];
}

/// Same names as `icon`, Material Icons codepoints: the macOS build draws them with the bundled font.
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(test), allow(dead_code))]
pub mod icon_mac {
    pub const PLAY: &str = "\u{E037}";
    pub const PAUSE: &str = "\u{E034}";
    pub const SKIP_BACK: &str = "\u{E045}";
    pub const SKIP_FWD: &str = "\u{E044}";
    pub const CUT: &str = "\u{E14E}";
    pub const DELETE: &str = "\u{E92E}";
    pub const UNDO: &str = "\u{E166}";
    pub const REDO: &str = "\u{E15A}";
    pub const SAVE: &str = "\u{E161}";
    pub const OPEN: &str = "\u{E2C8}";
    pub const RECENT: &str = "\u{E889}";
    pub const NEW: &str = "\u{E89C}";
    pub const IMPORT: &str = "\u{E2C4}";
    pub const EXPORT: &str = "\u{E2C6}";
    pub const RECORD: &str = "\u{E061}";
    pub const STOP: &str = "\u{E047}";
    pub const CAMERA: &str = "\u{E412}";
    pub const VIDEO: &str = "\u{E02C}";
    pub const PHOTO: &str = "\u{E3F4}";
    pub const MUSIC: &str = "\u{E405}";
    pub const MIC: &str = "\u{E029}";
    pub const ZOOM_IN: &str = "\u{E8FF}";
    pub const ZOOM_OUT: &str = "\u{E900}";
    pub const FIT: &str = "\u{EA10}";
    pub const EYE: &str = "\u{E8F4}";
    pub const EYE_OFF: &str = "\u{E8F5}";
    pub const LOCK: &str = "\u{E897}";
    pub const UNLOCK: &str = "\u{E898}";
    pub const VOLUME: &str = "\u{E050}";
    pub const MUTE: &str = "\u{E04F}";
    pub const ADD: &str = "\u{E145}";
    pub const REMOVE: &str = "\u{E15B}";
    pub const CLOSE: &str = "\u{E5CD}";
    pub const FLAG: &str = "\u{E153}";
    pub const TEXT: &str = "\u{E264}";
    pub const SHAPES: &str = "\u{E574}";
    pub const EFFECTS: &str = "\u{E65F}";
    pub const TRANSITIONS: &str = "\u{E915}";
    pub const SETTINGS: &str = "\u{E8B8}";
    pub const COPY: &str = "\u{E14D}";
    pub const CHEVRON_DOWN: &str = "\u{E5CF}";
    pub const CHEVRON_RIGHT: &str = "\u{E5CC}";
    pub const FOLDER: &str = "\u{E2C7}";
    pub const CHECK: &str = "\u{E5CA}";
    pub const INFO: &str = "\u{E88F}";
    pub const WARNING: &str = "\u{F083}";
    pub const PREV_MARK: &str = "\u{E5CB}";
    pub const NEXT_MARK: &str = "\u{E5CC}";
    pub const SEARCH: &str = "\u{E8B6}";
    pub const CROP: &str = "\u{E3BE}";
    pub const EYEDROPPER: &str = "\u{E3B8}";
    pub const GRID: &str = "\u{E3EC}";
    pub const LINK: &str = "\u{E157}";
    pub const UPDATE: &str = "\u{E8D7}";
    pub const ALL: &[&str] = &[
        PLAY, PAUSE, SKIP_BACK, SKIP_FWD, CUT, DELETE, UNDO, REDO, SAVE, OPEN, NEW, IMPORT, EXPORT, RECORD, STOP, CAMERA, VIDEO, PHOTO, MUSIC, MIC, ZOOM_IN, ZOOM_OUT, FIT, EYE, EYE_OFF, LOCK, UNLOCK, VOLUME, MUTE, ADD, REMOVE, CLOSE, FLAG, TEXT, SHAPES, EFFECTS, TRANSITIONS, SETTINGS, COPY, CHEVRON_DOWN, CHEVRON_RIGHT, FOLDER, CHECK, INFO, WARNING, PREV_MARK, NEXT_MARK, RECENT, SEARCH, CROP, EYEDROPPER, GRID, LINK, UPDATE,
    ];
}
#[cfg(target_os = "macos")]
pub use icon_mac as icon;

#[cfg_attr(target_os = "macos", allow(dead_code))]
pub const ICON_FONT_FILES: [&str; 2] = ["SegoeIcons.ttf", "segmdl2.ttf"];
/// Icon font of the macOS build (Material Icons, Apache 2.0): macOS has no Segoe icons.
#[cfg(any(target_os = "macos", test))]
pub const MAC_ICONS: &[u8] = include_bytes!("../assets/MaterialIcons-Regular.ttf");

/// UI font files tried in order: regular, semibold, symbols.
#[cfg(windows)]
const UI_FONTS: [&[&str]; 3] = [&[r"C:\Windows\Fonts\segoeui.ttf"], &[r"C:\Windows\Fonts\seguisb.ttf"], &[r"C:\Windows\Fonts\seguisym.ttf"]];
#[cfg(target_os = "macos")]
const UI_FONTS: [&[&str]; 3] = [
    &["/System/Library/Fonts/Supplemental/Arial Unicode.ttf", "/Library/Fonts/Arial Unicode.ttf", "/System/Library/Fonts/Supplemental/Arial.ttf"],
    &["/System/Library/Fonts/Supplemental/Arial Bold.ttf"],
    &["/System/Library/Fonts/Apple Symbols.ttf"],
];
#[cfg(not(any(windows, target_os = "macos")))]
const UI_FONTS: [&[&str]; 3] = [&["/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"], &["/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"], &[]];

pub fn icons_family() -> FontFamily { FontFamily::Name("icons".into()) }
pub fn icon_font(size: f32) -> FontId { FontId::new(size, icons_family()) }
pub fn semibold(size: f32) -> FontId { FontId::new(size, FontFamily::Name("semibold".into())) }

/* ---------------- setup ---------------- */

pub fn setup(ctx: &Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut load = |name: &str, files: &[&str]| -> bool {
        match files.iter().find_map(|f| std::fs::read(f).ok()) {
            Some(b) => { fonts.font_data.insert(name.into(), Arc::new(egui::FontData::from_owned(b))); true }
            None => false,
        }
    };
    let ui_ok = load("segoeui", UI_FONTS[0]);
    let sb_ok = load("segoeui_sb", UI_FONTS[1]);
    let sym_ok = load("seguisym", UI_FONTS[2]);
    #[cfg(not(target_os = "macos"))]
    let ic_ok = { let dir = Path::new(r"C:\Windows\Fonts"); ICON_FONT_FILES.iter().any(|f| load("icons", &[&dir.join(f).to_string_lossy()])) };
    #[cfg(target_os = "macos")]
    let ic_ok = { fonts.font_data.insert("icons".into(), Arc::new(egui::FontData::from_static(MAC_ICONS))); true };
    let prop = fonts.families.entry(FontFamily::Proportional).or_default();
    let mut i = 0;
    if ui_ok { prop.insert(i, "segoeui".into()); i += 1; }
    if sym_ok { prop.insert(i, "seguisym".into()); }
    let mut fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    if ic_ok { fonts.families.entry(FontFamily::Proportional).or_default().push("icons".into()); }
    if sym_ok { fonts.families.entry(FontFamily::Monospace).or_default().push("seguisym".into()); }
    let mut sb = fallback.clone();
    if sb_ok { sb.insert(0, "segoeui_sb".into()); }
    fonts.families.insert(FontFamily::Name("semibold".into()), sb);
    if ic_ok { fallback.insert(0, "icons".into()); }
    fonts.families.insert(icons_family(), fallback);
    ctx.set_fonts(fonts);

    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, style);
}

fn style(s: &mut egui::Style) {
    use TextStyle::*;
    s.text_styles = [
        (Small, FontId::proportional(11.5)),
        (Body, FontId::proportional(13.5)),
        (Button, FontId::proportional(13.5)),
        (Heading, semibold(17.0)),
        (Monospace, FontId::monospace(13.0)),
    ].into();
    s.animation_time = 0.14;
    let sp = &mut s.spacing;
    sp.item_spacing = vec2(S2, 6.0);
    sp.button_padding = vec2(10.0, 4.0);
    sp.interact_size = vec2(28.0, 26.0);
    sp.slider_width = 130.0;
    sp.slider_rail_height = 4.0;
    sp.combo_width = 120.0;
    sp.window_margin = Margin::same(14);
    sp.menu_margin = Margin::same(6);
    sp.indent = 14.0;
    sp.icon_width = 16.0;
    sp.icon_width_inner = 9.0;
    sp.tooltip_width = 320.0;
    sp.scroll.bar_width = 8.0;
    sp.scroll.floating = true;
    sp.scroll.floating_width = 3.0;
    sp.scroll.foreground_color = false;

    let v = &mut s.visuals;
    let r = CornerRadius::same(R_SM);
    v.dark_mode = true;
    v.panel_fill = BG1;
    v.window_fill = BG2;
    v.window_stroke = Stroke::new(1.0, BORDER);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(R_MD);
    v.window_shadow = Shadow { offset: [0, 10], blur: 36, spread: 2, color: shadow(0.55) };
    v.popup_shadow = Shadow { offset: [0, 6], blur: 20, spread: 0, color: shadow(0.5) };
    v.faint_bg_color = Color32::from_rgb(19, 26, 40);
    v.extreme_bg_color = BG0;
    v.text_edit_bg_color = Some(BG0);
    v.hyperlink_color = ACCENT_HI;
    v.warn_fg_color = Color32::from_rgb(255, 190, 90);
    v.error_fg_color = DANGER;
    v.selection.bg_fill = accent_soft(0.45);
    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;
    v.collapsing_header_frame = false;
    v.indent_has_left_vline = false;
    v.striped = false;
    v.interact_cursor = Some(egui::CursorIcon::PointingHand);
    v.text_cursor.stroke = Stroke::new(2.0, ACCENT);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = BG1;
    w.noninteractive.weak_bg_fill = BG1;
    w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    w.noninteractive.corner_radius = r;
    w.inactive.bg_fill = BG3; // slider rails, checkbox boxes
    w.inactive.weak_bg_fill = BG2; // buttons
    w.inactive.bg_stroke = Stroke::NONE;
    w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    w.inactive.corner_radius = r;
    w.inactive.expansion = 0.0;
    w.hovered.bg_fill = BG4;
    w.hovered.weak_bg_fill = BG3;
    w.hovered.bg_stroke = Stroke::new(1.0, BORDER_HI);
    w.hovered.fg_stroke = Stroke::new(1.5, Color32::WHITE);
    w.hovered.corner_radius = r;
    w.hovered.expansion = 0.0;
    w.active.bg_fill = ACCENT_LO; // slider handles while dragged
    w.active.weak_bg_fill = BG4;
    w.active.bg_stroke = Stroke::new(1.0, ACCENT);
    w.active.fg_stroke = Stroke::new(2.0, Color32::WHITE);
    w.active.corner_radius = r;
    w.active.expansion = 0.0;
    w.open.bg_fill = BG3;
    w.open.weak_bg_fill = BG3;
    w.open.bg_stroke = Stroke::new(1.0, ACCENT);
    w.open.fg_stroke = Stroke::new(1.0, TEXT);
    w.open.corner_radius = r;
}

/// Panel frame used by the shell (flat graphite, inner padding).
pub fn panel_frame(fill: Color32, m: i8) -> egui::Frame {
    egui::Frame::new().fill(fill).inner_margin(Margin::same(m))
}

/// Rounded card frame with a soft shadow.
pub fn card_frame() -> egui::Frame {
    egui::Frame::new().fill(BG2).corner_radius(CornerRadius::same(R_MD)).inner_margin(Margin::same(10)).stroke(Stroke::new(1.0, BORDER))
        .shadow(Shadow { offset: [0, 3], blur: 12, spread: 0, color: shadow(0.35) })
}

/* ---------------- animated widgets ---------------- */

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 { a.lerp_to_gamma(b, t.clamp(0.0, 1.0)) }

/// Hover (0..1) and press (0..1) animation values for a response.
fn anim(ui: &Ui, r: &Response) -> (f32, f32) {
    let h = ui.ctx().animate_bool_with_time(r.id.with("hov"), r.hovered() && r.enabled(), 0.12);
    let p = ui.ctx().animate_bool_with_time(r.id.with("prs"), r.is_pointer_button_down_on(), 0.08);
    (h, p)
}

/// Square icon button with animated background and a French tooltip. `on` = latched (accent).
pub fn icon_button_ex(ui: &mut Ui, ic: &str, tip: &str, size: f32, on: bool, enabled: bool) -> Response {
    let (rect, r) = ui.allocate_exact_size(vec2(size, size), if enabled { Sense::click() } else { Sense::hover() });
    let (h, p) = anim(ui, &r);
    if ui.is_rect_visible(rect) {
        let rr = rect.shrink(p * 1.5);
        // Hover: a cool tint and a hairline accent ring that fade in; press: shrink.
        let bg = if on { lerp_color(accent_soft(0.20), accent_soft(0.32), h) } else { Color32::from_rgba_unmultiplied(120, 180, 240, (h * 22.0 + p * 16.0) as u8) };
        ui.painter().rect_filled(rr, CornerRadius::same(R_SM), bg);
        if h > 0.01 && enabled {
            ui.painter().rect_stroke(rr, CornerRadius::same(R_SM), Stroke::new(1.0, accent_soft(0.28 * h)), StrokeKind::Inside);
        }
        let fg = if !enabled { TEXT_FAINT } else if on { ACCENT_HI } else { lerp_color(TEXT_DIM, ACCENT_HI, h) };
        ui.painter().text(rr.center(), Align2::CENTER_CENTER, ic, icon_font(size * 0.5), fg);
    }
    if enabled { r.on_hover_text(tip) } else { r.on_disabled_hover_text(tip) }
}
pub fn icon_button(ui: &mut Ui, ic: &str, tip: &str) -> Response { icon_button_ex(ui, ic, tip, 30.0, false, true) }

/// Width of a [`button`] (to centre a row of them).
pub fn button_width(ui: &Ui, ic: Option<&str>, label: &str, primary: bool) -> f32 {
    let font = if primary { semibold(13.5) } else { FontId::proportional(13.5) };
    ui.painter().layout_no_wrap(label.to_string(), font, Color32::WHITE).size().x + if ic.is_some() { 22.0 } else { 0.0 } + 24.0
}

/// Button with an icon and a label. `primary` = filled accent.
pub fn button(ui: &mut Ui, ic: Option<&str>, label: &str, primary: bool, enabled: bool) -> Response {
    let font = if primary { semibold(13.5) } else { FontId::proportional(13.5) };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, Color32::WHITE);
    let icon_w = if ic.is_some() { 22.0 } else { 0.0 };
    let size = vec2(galley.size().x + icon_w + 24.0, 30.0);
    let (rect, r) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    let (h, p) = anim(ui, &r);
    if ui.is_rect_visible(rect) {
        // Lifts by 1 px on hover, settles back when pressed.
        let rr = rect.shrink(p * 1.0).translate(vec2(0.0, -h * (1.0 - p)));
        if enabled && h > 0.01 {
            let glow = if primary { ACCENT.gamma_multiply(0.35 * h) } else { shadow(0.45 * h) };
            ui.painter().add(Shadow { offset: [0, 3], blur: 12, spread: 0, color: glow }.as_shape(rr, CornerRadius::same(R_SM)));
        }
        let (bg, fg, stroke) = if !enabled {
            (BG2, TEXT_FAINT, Stroke::NONE)
        } else if primary {
            (lerp_color(ACCENT, ACCENT_HI, h * 0.5), ON_ACCENT, Stroke::new(1.0, lerp_color(ACCENT_HI, Color32::WHITE, h).gamma_multiply(0.5)))
        } else {
            (lerp_color(BG2, BG3, h), lerp_color(TEXT, Color32::WHITE, h), Stroke::new(1.0, lerp_color(BORDER, BORDER_HI, h)))
        };
        ui.painter().rect(rr, CornerRadius::same(R_SM), bg, stroke, StrokeKind::Inside);
        let mut x = rr.left() + 12.0;
        if let Some(ic) = ic {
            ui.painter().text(pos2(x + 8.0, rr.center().y), Align2::CENTER_CENTER, ic, icon_font(14.0), fg);
            x += icon_w;
        }
        ui.painter().galley_with_override_text_color(pos2(x, rr.center().y - galley.size().y / 2.0), galley, fg);
    }
    r
}

/// Pill toggle (switch) with a label. Returns the response (changed() when flipped).
pub fn pill_toggle(ui: &mut Ui, on: &mut bool, label: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(13.0), TEXT);
    let size = vec2(34.0 + if label.is_empty() { 0.0 } else { 8.0 + galley.size().x }, 22.0);
    let (rect, mut r) = ui.allocate_exact_size(size, Sense::click());
    if r.clicked() { *on = !*on; r.mark_changed(); }
    let t = ui.ctx().animate_bool_with_time(r.id, *on, 0.15);
    let (h, _) = anim(ui, &r);
    if ui.is_rect_visible(rect) {
        let track = Rect::from_min_size(pos2(rect.left(), rect.center().y - 9.0), vec2(34.0, 18.0));
        ui.painter().rect_filled(track, CornerRadius::same(9), lerp_color(lerp_color(BG3, BG4, h), ACCENT, t));
        let cx = egui::lerp(track.left() + 9.0..=track.right() - 9.0, t);
        ui.painter().circle_filled(pos2(cx, track.center().y + 1.0), 7.0, shadow(0.4));
        ui.painter().circle_filled(pos2(cx, track.center().y), 6.5 + h * 0.5, lerp_color(Color32::WHITE, ACCENT_HI, (1.0 - t) * h * 0.4));
        if !label.is_empty() {
            ui.painter().galley(pos2(track.right() + 8.0, rect.center().y - galley.size().y / 2.0), galley, TEXT);
        }
    }
    r
}

/// Segmented control. Returns true when the value changed.
fn segment_widths<T>(ui: &Ui, items: &[(T, &str)]) -> Vec<f32> {
    let font = FontId::proportional(13.0);
    items.iter().map(|(_, l)| ui.painter().layout_no_wrap(l.to_string(), font.clone(), TEXT).size().x + 20.0).collect()
}

/// Width `segmented` takes for these labels.
pub fn segmented_width<T>(ui: &Ui, items: &[(T, &str)]) -> f32 { segment_widths(ui, items).iter().sum::<f32>() + 4.0 }

pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, value: &mut T, items: &[(T, &str)]) -> bool {
    let font = FontId::proportional(13.0);
    let widths = segment_widths(ui, items);
    let total: f32 = widths.iter().sum::<f32>() + 4.0;
    let (rect, _) = ui.allocate_exact_size(vec2(total, 28.0), Sense::hover());
    let id = Id::new(id);
    ui.painter().rect_filled(rect, CornerRadius::same(R_SM), BG0);
    let cur = items.iter().position(|(v, _)| v == value).unwrap_or(0);
    let mut x0s = vec![];
    let mut x = rect.left() + 2.0;
    for w in &widths { x0s.push(x); x += w; }
    // Sliding thumb.
    let tx = ui.ctx().animate_value_with_time(id.with("x"), x0s[cur], 0.15);
    let tw = ui.ctx().animate_value_with_time(id.with("w"), widths[cur], 0.15);
    let thumb = Rect::from_min_size(pos2(tx, rect.top() + 2.0), vec2(tw, rect.height() - 4.0));
    ui.painter().rect(thumb, CornerRadius::same(R_SM - 1), BG3, Stroke::new(1.0, accent_soft(0.35)), StrokeKind::Inside);
    let mut changed = false;
    for (i, (v, l)) in items.iter().enumerate() {
        let r = Rect::from_min_size(pos2(x0s[i], rect.top()), vec2(widths[i], rect.height()));
        let resp = ui.interact(r, id.with(i), Sense::click());
        if resp.clicked() && *value != *v { *value = *v; changed = true; }
        let col = if i == cur { Color32::WHITE } else if resp.hovered() { TEXT } else { TEXT_DIM };
        ui.painter().text(r.center(), Align2::CENTER_CENTER, *l, font.clone(), col);
    }
    changed
}

/// Collapsible section with an animated chevron and body. Returns the body result when open.
pub fn section<R>(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, ic: &str, title: &str, default_open: bool, body: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    let id = ui.make_persistent_id(Id::new(id));
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, default_open);
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    if r.clicked() { state.toggle(ui); }
    let open = state.openness(ui.ctx());
    let h = ui.ctx().animate_bool_with_time(r.id.with("h"), r.hovered(), 0.12);
    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(rect, CornerRadius::same(R_SM), Color32::from_rgba_unmultiplied(120, 180, 240, (h * 14.0) as u8));
        let c = pos2(rect.left() + 12.0, rect.center().y);
        // Chevron: rotate between right (closed) and down (open).
        let ang = open * std::f32::consts::FRAC_PI_2;
        let rot = |v: Vec2| pos2(c.x + v.x * ang.cos() - v.y * ang.sin(), c.y + v.x * ang.sin() + v.y * ang.cos());
        let pts = vec![rot(vec2(-2.5, -4.5)), rot(vec2(2.5, 0.0)), rot(vec2(-2.5, 4.5))];
        ui.painter().add(egui::Shape::line(pts, Stroke::new(1.6, lerp_color(TEXT_DIM, ACCENT, open))));
        ui.painter().text(pos2(rect.left() + 30.0, rect.center().y), Align2::CENTER_CENTER, ic, icon_font(14.0), lerp_color(TEXT_DIM, ACCENT_HI, open));
        ui.painter().text(pos2(rect.left() + 44.0, rect.center().y), Align2::LEFT_CENTER, title, semibold(13.5), TEXT);
    }
    state.store(ui.ctx());
    let res = state.show_body_unindented(ui, |ui| {
        ui.add_space(2.0);
        let r = egui::Frame::new().inner_margin(Margin { left: 10, right: 4, top: 0, bottom: 8 }).show(ui, body).inner;
        r
    });
    ui.add_space(2.0);
    res.map(|r| r.inner)
}

/// Selectable pill ("chip") with animated hover and selection, for presets.
pub fn chip(ui: &mut Ui, label: &str, on: bool) -> Response {
    let galley = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(12.5), TEXT);
    let (rect, r) = ui.allocate_exact_size(vec2(galley.size().x + 22.0, 26.0), Sense::click());
    let (h, p) = anim(ui, &r);
    let s = ui.ctx().animate_bool_with_time(r.id.with("on"), on, 0.15);
    if ui.is_rect_visible(rect) {
        let rr = rect.shrink(p);
        let bg = lerp_color(lerp_color(BG0, BG3, h), accent_soft(0.22), s);
        let st = lerp_color(lerp_color(BORDER, BORDER_HI, h), ACCENT, s);
        ui.painter().rect(rr, CornerRadius::same(13), bg, Stroke::new(1.0, st), StrokeKind::Inside);
        let fg = lerp_color(lerp_color(TEXT_DIM, TEXT, h), ACCENT_HI, s);
        ui.painter().galley_with_override_text_color(rr.center() - galley.size() / 2.0, galley, fg);
    }
    r
}

/// Small uppercase label used above groups.
pub fn caption(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text.to_uppercase()).size(10.5).color(TEXT_FAINT).strong());
}

/// Label column for property grids.
pub fn prop_label(ui: &mut Ui, text: &str) {
    ui.add_sized([96.0, 22.0], egui::Label::new(egui::RichText::new(text).color(TEXT_DIM)).halign(egui::Align::LEFT).selectable(false));
}

/* ---------------- toasts ---------------- */

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ToastKind { Info, Success, Error }

pub struct Toast { pub kind: ToastKind, pub text: String, born: Instant, life: Duration }

#[derive(Default)]
pub struct Toasts { pub items: Vec<Toast> }

impl Toasts {
    pub fn push(&mut self, kind: ToastKind, text: impl Into<String>) {
        let text = text.into();
        if text.is_empty() { return; }
        self.items.retain(|t| t.text != text);
        let life = Duration::from_millis(if kind == ToastKind::Error { 6500 } else { 3500 });
        self.items.push(Toast { kind, text, born: Instant::now(), life });
        if self.items.len() > 4 { self.items.remove(0); }
    }
    pub fn info(&mut self, t: impl Into<String>) { self.push(ToastKind::Info, t) }
    pub fn ok(&mut self, t: impl Into<String>) { self.push(ToastKind::Success, t) }
    pub fn error(&mut self, t: impl Into<String>) { self.push(ToastKind::Error, t) }

    /// Bottom-right stack; fades in/out. Requests repaints only while some toast is alive.
    pub fn show(&mut self, ctx: &Context, bottom_gap: f32) {
        let now = Instant::now();
        self.items.retain(|t| now.duration_since(t.born) < t.life);
        if self.items.is_empty() { return; }
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::new("toasts")));
        let screen = ctx.content_rect();
        let mut y = screen.bottom() - bottom_gap;
        let mut close = None;
        for (i, t) in self.items.iter().enumerate().rev() {
            let age = now.duration_since(t.born).as_secs_f32();
            let left = (t.life.as_secs_f32() - age).max(0.0);
            let a = (age / 0.18).min(1.0).min(left / 0.5).clamp(0.0, 1.0);
            let slide = (1.0 - (age / 0.18).min(1.0)) * 16.0;
            let galley = painter.layout(t.text.clone(), FontId::proportional(13.0), TEXT, 340.0);
            let size = vec2(galley.size().x + 56.0, galley.size().y.max(18.0) + 20.0);
            let rect = Rect::from_min_size(pos2(screen.right() - 16.0 - size.x + slide, y - size.y), size);
            let (ic, col) = match t.kind { ToastKind::Info => (icon::INFO, ACCENT), ToastKind::Success => (icon::CHECK, SUCCESS), ToastKind::Error => (icon::WARNING, DANGER) };
            painter.add(Shadow { offset: [0, 6], blur: 22, spread: 0, color: shadow(0.5 * a) }.as_shape(rect, CornerRadius::same(R_MD)));
            painter.rect(rect, CornerRadius::same(R_MD), BG3.gamma_multiply(a), Stroke::new(1.0, BORDER.gamma_multiply(a)), StrokeKind::Inside);
            painter.rect_filled(Rect::from_min_size(rect.min + vec2(0.0, 8.0), vec2(3.0, rect.height() - 16.0)), CornerRadius::same(2), col.gamma_multiply(a));
            painter.text(pos2(rect.left() + 22.0, rect.top() + 10.0 + galley.size().y.max(18.0) / 2.0), Align2::CENTER_CENTER, ic, icon_font(15.0), col.gamma_multiply(a));
            painter.galley_with_override_text_color(pos2(rect.left() + 40.0, rect.top() + 10.0), galley, TEXT.gamma_multiply(a));
            egui::Area::new(Id::new(("toast_area", i))).order(egui::Order::Tooltip).fixed_pos(rect.min).interactable(true).show(ctx, |ui| {
                let r = ui.interact(rect, Id::new(("toast", i)), Sense::click());
                if r.clicked() { close = Some(i); }
            });
            y = rect.top() - 8.0;
        }
        if let Some(i) = close { self.items.remove(i); }
        ctx.request_repaint_after(Duration::from_millis(33));
    }
}

/* ---------------- empty state & app icon ---------------- */

/// Drawn empty state for the preview area ("Glissez vos médias ici"). Returns the dashed frame
/// (buttons go under it).
pub fn empty_state(painter: &egui::Painter, rect: Rect, pulse: f32) -> Rect {
    let c = rect.center() - vec2(0.0, 52.0);
    let w = (rect.width() * 0.42).clamp(180.0, 360.0);
    let box_r = Rect::from_center_size(c, vec2(w, w * 0.52));
    // Dashed rounded frame.
    let col = lerp_color(BORDER, ACCENT, 0.25 + 0.35 * pulse);
    let pts = rounded_rect_points(box_r, 14.0);
    painter.extend(egui::Shape::dashed_line(&pts, Stroke::new(1.5, col), 8.0, 6.0));
    // Film frame icon with an arrow dropping in.
    let ic = Rect::from_center_size(box_r.center() - vec2(0.0, 14.0), vec2(56.0, 40.0));
    painter.rect_stroke(ic, CornerRadius::same(R_SM), Stroke::new(2.0, TEXT_DIM), StrokeKind::Middle);
    for i in 0..4 {
        let x = ic.left() + 8.0 + i as f32 * 13.3;
        painter.rect_filled(Rect::from_min_size(pos2(x, ic.top() + 4.0), vec2(6.0, 4.0)), CornerRadius::same(1), TEXT_DIM);
        painter.rect_filled(Rect::from_min_size(pos2(x, ic.bottom() - 8.0), vec2(6.0, 4.0)), CornerRadius::same(1), TEXT_DIM);
    }
    let ay = ic.center().y - 6.0 + pulse * 4.0;
    painter.add(egui::Shape::convex_polygon(vec![pos2(ic.center().x - 9.0, ay), pos2(ic.center().x + 9.0, ay), pos2(ic.center().x, ay + 10.0)], ACCENT, Stroke::NONE));
    painter.line_segment([pos2(ic.center().x, ay - 10.0), pos2(ic.center().x, ay)], Stroke::new(3.0, ACCENT));
    painter.text(box_r.center() + vec2(0.0, 30.0), Align2::CENTER_CENTER, "Glissez vos médias ici", semibold(17.0), TEXT);
    painter.text(box_r.center() + vec2(0.0, 52.0), Align2::CENTER_CENTER, "ou importez-les depuis la bibliothèque", FontId::proportional(12.5), TEXT_DIM);
    box_r
}

fn rounded_rect_points(r: Rect, rad: f32) -> Vec<Pos2> {
    let mut pts = vec![];
    let corners = [(r.right() - rad, r.top() + rad, -90.0f32), (r.right() - rad, r.bottom() - rad, 0.0), (r.left() + rad, r.bottom() - rad, 90.0), (r.left() + rad, r.top() + rad, 180.0)];
    for (cx, cy, a0) in corners {
        for k in 0..=6 {
            let a = (a0 + k as f32 * 15.0).to_radians();
            pts.push(pos2(cx + rad * a.cos(), cy + rad * a.sin()));
        }
    }
    pts.push(pts[0]);
    pts
}

/// Generated window icon: rounded night-blue square with a glacier-cyan play triangle cut by a diagonal slash.
pub fn app_icon(size: u32) -> egui::IconData {
    let n = size as f32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let rad = n * 0.22;
    let ss = 4; // supersampling
    for y in 0..size {
        for x in 0..size {
            let mut acc = [0f32; 4];
            for sy in 0..ss {
                for sx in 0..ss {
                    let px = x as f32 + (sx as f32 + 0.5) / ss as f32;
                    let py = y as f32 + (sy as f32 + 0.5) / ss as f32;
                    // Rounded square.
                    let m = n * 0.04;
                    let qx = (px - n / 2.0).abs() - (n / 2.0 - m - rad);
                    let qy = (py - n / 2.0).abs() - (n / 2.0 - m - rad);
                    let d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - rad;
                    if d > 0.0 { continue; }
                    let t = py / n;
                    let mut c = [24.0 - 10.0 * t, 34.0 - 12.0 * t, 56.0 - 18.0 * t];
                    // Play triangle.
                    let (u, v) = (px / n, py / n);
                    let inside = u > 0.34 && v > 0.27 + (u - 0.34) * 0.62 && v < 0.73 - (u - 0.34) * 0.62 && u < 0.72;
                    // The cut: a diagonal gap through the triangle.
                    let cut = ((u - 0.5) * 0.9 + (v - 0.5) * 0.45).abs() < 0.028;
                    if inside && !cut { c = [86.0 + 40.0 * (1.0 - t), 204.0 + 16.0 * (1.0 - t), 242.0]; }
                    acc[0] += c[0]; acc[1] += c[1]; acc[2] += c[2]; acc[3] += 255.0;
                }
            }
            let k = (ss * ss) as f32;
            let i = ((y * size + x) * 4) as usize;
            let a = acc[3] / k;
            if a > 0.0 {
                for j in 0..3 { rgba[i + j] = (acc[j] / (acc[3] / 255.0)).round() as u8; }
                rgba[i + 3] = a.round() as u8;
            }
        }
    }
    egui::IconData { rgba, width: size, height: size }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every icon of the macOS table exists in the bundled font.
    #[test]
    fn mac_icons_exist() {
        use ab_glyph::Font;
        let f = ab_glyph::FontRef::try_from_slice(MAC_ICONS).unwrap();
        assert_eq!(icon_mac::ALL.len(), icon::ALL.len());
        for s in icon_mac::ALL { for c in s.chars() { assert!(f.glyph_id(c).0 != 0, "icône Mac manquante : U+{:04X}", c as u32); } }
    }

    /// Every icon used by the UI exists in the icon font.
    #[test]
    fn icons_exist() {
        let Some(bytes) = ICON_FONT_FILES.iter().find_map(|f| std::fs::read(Path::new(r"C:\Windows\Fonts").join(f)).ok()) else { return };
        use ab_glyph::Font;
        let f = ab_glyph::FontRef::try_from_slice(&bytes).unwrap();
        for s in icon::ALL {
            for c in s.chars() { assert!(f.glyph_id(c).0 != 0, "icône manquante : U+{:04X}", c as u32); }
        }
    }

    #[test]
    fn app_icon_is_opaque_in_the_middle() {
        let i = app_icon(64);
        assert_eq!(i.rgba.len(), 64 * 64 * 4);
        assert_eq!(i.rgba[(32 * 64 + 32) * 4 + 3], 255);
        assert_eq!(i.rgba[3], 0); // rounded corner is transparent
    }

    /// Contact sheet of icon-font codepoints, to verify them visually. `cargo test contact_sheet -- --ignored`
    #[test]
    #[ignore]
    fn contact_sheet() {
        use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
        let icons = std::fs::read(r"C:\Windows\Fonts\SegoeIcons.ttf").or_else(|_| std::fs::read(r"C:\Windows\Fonts\segmdl2.ttf")).unwrap();
        let ui = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf").unwrap();
        let fi = FontRef::try_from_slice(&icons).unwrap();
        let fu = FontRef::try_from_slice(&ui).unwrap();
        let out = std::env::var("SHEET_DIR").unwrap_or_else(|_| ".".into());
        let draw = |f: &FontRef, c: char, px: f32, x0: f32, y0: f32, col: [u8; 3], img: &mut image::RgbaImage| {
            let sf = f.as_scaled(PxScale::from(px));
            let mut g = sf.scaled_glyph(c);
            let adv = sf.h_advance(g.id);
            g.position = ab_glyph::point(x0, y0 + sf.ascent());
            if let Some(o) = f.outline_glyph(g) {
                let b = o.px_bounds();
                o.draw(|x, y, v| {
                    let (px, py) = (b.min.x as i32 + x as i32, b.min.y as i32 + y as i32);
                    if px >= 0 && py >= 0 && (px as u32) < img.width() && (py as u32) < img.height() {
                        let p = img.get_pixel_mut(px as u32, py as u32);
                        for i in 0..3 { p.0[i] = (p.0[i] as f32 * (1.0 - v) + col[i] as f32 * v) as u8; }
                    }
                });
            }
            adv
        };
        // The verified table, in order.
        let cell = 64u32;
        let mut img = image::RgbaImage::from_pixel(cell * 8, cell * icon::ALL.len().div_ceil(8) as u32, image::Rgba([30, 30, 30, 255]));
        for (i, s) in icon::ALL.iter().enumerate() {
            let c = s.chars().next().unwrap();
            let (cx, cy) = ((i as u32 % 8) * cell, (i as u32 / 8) * cell);
            draw(&fi, c, 28.0, cx as f32 + 18.0, cy as f32 + 4.0, [255, 255, 255], &mut img);
            let mut x = cx as f32 + 4.0;
            for ch in format!("{:X}", c as u32).chars() { x += draw(&fu, ch, 11.0, x, cy as f32 + 46.0, [255, 140, 90], &mut img); }
        }
        img.save(format!("{out}/table.png")).unwrap();
    }
}

pub fn warn() -> Color32 { Color32::from_rgb(255, 190, 90) }
