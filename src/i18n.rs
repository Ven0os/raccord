//! Interface language: French (the strings in the code) or English (looked up here).
use std::sync::atomic::{AtomicBool, Ordering};

static ENGLISH: AtomicBool = AtomicBool::new(false);

thread_local! { static FORCED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) }; }

pub fn english() -> bool { FORCED.with(|f| f.get()).unwrap_or_else(|| ENGLISH.load(Ordering::Relaxed)) }

/// Runs `f` in one language on this thread only (to match names in both languages).
pub fn with<R>(english: bool, f: impl FnOnce() -> R) -> R {
    let old = FORCED.with(|c| c.replace(Some(english)));
    let r = f();
    FORCED.with(|c| c.set(old));
    r
}
pub fn set_english(on: bool) { ENGLISH.store(on, Ordering::Relaxed); }

/// The French text, or its English translation when the interface is in English.
#[inline]
pub fn t(fr: &'static str, en: &'static str) -> &'static str { if english() { en } else { fr } }

/// English of a French text from a table of constants (shortcuts, presets), or the text itself.
pub fn tr(s: &str) -> &str {
    if !english() { return s; }
    TABLE.iter().find(|(f, _)| *f == s).map_or(s, |(_, e)| e)
}

/// File keeping the user's choice of language.
fn lang_file() -> std::path::PathBuf { crate::media::data_base().join("Raccord").join("langue.txt") }

/// Language of the last run (French by default); `RACCORD_LANG=en|fr` wins, for tests and screenshots.
pub fn load() {
    let pick = std::env::var("RACCORD_LANG").ok().or_else(|| std::fs::read_to_string(lang_file()).ok());
    set_english(pick.is_some_and(|s| s.trim() == "en"));
}

/// True for the error a cancelled background job ends with, in either language.
pub fn cancelled(e: &str) -> bool { e == "Annulé." || e == "Cancelled." }

/// Switches the language and remembers it.
pub fn choose(english: bool) {
    set_english(english);
    // Tests and capture runs leave the user's choice alone.
    if cfg!(test) || std::env::var_os("RACCORD_SANS_ETAT").is_some() { return; }
    let _ = std::fs::write(lang_file(), if english { "en" } else { "fr" });
}

