//! Base settings read at start-up from `parametres.json`.
//!
//! The installer puts the defaults in `config/parametres.json` beside Raccord (on macOS in
//! Raccord.app/Contents/Resources/config). A copy in the data folder (%LOCALAPPDATA%\Raccord on
//! Windows) wins over it, so a user can change them without touching the install. Missing fields
//! and unreadable files fall back to the built-in values.
use crate::export::{ExportSettings, Quality};
use crate::model::Project;
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::OnceLock;

pub const FILE: &str = "parametres.json";

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Config {
    pub nouveau_projet: NewProject,
    pub export: Export,
    pub ajouter_au_montage_a_l_import: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct NewProject { pub largeur: u32, pub hauteur: u32, pub images_par_seconde: u32 }

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Export { pub qualite: String, pub volume_normalise: bool }

impl Default for Config {
    fn default() -> Self { Config { nouveau_projet: NewProject::default(), export: Export::default(), ajouter_au_montage_a_l_import: true } }
}
impl Default for NewProject {
    fn default() -> Self { NewProject { largeur: 1920, hauteur: 1080, images_par_seconde: 30 } }
}
impl Default for Export {
    fn default() -> Self { Export { qualite: "Standard".into(), volume_normalise: false } }
}

impl Config {
    /// Parses a settings file; None when it is not valid JSON of the right shape.
    pub fn parse(text: &str) -> Option<Config> { serde_json::from_str(text.trim_start_matches('\u{feff}')).ok() }

    /// An empty project in the configured format (sizes kept even and in range).
    pub fn project(&self) -> Project {
        let even = |v: u32, d: u32| if (16..=8192).contains(&v) { v & !1 } else { d };
        Project {
            width: even(self.nouveau_projet.largeur, 1920),
            height: even(self.nouveau_projet.hauteur, 1080),
            fps: if (1..=240).contains(&self.nouveau_projet.images_par_seconde) { self.nouveau_projet.images_par_seconde } else { 30 },
            ..Project::default()
        }
    }

    pub fn export_settings(&self) -> ExportSettings {
        let quality = match self.export.qualite.to_lowercase().as_str() { "rapide" => Quality::Rapide, "haute" => Quality::Haute, _ => Quality::Standard };
        ExportSettings { quality, loudness: self.export.volume_normalise, ..ExportSettings::default() }
    }
}

/// Places searched, first found wins: the user's copy, then the install defaults.
fn candidates() -> Vec<PathBuf> {
    let mut v = vec![crate::media::data_base().join("Raccord").join(FILE)];
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from)) {
        v.push(dir.join("config").join(FILE));
        v.push(dir.join("..").join("Resources").join("config").join(FILE));
    }
    v
}

/// Settings of this run (read once).
pub fn get() -> &'static Config {
    static C: OnceLock<Config> = OnceLock::new();
    C.get_or_init(|| candidates().iter().find_map(|p| std::fs::read_to_string(p).ok().and_then(|t| Config::parse(&t))).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_defaults_match_built_in() {
        let shipped = Config::parse(include_str!("../config/parametres.json")).unwrap();
        assert_eq!(shipped, Config::default());
        assert_eq!(shipped.project().width, Project::default().width);
    }

    #[test]
    fn partial_and_bad_values() {
        let c = Config::parse(r#"{ "nouveau_projet": { "largeur": 1081, "images_par_seconde": 0 }, "export": { "qualite": "haute" } }"#).unwrap();
        let p = c.project();
        assert_eq!((p.width, p.height, p.fps), (1080, 1080, 30));
        assert_eq!(c.export_settings().quality, Quality::Haute);
        assert!(c.ajouter_au_montage_a_l_import);
        assert!(Config::parse("pas du json").is_none());
    }
}
