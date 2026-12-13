//! Direct manipulation in the preview: a click on a picture selects its clip, a drag moves it (it
//! sticks to the centre lines; Maj frees it), a drag on a corner of the selection resizes it.
//! The empty preview offers the first actions as buttons.

use super::*;
use crate::preview::{drag_offset, drag_scale, layers_at, outline, pick};
use eframe::egui::Pos2;

/// A drag that started on the preview picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PreviewDrag {
    /// Position at the press, and the end of its motion (moved along).
    Move { id: u64, x: f32, y: f32, end: Option<(f32, f32)> },
    /// Scale at the press around `centre` (screen), the press `d0` points away from it.
    Scale { id: u64, centre: Pos2, d0: f32, scale: f32, end_scale: Option<f32> },
}

/// Distance (points) under which the pointer grabs a corner of the selection.
const HANDLE: f32 = 9.0;
/// Distance (points) under which a dragged picture sticks to a centre line.
const SNAP: f32 = 6.0;

impl App {
    /// Selection outline, corner handles and pointer handling over the preview picture `canvas`,
    /// drawn inside `visible`.
    pub(super) fn preview_edit(&mut self, ui: &mut egui::Ui, canvas: Rect, visible: Rect) {
        let area = canvas.intersect(visible);
        if !area.is_positive() { return; }
        let resp = ui.interact(area, Id::new("preview_edit"), egui::Sense::click_and_drag());
        let t = self.playhead;
        // Selected clip on screen: (outline, centre, editable).
        let sel = self.selected.and_then(|id| {
            let p = &self.project;
            layers_at(p, t).into_iter().find(|(_, c)| c.id == id).map(|(ti, c)| { let (q, centre) = outline(p, c, t, canvas); (q, centre, !p.tracks[ti].locked) })
        });
        let handle_at = |pos: Pos2| sel.filter(|s| s.2).and_then(|(q, _, _)| q.iter().position(|c| c.distance(pos) <= HANDLE));
        let painter = ui.painter().with_clip_rect(visible);

        if resp.drag_started() {
            let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(area.center());
            let grabbed = match (handle_at(origin), sel) {
                (Some(_), Some((_, centre, _))) => self.selected.map(|id| (id, Some(centre))),
                _ => pick(&self.project, t, canvas, origin).map(|id| (id, None)),
            };
            self.preview_drag = grabbed.and_then(|(id, corner)| {
                let (ti, ci) = find_clip(&self.project, id)?;
                let c = &self.project.tracks[ti].clips[ci];
                Some(match corner {
                    Some(centre) => PreviewDrag::Scale { id, centre, d0: origin.distance(centre), scale: c.scale, end_scale: c.motion.map(|m| m.end_scale) },
                    None => PreviewDrag::Move { id, x: c.x, y: c.y, end: c.motion.map(|m| (m.end_x, m.end_y)) },
                })
            });
            if let Some(PreviewDrag::Move { id, .. } | PreviewDrag::Scale { id, .. }) = self.preview_drag { self.selected = Some(id); }
        }
        if let (Some(d), true) = (self.preview_drag, resp.dragged()) {
            if let Some(pos) = resp.interact_pointer_pos() {
                let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
                let k = self.project.width as f32 / canvas.width().max(1.0);
                let snap = if ui.input(|i| i.modifiers.shift) { 0.0 } else { SNAP };
                let mut stuck = [false; 2];
                let changed = match d {
                    PreviewDrag::Move { id, x, y, end } => {
                        let (nx, ny, s) = drag_offset(x, y, pos - origin, k, snap);
                        stuck = s;
                        self.with_clip(id, |c| {
                            if (c.x, c.y) == (nx, ny) { return false; }
                            (c.x, c.y) = (nx, ny);
                            if let (Some(m), Some((ex, ey))) = (&mut c.motion, end) { (m.end_x, m.end_y) = (ex + nx - x, ey + ny - y); }
                            true
                        })
                    }
                    PreviewDrag::Scale { id, centre, d0, scale, end_scale } => {
                        let s = drag_scale(scale, d0, pos.distance(centre));
                        self.with_clip(id, |c| {
                            if c.scale == s { return false; }
                            c.scale = s;
                            if let (Some(m), Some(es)) = (&mut c.motion, end_scale) { m.end_scale = (es * s / scale.max(0.01)).clamp(0.01, 20.0); }
                            true
                        })
                    }
                };
                if changed { self.mark(); }
                let guide = Stroke::new(1.0, theme::ACCENT.gamma_multiply(0.8));
                if stuck[0] { painter.vline(canvas.center().x, canvas.y_range(), guide); }
                if stuck[1] { painter.hline(canvas.x_range(), canvas.center().y, guide); }
            }
        }
        if resp.drag_stopped() || (self.preview_drag.is_some() && !ui.input(|i| i.pointer.any_down())) { self.preview_drag = None; }
        if resp.clicked() {
            let at = resp.interact_pointer_pos().unwrap_or(area.center());
            self.selected = pick(&self.project, t, canvas, at);
        }

        // Selection outline (recomputed: the drag may have moved it).
        let sel = self.selected.and_then(|id| {
            let p = &self.project;
            layers_at(p, t).into_iter().find(|(_, c)| c.id == id).map(|(ti, c)| (outline(p, c, t, canvas).0, !p.tracks[ti].locked))
        });
        if let Some((q, editable)) = sel {
            let ring = vec![q[0], q[1], q[2], q[3], q[0]];
            painter.add(egui::Shape::line(ring.clone(), Stroke::new(3.0, Color32::from_black_alpha(110))));
            painter.add(egui::Shape::line(ring, Stroke::new(1.5, theme::ACCENT)));
            if editable {
                for c in q {
                    let r = Rect::from_center_size(c, vec2(8.0, 8.0));
                    painter.rect_filled(r, CornerRadius::same(2), Color32::WHITE);
                    painter.rect_stroke(r, CornerRadius::same(2), Stroke::new(1.5, theme::ACCENT), egui::StrokeKind::Middle);
                }
            }
        }
        // Pointer shape: what a press would do here.
        if let Some(pos) = resp.hover_pos() {
            let cursor = match self.preview_drag {
                Some(PreviewDrag::Move { .. }) => Some(egui::CursorIcon::Grabbing),
                Some(PreviewDrag::Scale { .. }) => Some(egui::CursorIcon::ResizeNwSe),
                None => match handle_at(pos) {
                    Some(i) => Some(if i % 2 == 0 { egui::CursorIcon::ResizeNwSe } else { egui::CursorIcon::ResizeNeSw }),
                    None => pick(&self.project, t, canvas, pos).map(|_| egui::CursorIcon::Grab),
                },
            };
            if let Some(c) = cursor { ui.ctx().set_cursor_icon(c); }
        }
    }

