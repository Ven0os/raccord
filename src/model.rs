//! Project data model. Times are seconds (f64). Video tracks: the FIRST one is drawn on top.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum MediaType { Video, Audio, Image }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Media {
    pub id: u64,
    pub name: String,
    pub path: PathBuf,
    pub kind: MediaType,
    /// 0 for images.
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub has_audio: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Title {
    pub content: String,
    /// Outline width in project pixels (0 = none).
    #[serde(default)]
    pub outline: f32,
    #[serde(default = "black")]
    pub outline_color: [u8; 4],
    /// Soft drop shadow behind the text.
    #[serde(default)]
    pub shadow: bool,
    /// Project pixels.
    pub size: f32,
    pub color: [u8; 4],
    /// Alpha 0 = no background box.
    pub background: [u8; 4],
    /// One of `title::FONTS`.
    pub font: String,
    /// Alignment of the lines inside the text block.
    #[serde(default)]
    pub align: TextAlign,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    /// Box corners, rounded by this radius (project pixels).
    #[serde(default)]
    pub radius: f32,
    /// Box border colour (alpha 0 = none) and width in project pixels.
    #[serde(default)]
    pub border: [u8; 4],
    #[serde(default)]
    pub border_width: f32,
    /// Small heading drawn above the text inside the box, like « VOUS ».
    #[serde(default)]
    pub label: String,
    #[serde(default = "label_cyan")]
    pub label_color: [u8; 4],
    /// A green check disc before each line (lists of steps).
    #[serde(default)]
    pub bullets: bool,
    /// Text that writes itself or lines that appear one by one.
    #[serde(default)]
    pub anim: Option<TextAnim>,
    /// Soft light halo of the text colour around the letters, 0..1.
    #[serde(default)]
    pub glow: f32,
    /// Extra space between letters, project pixels.
    #[serde(default)]
    pub spacing: f32,
}

/// How the text of a title appears over time (seconds from the clip start).
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct TextAnim {
    pub kind: AnimKind,
    /// When the animation starts.
    #[serde(default)]
    pub start: f32,
    /// Typewriter: time to type the whole text. Lines: time between two lines.
    pub duration: f32,
    /// Typewriter: a blinking cursor after the last letter.
    #[serde(default)]
    pub cursor: bool,
    /// Moment drawn (set for one picture, never saved); None draws the finished text.
    #[serde(default, skip_serializing)]
    pub at: Option<f32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum AnimKind { Typewriter, Lines, Letters, Counter }

fn label_cyan() -> [u8; 4] { [96, 205, 255, 255] }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum TextAlign { Left, #[default] Center, Right }

fn black() -> [u8; 4] { [0, 0, 0, 255] }
fn one_f32() -> f32 { 1.0 }

impl Title {
    pub fn new(content: &str) -> Self {
        Title { content: content.into(), outline: 0.0, outline_color: [0, 0, 0, 255], shadow: false, size: 96.0, color: [255; 4], background: [0; 4], font: "Arial".into(),
            align: TextAlign::Center, bold: false, italic: false, radius: 0.0, border: [0; 4], border_width: 0.0, label: String::new(),
            label_color: label_cyan(), bullets: false, anim: None, glow: 0.0, spacing: 0.0 }
    }

    /// True when the picture changes during the clip.
    pub fn animated(&self) -> bool { self.anim.is_some() }

    /// This title as drawn `t` seconds after its clip starts (rounded to `fps` so pictures can be cached).
    pub fn at(&self, t: f64, fps: f64) -> Title {
        let mut c = self.clone();
        if let Some(a) = &mut c.anim { a.at = Some(((t * fps).round() / fps.max(1.0)) as f32); }
        c
    }
}

/// Transition played at the cut between a clip and the NEXT clip of the same track.
/// Stored on the left clip. It is active only when the next clip starts at this clip's end.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum TransitionKind {
    Fade, FadeBlack, FadeWhite,
    WipeLeft, WipeRight, WipeUp, WipeDown,
    SlideLeft, SlideRight, SlideUp, SlideDown,
    CircleOpen, CircleClose, ZoomIn,
    // ---- added later (serialized by name: old projects are unaffected) ----
    SmoothLeft, SmoothRight, SmoothUp, SmoothDown,
    VertOpen, VertClose, HorzOpen, HorzClose,
    WipeTL, WipeTR, WipeBL, WipeBR,
    // ---- third set (also appended only) ----
    FadeGrays, FadeFast, FadeSlow, Dissolve, Pixelize, HBlur, Radial,
    DiagTL, DiagTR, DiagBL, DiagBR,
    HLSlice, HRSlice, VUSlice, VDSlice,
    HLWind, HRWind, VUWind, VDWind,
    SqueezeH, SqueezeV,
    CoverLeft, CoverRight, CoverUp, CoverDown,
    RevealLeft, RevealRight, RevealUp, RevealDown,
}

/// Families shown as sections in the library and in the inspector list.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TransitionGroup { Fondus, Volets, Mouvements, Formes, Styles }
impl TransitionGroup {
    pub const ALL: [TransitionGroup; 5] = [Self::Fondus, Self::Volets, Self::Mouvements, Self::Formes, Self::Styles];
    pub fn label(self) -> &'static str {
        match self { Self::Fondus => "Fondus", Self::Volets => "Volets", Self::Mouvements => "Mouvements", Self::Formes => "Formes", Self::Styles => "Stylisées" }
    }
}

