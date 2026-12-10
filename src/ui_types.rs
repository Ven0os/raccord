//! Types shared by the UI modules (app, timeline, preview, inspector, library, theme).
use crate::model::{EffectPreset, ShapeKind, TransitionKind};

/// What the pointer is dragging from a library panel onto the timeline / preview.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DragPayload {
    Media(u64),
    Transition(TransitionKind),
    Preset(EffectPreset),
    Shape(ShapeKind),
    Title,
}