const TABLE: &[(&str, &str)] = &[
    ("1920 × 1080 (16:9)", "1920 × 1080 (16:9)"), ("1280 × 720 (16:9)", "1280 × 720 (16:9)"), ("3840 × 2160 (4K)", "3840 × 2160 (4K)"),
    ("1080 × 1920 (vertical)", "1080 × 1920 (vertical)"), ("1080 × 1080 (carré)", "1080 × 1080 (square)"),
    ("YouTube 1080p", "YouTube 1080p"), ("MP4 · 1080p · haute qualité", "MP4 · 1080p · high quality"),
    ("TikTok · Reels · Shorts", "TikTok · Reels · Shorts"), ("MP4 · vertical 1080 × 1920 · haute qualité", "MP4 · vertical 1080 × 1920 · high quality"),
    ("Web léger", "Light web"), ("MP4 · 720p · standard", "MP4 · 720p · standard"), ("Master 4K", "4K master"),
    ("MP4 · 2160p · haute qualité", "MP4 · 2160p · high quality"), ("Brouillon", "Draft"), ("MP4 · 480p · rapide", "MP4 · 480p · fast"),
    ("GIF court", "Short GIF"), ("GIF · 480p", "GIF · 480p"), ("Podcast", "Podcast"), ("MP3 · son seul", "MP3 · sound only"),
    ("Titre simple", "Simple title"), ("Titre avec contour", "Outlined title"), ("Titre ombré", "Shadowed title"), ("Bas de page", "Lower third"),
    ("Sous-titre", "Subtitle"), ("Grand titre", "Big title"), ("Citation", "Quote"), ("Bulle de message", "Message bubble"), ("Liste cochée", "Checklist"),
    ("Ctrl+K", "Ctrl+K"), ("chercher une action par son nom et la lancer", "search for an action by its name and run it"),
    ("Espace / K / J / L", "Space / K / J / L"), ("lecture-pause / pause / lecture arrière / avant (appuyez encore : 2×, 4×, 8×)", "play-pause / pause / play backwards / forwards (press again: 2×, 4×, 8×)"),
    ("S / Maj+S", "S / Shift+S"), ("scinder le clip / scinder toutes les pistes", "split the clip / split every track"),
    ("Q / W", "Q / W"), ("couper le début / la fin du clip jusqu’à la tête de lecture et resserrer", "trim the clip's start / end up to the playhead and close the gap"),
    ("Suppr / Maj+Suppr", "Del / Shift+Del"), ("supprimer / supprimer et resserrer la piste", "delete / delete and close the gap"),
    ("Ctrl+C / Ctrl+V / Ctrl+D", "Ctrl+C / Ctrl+V / Ctrl+D"), ("copier / coller à la tête de lecture / dupliquer", "copy / paste at the playhead / duplicate"),
    ("Ctrl+R", "Ctrl+R"), ("inverser le clip (lecture à l’envers)", "reverse the clip (play backwards)"),
    ("Ctrl+L", "Ctrl+L"), ("détacher l’audio du clip vidéo sur une piste audio", "detach the video clip's audio to an audio track"),
    ("Clic droit sur un clip", "Right click on a clip"), ("menu du clip : scinder, dupliquer, détacher l’audio…", "clip menu: split, duplicate, detach the audio…"),
    ("Coin haut d’un clip", "Top corner of a clip"), ("glisser : fondu d’entrée (à gauche) ou de sortie (à droite)", "drag: fade in (left) or fade out (right)"),
    ("Image dans l’aperçu", "Picture in the preview"), ("clic : sélectionner · glisser : déplacer (Maj : sans aimant) · coin : agrandir", "click: select · drag: move (Shift: no snapping) · corner: resize"),
    ("F", "F"), ("arrêt sur image (2 s)", "freeze frame (2 s)"), ("I / O · Maj+X", "I / O · Shift+X"), ("point d’entrée / de sortie · effacer les deux", "in / out point · clear both"),
    ("Maj+I / Maj+O", "Shift+I / Shift+O"), ("aller au point d’entrée / de sortie", "go to the in / out point"),
    ("; / '", "; / '"), ("retirer entre entrée et sortie (garder le trou) / extraire (refermer)", "lift between in and out (keep the gap) / extract (close it)"),
    ("Ctrl+Alt+V", "Ctrl+Alt+V"), ("coller les attributs du clip copié : effets, cadrage, opacité, son", "paste the copied clip's attributes: effects, framing, opacity, sound"),
    ("M / Maj+M · , / .", "M / Shift+M · , / ."), ("ajouter / retirer un marqueur · marqueur précédent / suivant", "add / remove a marker · previous / next marker"),
    ("Flèche haut / bas", "Up / down arrow"), ("point de montage précédent / suivant", "previous / next edit point"),
    ("Flèches (Maj : une seconde)", "Arrows (Shift: one second)"), ("une image en arrière / en avant", "one frame back / forward"),
    ("Alt + flèches", "Alt + arrows"), ("décaler le clip sélectionné d’une image", "nudge the selected clip by one frame"),
    ("+ / - · Maj+Z", "+ / - · Shift+Z"), ("zoom de la timeline · afficher tout le montage", "timeline zoom · show the whole edit"),
    ("N", "N"), ("activer / couper le magnétisme", "snapping on / off"), ("G", "G"), ("grille de cadrage : tiers, centre, zones de sécurité", "framing grid: thirds, centre, safe areas"),
    ("Origine / Fin", "Home / End"), ("début / fin", "start / end"), ("Ctrl+Z / Ctrl+Y", "Ctrl+Z / Ctrl+Y"), ("annuler / rétablir", "undo / redo"),
    ("Ctrl+S / Ctrl+Maj+S / Ctrl+O", "Ctrl+S / Ctrl+Shift+S / Ctrl+O"), ("enregistrer / enregistrer sous / ouvrir", "save / save as / open"),
    ("Ctrl+I / Ctrl+E", "Ctrl+I / Ctrl+E"), ("importer / exporter", "import / export"), ("F1", "F1"), ("cette aide", "this help"),
    ("Ctrl+A", "Ctrl+A"), ("sélectionner tous les clips · Ctrl+clic ou rectangle : plusieurs clips", "select every clip · Ctrl+click or rectangle: several clips"),
];