impl TransitionKind {
    /// Every kind, grouped by family (library order).
    pub const ALL: [TransitionKind; 55] = [
        // Fondus
        Self::Fade, Self::FadeBlack, Self::FadeWhite, Self::FadeGrays, Self::FadeFast, Self::FadeSlow, Self::Dissolve,
        // Volets
        Self::WipeLeft, Self::WipeRight, Self::WipeUp, Self::WipeDown, Self::SmoothLeft, Self::SmoothRight, Self::SmoothUp, Self::SmoothDown,
        Self::WipeTL, Self::WipeTR, Self::WipeBL, Self::WipeBR, Self::DiagTL, Self::DiagTR, Self::DiagBL, Self::DiagBR, Self::Radial,
        // Mouvements
        Self::SlideLeft, Self::SlideRight, Self::SlideUp, Self::SlideDown, Self::CoverLeft, Self::CoverRight, Self::CoverUp, Self::CoverDown,
        Self::RevealLeft, Self::RevealRight, Self::RevealUp, Self::RevealDown, Self::ZoomIn, Self::SqueezeH, Self::SqueezeV,
        // Formes
        Self::CircleOpen, Self::CircleClose, Self::VertOpen, Self::VertClose, Self::HorzOpen, Self::HorzClose,
        // Stylisées
        Self::Pixelize, Self::HBlur, Self::HLSlice, Self::HRSlice, Self::VUSlice, Self::VDSlice, Self::HLWind, Self::HRWind, Self::VUWind, Self::VDWind,
    ];
    pub fn group(self) -> TransitionGroup {
        use TransitionGroup as G;
        match self {
            Self::Fade | Self::FadeBlack | Self::FadeWhite | Self::FadeGrays | Self::FadeFast | Self::FadeSlow | Self::Dissolve => G::Fondus,
            Self::WipeLeft | Self::WipeRight | Self::WipeUp | Self::WipeDown | Self::SmoothLeft | Self::SmoothRight | Self::SmoothUp | Self::SmoothDown
            | Self::WipeTL | Self::WipeTR | Self::WipeBL | Self::WipeBR | Self::DiagTL | Self::DiagTR | Self::DiagBL | Self::DiagBR | Self::Radial => G::Volets,
            Self::SlideLeft | Self::SlideRight | Self::SlideUp | Self::SlideDown | Self::CoverLeft | Self::CoverRight | Self::CoverUp | Self::CoverDown
            | Self::RevealLeft | Self::RevealRight | Self::RevealUp | Self::RevealDown | Self::ZoomIn | Self::SqueezeH | Self::SqueezeV => G::Mouvements,
            Self::CircleOpen | Self::CircleClose | Self::VertOpen | Self::VertClose | Self::HorzOpen | Self::HorzClose => G::Formes,
            Self::Pixelize | Self::HBlur | Self::HLSlice | Self::HRSlice | Self::VUSlice | Self::VDSlice | Self::HLWind | Self::HRWind | Self::VUWind | Self::VDWind => G::Styles,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Fade => "Fondu enchaîné", Self::FadeBlack => "Fondu au noir", Self::FadeWhite => "Fondu au blanc",
            Self::FadeGrays => "Fondu par le gris", Self::FadeFast => "Fondu rapide", Self::FadeSlow => "Fondu lent", Self::Dissolve => "Dissolution",
            Self::WipeLeft => "Volet à gauche", Self::WipeRight => "Volet à droite", Self::WipeUp => "Volet en haut", Self::WipeDown => "Volet en bas",
            Self::SmoothLeft => "Volet doux à gauche", Self::SmoothRight => "Volet doux à droite", Self::SmoothUp => "Volet doux en haut", Self::SmoothDown => "Volet doux en bas",
            Self::WipeTL => "Coin haut gauche", Self::WipeTR => "Coin haut droit", Self::WipeBL => "Coin bas gauche", Self::WipeBR => "Coin bas droit",
            Self::DiagTL => "Diagonale ↖", Self::DiagTR => "Diagonale ↗", Self::DiagBL => "Diagonale ↙", Self::DiagBR => "Diagonale ↘", Self::Radial => "Horloge",
            Self::SlideLeft => "Glisser à gauche", Self::SlideRight => "Glisser à droite", Self::SlideUp => "Glisser en haut", Self::SlideDown => "Glisser en bas",
            Self::CoverLeft => "Recouvrir à gauche", Self::CoverRight => "Recouvrir à droite", Self::CoverUp => "Recouvrir en haut", Self::CoverDown => "Recouvrir en bas",
            Self::RevealLeft => "Dévoiler à gauche", Self::RevealRight => "Dévoiler à droite", Self::RevealUp => "Dévoiler en haut", Self::RevealDown => "Dévoiler en bas",
            Self::ZoomIn => "Zoom avant", Self::SqueezeH => "Écraser en ligne", Self::SqueezeV => "Écraser en colonne",
            Self::CircleOpen => "Iris ouvrant", Self::CircleClose => "Iris fermant",
            Self::VertOpen => "Ouverture verticale", Self::VertClose => "Fermeture verticale", Self::HorzOpen => "Ouverture horizontale", Self::HorzClose => "Fermeture horizontale",
            Self::Pixelize => "Pixelisation", Self::HBlur => "Flou horizontal",
            Self::HLSlice => "Lamelles à gauche", Self::HRSlice => "Lamelles à droite", Self::VUSlice => "Lamelles en haut", Self::VDSlice => "Lamelles en bas",
            Self::HLWind => "Vent à gauche", Self::HRWind => "Vent à droite", Self::VUWind => "Vent en haut", Self::VDWind => "Vent en bas",
        }
    }
    /// ffmpeg `xfade` transition name. The preview computes the same formulas (compose::xfade).
    pub fn xfade(self) -> &'static str {
        match self {
            Self::Fade => "fade", Self::FadeBlack => "fadeblack", Self::FadeWhite => "fadewhite",
            Self::WipeLeft => "wipeleft", Self::WipeRight => "wiperight", Self::WipeUp => "wipeup", Self::WipeDown => "wipedown",
            Self::SlideLeft => "slideleft", Self::SlideRight => "slideright", Self::SlideUp => "slideup", Self::SlideDown => "slidedown",
            Self::CircleOpen => "circleopen", Self::CircleClose => "circleclose", Self::ZoomIn => "zoomin",
            Self::SmoothLeft => "smoothleft", Self::SmoothRight => "smoothright", Self::SmoothUp => "smoothup", Self::SmoothDown => "smoothdown",
            Self::VertOpen => "vertopen", Self::VertClose => "vertclose", Self::HorzOpen => "horzopen", Self::HorzClose => "horzclose",
            Self::WipeTL => "wipetl", Self::WipeTR => "wipetr", Self::WipeBL => "wipebl", Self::WipeBR => "wipebr",
            Self::FadeGrays => "fadegrays", Self::FadeFast => "fadefast", Self::FadeSlow => "fadeslow", Self::Dissolve => "dissolve",
            Self::Pixelize => "pixelize", Self::HBlur => "hblur", Self::Radial => "radial",
            Self::DiagTL => "diagtl", Self::DiagTR => "diagtr", Self::DiagBL => "diagbl", Self::DiagBR => "diagbr",
            Self::HLSlice => "hlslice", Self::HRSlice => "hrslice", Self::VUSlice => "vuslice", Self::VDSlice => "vdslice",
            Self::HLWind => "hlwind", Self::HRWind => "hrwind", Self::VUWind => "vuwind", Self::VDWind => "vdwind",
            Self::SqueezeH => "squeezeh", Self::SqueezeV => "squeezev",
            Self::CoverLeft => "coverleft", Self::CoverRight => "coverright", Self::CoverUp => "coverup", Self::CoverDown => "coverdown",
            Self::RevealLeft => "revealleft", Self::RevealRight => "revealright", Self::RevealUp => "revealup", Self::RevealDown => "revealdown",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Transition { pub kind: TransitionKind, pub duration: f64 }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Ease { Linear, In, Out, #[default] InOut }
impl Ease {
    pub fn apply(self, u: f64) -> f64 {
        let u = u.clamp(0.0, 1.0);
        match self { Self::Linear => u, Self::In => u * u, Self::Out => 1.0 - (1.0 - u) * (1.0 - u), Self::InOut => u * u * (3.0 - 2.0 * u) }
    }
}

/// Per-clip picture adjustments. Neutral values = no filter.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Effects {
    /// -1..=1
    #[serde(default)] pub brightness: f32,
    /// 0..=2
    #[serde(default = "one_f32")] pub contrast: f32,
    /// 0..=3
    #[serde(default = "one_f32")] pub saturation: f32,
    /// degrees -180..=180
    #[serde(default)] pub hue: f32,
    /// Gaussian blur radius in project pixels, 0..=40
    #[serde(default)] pub blur: f32,
    #[serde(default)] pub grayscale: bool,
    #[serde(default)] pub sepia: bool,
    /// 0..=1
    #[serde(default)] pub vignette: f32,
    #[serde(default)] pub flip_h: bool,
    #[serde(default)] pub flip_v: bool,
    // ---- colour correction, added later (serde defaults: old projects unchanged) ----
    /// White balance -1 (cold) ..= 1 (warm).
    #[serde(default)] pub temperature: f32,
    /// -1 (green) ..= 1 (magenta).
    #[serde(default)] pub tint: f32,
    /// 0.2..=3 (1 = neutral).
    #[serde(default = "one_f32")] pub gamma: f32,
    /// Unsharp mask amount 0..=1.5.
    #[serde(default)] pub sharpen: f32,
    /// Cropped borders as fractions of the picture: left, top, right, bottom (each 0..=0.45).
    /// They turn transparent; the picture keeps its size and place.
    #[serde(default)] pub crop: [f32; 4],
    /// Green or blue screen: the key colour turns transparent (applied before every other effect).
    #[serde(default)] pub key: Option<ChromaKey>,
}
impl Default for Effects {
    fn default() -> Self {
        Effects { brightness: 0.0, contrast: 1.0, saturation: 1.0, hue: 0.0, blur: 0.0, grayscale: false, sepia: false, vignette: 0.0, flip_h: false, flip_v: false,
            temperature: 0.0, tint: 0.0, gamma: 1.0, sharpen: 0.0, crop: [0.0; 4], key: None }
    }
}
impl Effects {
    pub fn is_neutral(&self) -> bool { *self == Effects::default() }
    /// No look applied (colour, blur, flips...); the crop and the key do not count.
    pub fn look_neutral(&self) -> bool { Effects { crop: [0.0; 4], key: None, ..*self }.is_neutral() }
    pub fn cropped(&self) -> bool { self.crop.iter().any(|v| *v > 0.0) }
    pub fn keyed(&self) -> bool { self.key.is_some() }
}

/// Chroma key (green or blue screen). Distances are measured on the colour only (ffmpeg chromakey,
/// U and V planes), so a darker or lighter part of the screen still turns transparent.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct ChromaKey {
    /// Colour that turns transparent (sRGB).
    pub color: [u8; 3],
    /// 0.01..=0.6: how far from the key colour a pixel still turns fully transparent.
    pub similarity: f32,
    /// 0..=0.5: width of the soft edge after that distance.
    pub blend: f32,
    /// Removes the green (or blue) light reflected on the subject (ffmpeg despill).
    #[serde(default)]
    pub despill: bool,
}
impl Default for ChromaKey {
    /// Studio green, with the tolerance most screens need.
    fn default() -> Self { ChromaKey { color: [0, 177, 64], similarity: 0.15, blend: 0.08, despill: true } }
}
impl ChromaKey {
    pub const GREEN: [u8; 3] = [0, 177, 64];
    pub const BLUE: [u8; 3] = [0, 71, 187];
    /// Screen family of the key colour for despill: Some(false) green, Some(true) blue, None neither
    /// (despill only knows these two).
    pub fn screen(&self) -> Option<bool> {
        let [r, g, b] = self.color.map(|v| v as i32);
        if g > r + 30 && g > b + 30 { Some(false) } else if b > r + 30 && b > g + 30 { Some(true) } else { None }
    }
}

/// One-click looks shown in the "Effets" panel.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EffectPreset { NoirBlanc, Sepia, Vif, Delave, Chaud, Froid, Cinema, Nuit, Nettete, Vignette, Flou, Miroir, Aucun }
impl EffectPreset {
    pub const ALL: [EffectPreset; 13] = [Self::NoirBlanc, Self::Sepia, Self::Vif, Self::Delave, Self::Chaud, Self::Froid, Self::Cinema, Self::Nuit, Self::Nettete,
        Self::Vignette, Self::Flou, Self::Miroir, Self::Aucun];
    pub fn label(self) -> &'static str {
        match self { Self::NoirBlanc => "Noir et blanc", Self::Sepia => "Sépia", Self::Vif => "Couleurs vives", Self::Delave => "Délavé", Self::Chaud => "Ton chaud",
            Self::Froid => "Ton froid", Self::Cinema => "Cinéma", Self::Nuit => "Nuit américaine", Self::Nettete => "Netteté",
            Self::Vignette => "Vignettage", Self::Flou => "Flou", Self::Miroir => "Miroir", Self::Aucun => "Réinitialiser" }
    }
    pub fn apply(self, e: &mut Effects) {
        match self {
            Self::NoirBlanc => e.grayscale = true,
            Self::Sepia => e.sepia = true,
            Self::Vif => { e.saturation = 1.5; e.contrast = 1.15; }
            Self::Delave => { e.saturation = 0.6; e.contrast = 0.9; e.brightness = 0.05; }
            Self::Chaud => { e.temperature = 0.45; e.saturation = 1.1; }
            Self::Froid => { e.temperature = -0.45; e.saturation = 0.95; }
            Self::Cinema => { e.temperature = 0.2; e.tint = -0.1; e.contrast = 1.15; e.saturation = 0.9; e.vignette = 0.35; }
            Self::Nuit => { e.temperature = -0.7; e.brightness = -0.12; e.gamma = 0.85; e.saturation = 0.7; }
            Self::Nettete => e.sharpen = 0.8,
            Self::Vignette => e.vignette = 0.6,
            Self::Flou => e.blur = 8.0,
            Self::Miroir => e.flip_h = !e.flip_h,
            // Resets the look; the crop and the key have their own resets.
            Self::Aucun => *e = Effects { crop: e.crop, key: e.key, ..Effects::default() },
        }
    }
}