    /// Runs `f` on clip `id` when its track is not locked; returns what `f` returns (false otherwise).
    fn with_clip(&mut self, id: u64, f: impl FnOnce(&mut Clip) -> bool) -> bool {
        let Some((ti, ci)) = find_clip(&self.project, id) else { return false };
        if self.project.tracks[ti].locked { return false; }
        f(&mut self.project.tracks[ti].clips[ci])
    }

    /// Buttons under the empty-state frame `boxr`: import, open, record; then recent projects.
    pub(super) fn empty_actions(&mut self, ui: &mut egui::Ui, boxr: Rect, inner: Rect) {
        let buttons: [(&str, &str, bool); 3] = [(icon::IMPORT, crate::i18n::t("Importer des médias", "Import media"), true), (icon::OPEN, crate::i18n::t("Ouvrir un projet", "Open a project"), false), (icon::RECORD, crate::i18n::t("Enregistrer l’écran", "Record the screen"), false)];
        let gap = 8.0;
        let total: f32 = buttons.iter().map(|(ic, l, p)| theme::button_width(ui, Some(*ic), l, *p)).sum::<f32>() + gap * 2.0;
        let row = Rect::from_min_size(pos2(boxr.center().x - total / 2.0, boxr.bottom() + 14.0), vec2(total, 30.0));
        if !inner.contains_rect(row) { return; }
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(row).layout(egui::Layout::left_to_right(egui::Align::Center)));
        child.spacing_mut().item_spacing.x = gap;
        let mut clicked = None;
        for (i, (ic, l, p)) in buttons.iter().enumerate() {
            if theme::button(&mut child, Some(*ic), l, *p, true).clicked() { clicked = Some(i); }
        }
        match clicked {
            Some(0) => self.open_dialog(DialogKind::Import),
            Some(1) => self.open_dialog(DialogKind::Open),
            Some(2) => self.open_recorder(),
            _ => {}
        }
        let mut y = row.bottom() + 16.0;
        // Last projects, as links.
        let recents: Vec<PathBuf> = self.recents.iter().filter(|p| p.is_file()).take(3).cloned().collect();
        if !recents.is_empty() && y + 20.0 < inner.bottom() {
            let names: Vec<String> = recents.iter().map(|p| p.file_stem().map_or_else(|| p.display().to_string(), |s| s.to_string_lossy().to_string())).collect();
            let font = FontId::proportional(12.5);
            let lead = crate::i18n::t("Récents :", "Recent:");
            let widths: Vec<f32> = names.iter().map(|n| ui.painter().layout_no_wrap(n.clone(), font.clone(), theme::TEXT).size().x).collect();
            let lead_w = ui.painter().layout_no_wrap(lead.into(), font.clone(), theme::TEXT_FAINT).size().x;
            let total = lead_w + widths.iter().map(|w| w + 14.0).sum::<f32>();
            let mut x = boxr.center().x - total / 2.0;
            ui.painter().text(pos2(x, y), Align2::LEFT_CENTER, lead, font.clone(), theme::TEXT_FAINT);
            x += lead_w + 10.0;
            let mut open = None;
            for ((p, n), w) in recents.iter().zip(&names).zip(&widths) {
                let r = Rect::from_min_size(pos2(x, y - 9.0), vec2(*w, 18.0));
                let resp = ui.interact(r, Id::new(("empty_recent", p)), egui::Sense::click()).on_hover_text(p.display().to_string());
                let col = if resp.hovered() { theme::ACCENT_HI } else { theme::ACCENT };
                ui.painter().text(pos2(x, y), Align2::LEFT_CENTER, n, font.clone(), col);
                if resp.hovered() { ui.painter().hline(r.x_range(), y + 8.0, Stroke::new(1.0, col)); ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand); }
                if resp.clicked() { open = Some(p.clone()); }
                x += w + 14.0;
            }
            if let Some(p) = open { self.open_project(p); }
            y += 24.0;
        }
        if y + 14.0 < inner.bottom() {
            ui.painter().text(pos2(boxr.center().x, y), Align2::CENTER_CENTER, crate::i18n::t("Ctrl+K : chercher une action · F1 : raccourcis · Lien IA : piloter Raccord avec Claude", "Ctrl+K: search for an action · F1: shortcuts · AI link: drive Raccord with Claude"),
                FontId::proportional(12.0), theme::TEXT_FAINT);
        }
    }
}
