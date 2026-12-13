//! Updates: asks GitHub for the latest release and, on Windows, installs it in place.
//! Uses curl, which ships with Windows 10 and later and with macOS, so Raccord needs no HTTP library.
use crate::media::command;
use serde_json::Value;
#[cfg(windows)]
use std::path::PathBuf;
use std::process::Stdio;

const LATEST: &str = "https://api.github.com/repos/Ven0os/raccord/releases/latest";
#[cfg(not(windows))]
pub const PAGE: &str = "https://github.com/Ven0os/raccord/releases/latest";
#[cfg(windows)]
const ASSET: &str = "Raccord-Setup.exe";

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    /// "0.1.2", without the leading v.
    pub version: String,
    /// Download of the installer for this system, when the release has one.
    pub url: Option<String>,
}

/// "v1.2.3" or "1.2.3" as numbers; anything after the numbers (a "-beta" suffix) is ignored.
fn parse(v: &str) -> Vec<u64> {
    v.trim().trim_start_matches(['v', 'V']).split('.')
        .map(|p| p.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0))
        .collect()
}

/// True when `remote` is a later version than `local`.
pub fn newer(remote: &str, local: &str) -> bool {
    let (mut a, mut b) = (parse(remote), parse(local));
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    a > b
}

/// Reads GitHub's answer for the latest release.
fn release_from(json: &Value) -> Option<Release> {
    let tag = json["tag_name"].as_str()?;
    if json["draft"].as_bool() == Some(true) || json["prerelease"].as_bool() == Some(true) { return None; }
    #[cfg(windows)]
    let url = json["assets"].as_array().into_iter().flatten()
        .find(|a| a["name"].as_str() == Some(ASSET))
        .and_then(|a| a["browser_download_url"].as_str()).map(str::to_string);
    #[cfg(not(windows))]
    let url = None;
    Some(Release { version: tag.trim_start_matches(['v', 'V']).to_string(), url })
}

/// The latest release when it is newer than this program, None when Raccord is up to date.
pub fn check() -> Result<Option<Release>, String> {
    let out = command("curl").args(["-fsSL", "--max-time", "15", "-H", "Accept: application/vnd.github+json", "-A", "Raccord-updater", LATEST])
        .stdin(Stdio::null()).output().map_err(|e| if crate::i18n::english() { format!("Cannot check: {e}") } else { format!("Vérification impossible : {e}") })?;
    if !out.status.success() { return Err(crate::i18n::t("Vérification impossible : GitHub ne répond pas.", "Cannot check: GitHub does not answer.").into()); }
    let json: Value = serde_json::from_slice(&out.stdout).map_err(|_| crate::i18n::t("Réponse de GitHub illisible.", "Unreadable answer from GitHub.").to_string())?;
    Ok(release_from(&json).filter(|r| newer(&r.version, env!("CARGO_PKG_VERSION"))))
}

/// Downloads the installer and starts it silently. Raccord must quit right after, so the installer can
/// replace it; the installer starts the new version when it is done.
#[cfg(windows)]
pub fn install(url: &str) -> Result<(), String> {
    let file: PathBuf = std::env::temp_dir().join("Raccord-Setup.exe");
    let ok = command("curl").args(["-fsSL", "--max-time", "600", "-o"]).arg(&file).arg(url)
        .stdin(Stdio::null()).status().is_ok_and(|s| s.success());
    if !ok || !file.is_file() { return Err(crate::i18n::t("Le téléchargement de la mise à jour a échoué.", "Downloading the update failed.").into()); }
    // PowerShell waits for the installer, then starts the installed Raccord again: a silent install
    // skips the installer's own "launch Raccord" step.
    // An installed copy is updated where it is; a portable copy is left alone and the installed one opens.
    let dir = std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from)).filter(|d| installed_copy(d))
        .unwrap_or_else(|| crate::media::data_base().join("Programs").join("Raccord"));
    let q = |p: &std::path::Path| p.display().to_string().replace('\'', "''");
    let script = format!(
        "Start-Process -Wait -FilePath '{}' -ArgumentList '/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART','/CLOSEAPPLICATIONS','/DIR=\"{}\"'; Start-Process -FilePath '{}'",
        q(&file), q(&dir), q(&dir.join("Raccord.exe")));
    command("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &script]).spawn()
        .map(|_| ()).map_err(|e| if crate::i18n::english() { format!("The installation did not start: {e}") } else { format!("L’installation n’a pas démarré : {e}") })
}

/// True when Raccord runs from the folder its installer made (the uninstaller sits beside it).
#[cfg(windows)]
pub fn installed_copy(dir: &std::path::Path) -> bool { dir.join("unins000.exe").is_file() }

/// Other systems: the release page opens in the browser (the download replaces the app by hand).
#[cfg(not(windows))]
pub fn install(_url: &str) -> Result<(), String> {
    command("open").arg(PAGE).spawn().map(|_| ()).map_err(|e| (if crate::i18n::english() { format!("Cannot open: {e}") } else { format!("Ouverture impossible : {e}") }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn versions_compare() {
        assert!(newer("v0.1.2", "0.1.1"));
        assert!(newer("0.2", "0.1.9"));
        assert!(newer("1.0.0", "0.99.99"));
        assert!(!newer("v0.1.1", "0.1.1"));
        assert!(!newer("0.1.0", "0.1.1"));
        assert!(!newer("0.1.1-beta", "0.1.1"));
    }

    #[cfg(windows)]
    #[test]
    fn tells_installed_from_portable() {
        let d = std::env::temp_dir().join(format!("raccord_inst_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert!(!installed_copy(&d));
        std::fs::write(d.join("unins000.exe"), b"").unwrap();
        assert!(installed_copy(&d));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Asks GitHub for real (network): run with --ignored.
    #[test]
    #[ignore]
    fn live_check() {
        let out = command("curl").args(["-fsSL", "--max-time", "15", "-H", "Accept: application/vnd.github+json", "-A", "Raccord-updater", LATEST]).output().unwrap();
        assert!(out.status.success());
        let r = release_from(&serde_json::from_slice(&out.stdout).unwrap()).unwrap();
        assert!(newer(&r.version, "0.0.0"));
        #[cfg(windows)]
        assert!(r.url.unwrap().ends_with("Raccord-Setup.exe"));
    }

    #[test]
    fn reads_the_release() {
        let j = json!({"tag_name": "v0.2.0", "draft": false, "prerelease": false,
            "assets": [{"name": "Raccord-Setup.exe", "browser_download_url": "https://x/Raccord-Setup.exe"}]});
        let r = release_from(&j).unwrap();
        assert_eq!(r.version, "0.2.0");
        #[cfg(windows)]
        assert_eq!(r.url.as_deref(), Some("https://x/Raccord-Setup.exe"));
        assert!(release_from(&json!({"tag_name": "v9", "prerelease": true})).is_none());
    }
}