/// Zoom / pan over the clip: goes from (scale, x, y) of the clip to these values.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Motion { pub end_scale: f32, pub end_x: f32, pub end_y: f32, pub ease: Ease }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum ShapeKind { Rectangle, Ellipse, Arrow, Highlight }
impl ShapeKind {
    pub const ALL: [ShapeKind; 4] = [Self::Rectangle, Self::Ellipse, Self::Arrow, Self::Highlight];
    pub fn label(self) -> &'static str { match self { Self::Rectangle => "Rectangle", Self::Ellipse => "Ellipse", Self::Arrow => "Flèche", Self::Highlight => "Surbrillance" } }
}

/// Annotation clip (media_id None, title None). Drawn centered on a transparent frame, then scale/x/y/rotation/opacity apply.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shape {
    pub kind: ShapeKind,
    /// Size in project pixels.
    pub w: f32,
    pub h: f32,
    pub color: [u8; 4],
    /// Fill alpha is taken from `fill` (alpha 0 = hollow).
    pub fill: [u8; 4],
    pub stroke: f32,
}
impl Shape {
    pub fn new(kind: ShapeKind) -> Self {
        match kind {
            ShapeKind::Highlight => Shape { kind, w: 520.0, h: 140.0, color: [255, 214, 10, 255], fill: [255, 214, 10, 90], stroke: 0.0 },
            ShapeKind::Arrow => Shape { kind, w: 360.0, h: 120.0, color: [255, 69, 58, 255], fill: [0; 4], stroke: 14.0 },
            _ => Shape { kind, w: 420.0, h: 260.0, color: [255, 69, 58, 255], fill: [0; 4], stroke: 8.0 },
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Clip {
    pub id: u64,
    /// None for title clips.
    pub media_id: Option<u64>,
    pub start: f64,
    /// Source in/out. Images and titles: input = 0, out = duration.
    pub input: f64,
    pub out: f64,
    pub volume: f32,
    pub fade_in: f64,
    pub fade_out: f64,
    /// 0.25..=4
    pub speed: f64,
    /// 1 = fitted (contain) in the frame.
    pub scale: f32,
    /// Offset of the center from the frame center, project pixels.
    pub x: f32,
    pub y: f32,
    pub opacity: f32,
    pub title: Option<Title>,
    // ---- fields below are new: every one has a serde default so old projects still load ----
    #[serde(default)]
    pub shape: Option<Shape>,
    #[serde(default)]
    pub effects: Effects,
    /// Rotation in degrees, clockwise, around the clip center.
    #[serde(default)]
    pub rotation: f32,
    #[serde(default)]
    pub motion: Option<Motion>,
    #[serde(default)]
    pub transition: Option<Transition>,
    /// Audio cleanup (ffmpeg afftdn).
    #[serde(default)]
    pub denoise: bool,
    /// Plays the source backwards (video and audio media only): timeline start shows `out`, end shows `input`.
    #[serde(default)]
    pub reverse: bool,
    /// Audio level evening (ffmpeg dynaudnorm).
    #[serde(default)]
    pub normalize: bool,
    /// Low frequencies, dB (-12..12, ffmpeg `bass`).
    #[serde(default)]
    pub bass: f32,
    /// High frequencies, dB (-12..12, ffmpeg `treble`).
    #[serde(default)]
    pub treble: f32,
}

impl Default for Clip {
    fn default() -> Self {
        Clip { id: 0, media_id: None, start: 0.0, input: 0.0, out: 1.0, volume: 1.0, fade_in: 0.0, fade_out: 0.0, speed: 1.0, scale: 1.0, x: 0.0, y: 0.0, opacity: 1.0,
            title: None, shape: None, effects: Effects::default(), rotation: 0.0, motion: None, transition: None, denoise: false, reverse: false, normalize: false,
            bass: 0.0, treble: 0.0 }
    }
}

impl Clip {
    /// Animated (scale, x, y) at timeline time `t`.
    pub fn pose(&self, t: f64) -> (f32, f32, f32) {
        match self.motion {
            None => (self.scale, self.x, self.y),
            Some(m) => {
                let u = m.ease.apply(((t - self.start) / self.duration().max(1e-6)).clamp(0.0, 1.0)) as f32;
                (self.scale + (m.end_scale - self.scale) * u, self.x + (m.end_x - self.x) * u, self.y + (m.end_y - self.y) * u)
            }
        }
    }
    pub fn is_visual_still(&self) -> bool { self.title.is_some() || self.shape.is_some() }
    pub fn duration(&self) -> f64 { (self.out - self.input) / self.speed }
    pub fn end(&self) -> f64 { self.start + self.duration() }
    pub fn contains(&self, t: f64) -> bool { t >= self.start && t < self.end() }
    /// Source time shown at timeline time `t` (reversed clips run from `out` down to `input`).
    pub fn source_time(&self, t: f64) -> f64 {
        if self.reverse && !self.is_visual_still() { self.out - (t - self.start) * self.speed } else { self.input + (t - self.start) * self.speed }
    }
    pub fn fade_factor(&self, t: f64) -> f32 {
        let (a, b) = (t - self.start, self.end() - t);
        let mut f = 1.0f64;
        if self.fade_in > 0.0 { f = f.min(a / self.fade_in); }
        if self.fade_out > 0.0 { f = f.min(b / self.fade_out); }
        f.clamp(0.0, 1.0) as f32
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum TrackKind { Video, Audio }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Track {
    pub name: String,
    pub kind: TrackKind,
    /// Silences the track; picture stays.
    pub muted: bool,
    /// Video tracks only: picture hidden in preview and export.
    #[serde(default)]
    pub hidden: bool,
    /// Clips cannot be edited while locked.
    #[serde(default)]
    pub locked: bool,
    pub clips: Vec<Clip>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub media: Vec<Media>,
    pub tracks: Vec<Track>,
    pub next_id: u64,
    /// Timeline markers, seconds.
    #[serde(default)]
    pub markers: Vec<f64>,
    /// In point (key I): the export can start here instead of at 0.
    #[serde(default)]
    pub mark_in: Option<f64>,
    /// Out point (key O): the export can stop here instead of at the end.
    #[serde(default)]
    pub mark_out: Option<f64>,
}

/// A transition window found on a track. Centered on the cut: [center - half, center + half].
#[derive(Clone, Copy, Debug)]
pub struct TransitionSpan { pub track: usize, pub a: u64, pub b: u64, pub kind: TransitionKind, pub center: f64, pub half: f64 }
impl TransitionSpan {
    pub fn contains(&self, t: f64) -> bool { t >= self.center - self.half && t < self.center + self.half }
}

impl Default for Project {
    fn default() -> Self {
        let tr = |n: &str, k| Track { name: n.into(), kind: k, muted: false, hidden: false, locked: false, clips: vec![] };
        Self {
            width: 1920, height: 1080, fps: 30, media: vec![],
            tracks: vec![tr("V2", TrackKind::Video), tr("V1", TrackKind::Video), tr("A1", TrackKind::Audio), tr("A2", TrackKind::Audio)],
            next_id: 1, markers: vec![], mark_in: None, mark_out: None,
        }
    }
}

impl Project {
    /// Range (start, end) between the in and out points, when one is set and the range is not empty
    /// (a missing in point means 0, a missing out point the end of the montage).
    pub fn in_out(&self) -> Option<(f64, f64)> {
        if self.mark_in.is_none() && self.mark_out.is_none() { return None; }
        let end = self.duration();
        let a = self.mark_in.unwrap_or(0.0).clamp(0.0, end);
        let b = self.mark_out.unwrap_or(end).clamp(0.0, end);
        (b - a > 1e-3).then_some((a, b))
    }

    /// Transitions that are really active: next clip on the same track starts at this clip's end (EPS 1e-3),
    /// duration clamped to min(duration, both clip lengths). Computed on demand, never stored.
    pub fn transitions(&self) -> Vec<TransitionSpan> {
        let mut out = vec![];
        for (ti, tr) in self.tracks.iter().enumerate() {
            if tr.kind != TrackKind::Video { continue; }
            for a in &tr.clips {
                let Some(t) = a.transition else { continue };
                let Some(b) = tr.clips.iter().find(|b| b.id != a.id && (b.start - a.end()).abs() < 1e-3) else { continue };
                let d = t.duration.min(a.duration()).min(b.duration());
                if d < 0.04 { continue; }
                out.push(TransitionSpan { track: ti, a: a.id, b: b.id, kind: t.kind, center: a.end(), half: d / 2.0 });
            }
        }
        out
    }
    pub fn new_id(&mut self) -> u64 { self.next_id += 1; self.next_id }
    pub fn media(&self, id: u64) -> Option<&Media> { self.media.iter().find(|m| m.id == id) }
    pub fn duration(&self) -> f64 {
        self.tracks.iter().flat_map(|t| &t.clips).map(Clip::end).fold(0.0, f64::max)
    }
    /// Nearest start >= 0 where a clip of length `dur` fits on the track without overlap.
    pub fn free_start(&self, track: usize, want: f64, dur: f64, ignore: Option<u64>) -> f64 {
        let others: Vec<&Clip> = self.tracks[track].clips.iter().filter(|c| Some(c.id) != ignore).collect();
        let fits = |s: f64| s >= 0.0 && others.iter().all(|c| s + dur <= c.start + 1e-6 || s >= c.end() - 1e-6);
        let want = want.max(0.0);
        if fits(want) { return want; }
        others.iter()
            .flat_map(|c| [c.end(), c.start - dur])
            .filter(|&s| fits(s))
            .min_by(|a, b| (a - want).abs().total_cmp(&(b - want).abs()))
            .unwrap_or(want)
    }
    /// Split clip `id` at timeline time `t`. Returns the id of the right part.
    pub fn split(&mut self, id: u64, t: f64) -> Option<u64> {
        let new_id = self.new_id();
        for tr in &mut self.tracks {
            if let Some(i) = tr.clips.iter().position(|c| c.id == id) {
                let c = &mut tr.clips[i];
                if t <= c.start + 0.01 || t >= c.end() - 0.01 { return None; }
                let mut right = c.clone();
                let cut = c.source_time(t);
                right.id = new_id;
                right.start = t;
                right.fade_in = 0.0;
                c.fade_out = 0.0;
                c.transition = None;
                // Stills, titles and shapes keep input = 0. Motion keeps its end pose on the right part only.
                if right.title.is_some() || right.shape.is_some() || (right.input == 0.0 && right.media_id.and_then(|m| self.media.iter().find(|x| x.id == m)).is_some_and(|m| m.kind == MediaType::Image)) {
                    right.out = c.out - cut;
                    c.out = cut;
                } else if c.reverse {
                    // Left part shows out..cut, right part cut..input.
                    right.out = cut;
                    c.input = cut;
                } else {
                    right.input = cut;
                    c.out = cut;
                }
                tr.clips.insert(i + 1, right);
                return Some(new_id);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_and_free_start() {
        let mut p = Project::default();
        p.tracks[1].clips.push(Clip { id: 1, media_id: None, start: 0.0, input: 0.0, out: 4.0, volume: 1.0, fade_in: 0.0, fade_out: 0.0, speed: 1.0, scale: 1.0, x: 0.0, y: 0.0, opacity: 1.0,
            title: Some(Title { outline: 0.0, outline_color: [0, 0, 0, 255], shadow: false, content: "a".into(), size: 10.0, color: [255; 4], background: [0; 4], font: "Arial".into(), ..Title::new("") }), ..Default::default() });
        assert!(p.split(1, 1.0).is_some());
        assert_eq!(p.duration(), 4.0);
        assert_eq!(p.tracks[1].clips[1].duration(), 3.0);
        assert_eq!(p.free_start(1, 2.0, 1.0, None), 4.0);
    }
}

#[cfg(test)]
mod compat_tests {
    use super::*;
    /// The first autosave format (before transitions, effects, markers) must still load.
    #[test]
    fn old_project_loads() {
        let old = r#"{"width":1920,"height":1080,"fps":30,"next_id":20,
"media":[{"id":1,"name":"v.mp4","path":"C:/v.mp4","kind":"Video","duration":10.0,"width":1280,"height":720,"has_audio":true}],
"tracks":[{"name":"V1","kind":"Video","muted":false,"clips":[
 {"id":13,"media_id":null,"start":2.5,"input":0,"out":3,"volume":1,"fade_in":0,"fade_out":0,"speed":1,"scale":1,"x":0,"y":300,"opacity":1,
  "title":{"content":"Salut","size":96,"color":[255,255,255,255],"background":[0,0,0,140],"font":"Arial"}}]}]}"#;
        let p: Project = serde_json::from_str(old).unwrap();
        assert_eq!(p.tracks[0].clips[0].effects, Effects::default());
        assert!(p.markers.is_empty() && !p.tracks[0].hidden);
        assert!(p.transitions().is_empty());
        assert!(p.mark_in.is_none() && p.mark_out.is_none() && p.in_out().is_none());
        let c = &p.tracks[0].clips[0];
        assert!(!c.reverse && !c.normalize);
        assert_eq!((c.effects.temperature, c.effects.tint, c.effects.gamma, c.effects.sharpen), (0.0, 0.0, 1.0, 0.0));
        // A project saved before the colour fields: effects block without them.
        let e: Effects = serde_json::from_str(r#"{"brightness":0.2,"contrast":1.1}"#).unwrap();
        assert_eq!(e.gamma, 1.0);
        assert!(!Effects { brightness: 0.2, contrast: 1.1, ..Default::default() }.is_neutral() && e.brightness == 0.2);
    }

    #[test]
    fn in_out_range() {
        let mut p = Project::default();
        p.tracks[1].clips.push(Clip { id: 1, out: 10.0, ..Default::default() });
        assert_eq!(p.in_out(), None);
        p.mark_in = Some(2.0);
        assert_eq!(p.in_out(), Some((2.0, 10.0)));
        p.mark_out = Some(4.5);
        assert_eq!(p.in_out(), Some((2.0, 4.5)));
        p.mark_in = None;
        assert_eq!(p.in_out(), Some((0.0, 4.5)));
        // Out point past the end: clamped. Empty or reversed range: none.
        p.mark_out = Some(30.0);
        assert_eq!(p.in_out(), Some((0.0, 10.0)));
        p.mark_in = Some(6.0);
        p.mark_out = Some(6.0);
        assert_eq!(p.in_out(), None);
        p.mark_out = Some(3.0);
        assert_eq!(p.in_out(), None);
    }

    #[test]
    fn reverse_source_time_and_split() {
        let mut p = Project::default();
        p.media.push(Media { id: 9, name: "v".into(), path: "v".into(), kind: MediaType::Video, duration: 10.0, width: 4, height: 4, has_audio: true });
        p.tracks[1].clips = vec![Clip { id: 1, media_id: Some(9), start: 0.0, input: 2.0, out: 6.0, reverse: true, ..Default::default() }];
        let c = &p.tracks[1].clips[0];
        assert_eq!(c.source_time(0.0), 6.0);
        assert_eq!(c.source_time(1.0), 5.0);
        let r = p.split(1, 1.0).unwrap();
        let (a, b) = (&p.tracks[1].clips[0], &p.tracks[1].clips[1]);
        assert_eq!((a.input, a.out), (5.0, 6.0));
        assert_eq!((b.id, b.input, b.out, b.start), (r, 2.0, 5.0, 1.0));
        assert_eq!(b.source_time(1.0), 5.0);
    }
    #[test]
    fn transition_needs_adjacent_clip() {
        let mut p = Project::default();
        let mk = |id, start| Clip { id, start, out: 2.0, ..Default::default() };
        let mut a = mk(1, 0.0);
        a.transition = Some(Transition { kind: TransitionKind::Fade, duration: 1.0 });
        p.tracks[1].clips = vec![a.clone(), mk(2, 2.0)];
        let t = p.transitions();
        assert_eq!(t.len(), 1);
        assert!((t[0].center - 2.0).abs() < 1e-9 && (t[0].half - 0.5).abs() < 1e-9);
        p.tracks[1].clips[1].start = 3.0; // gap: transition ignored
        assert!(p.transitions().is_empty());
    }
}
