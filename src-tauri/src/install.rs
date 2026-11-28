//! Installs the Spicetify CLI when it's missing (#36). Does what the official `install.ps1` does, without its
//! questions: latest release from GitHub → unpack into `%LOCALAPPDATA%\spicetify` → add that folder to the
//! user PATH → `spicetify config` creates `config-xpui.ini`.

use crate::capture::Progress;
use crate::detect::Roots;
use crate::spotify;
use serde_json::Value;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const LATEST: &str = "https://api.github.com/repos/spicetify/cli/releases/latest";

/// `x64`, `arm64` or `x32`, picked the same way as `install.ps1`.
pub fn arch() -> &'static str {
    match std::env::var("PROCESSOR_ARCHITECTURE").unwrap_or_default().to_ascii_uppercase().as_str() {
        "AMD64" => "x64",
        "ARM64" => "arm64",
        _ => "x32",
    }
}

/// The version and zip URL for this architecture, from the GitHub release JSON.
pub fn asset_url(release: &Value, arch: &str) -> Result<(String, String), String> {
    let tag = release["tag_name"].as_str().ok_or("the release has no version")?;
    let v = tag.trim_start_matches('v');
    let name = format!("spicetify-{v}-windows-{arch}.zip");
    release["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|a| a["name"] == name.as_str())
        .and_then(|a| a["browser_download_url"].as_str())
        .map(|u| (v.to_owned(), u.to_owned()))
        .ok_or_else(|| format!("release {tag} has no {name}"))
}

/// Unpacks the zip into `dest`, overwriting what's there. Entries pointing outside `dest` are refused.
pub fn unpack(zip: &[u8], dest: &Path) -> Result<usize, String> {
    let mut a = zip::ZipArchive::new(Cursor::new(zip)).map_err(|e| format!("damaged download: {e}"))?;
    let mut n = 0;
    for i in 0..a.len() {
        let mut f = a.by_index(i).map_err(|e| format!("damaged download: {e}"))?;
        let rel = f.enclosed_name().ok_or_else(|| format!("refusing unsafe path {}", f.name().map(|n| n.into_owned()).unwrap_or_default()))?;
        let path = dest.join(rel);
        if f.is_dir() {
            std::fs::create_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            continue;
        }
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        let mut bytes = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut bytes).map_err(|e| format!("damaged download: {e}"))?;
        std::fs::write(&path, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        n += 1;
    }
    Ok(n)
}

/// The user PATH with `dir` added once and the old `%USERPROFILE%\spicetify-cli` folder removed, like `install.ps1`.
/// Returns None when nothing needs to change.
pub fn merged_path(old: &str, dir: &str, legacy: &str) -> Option<String> {
    let same = |a: &str, b: &str| a.trim_end_matches('\\').eq_ignore_ascii_case(b.trim_end_matches('\\'));
    let parts: Vec<&str> = old.split(';').filter(|p| !p.is_empty()).collect();
    let mut kept: Vec<&str> = parts.iter().copied().filter(|p| !same(p, legacy)).collect();
    if !kept.iter().any(|p| same(p, dir)) {
        kept.push(dir);
    }
    (kept != parts).then(|| kept.join(";"))
}

fn powershell(script: &str, env: Option<(&str, &str)>) -> Result<String, String> {
    let mut c = Command::new("powershell");
    c.args(["-NoProfile", "-NonInteractive", "-Command", script]);
    if let Some((k, v)) = env {
        c.env(k, v);
    }
    let o = spotify::hidden(&mut c).output().map_err(|e| format!("couldn't run PowerShell: {e}"))?;
    if !o.status.success() {
        return Err(String::from_utf8_lossy(&o.stderr).trim().to_owned());
    }
    Ok(String::from_utf8_lossy(&o.stdout).trim_end_matches(['\r', '\n']).to_owned())
}

/// Adds the folder to the user PATH in the registry. Not with `setx`: that cuts PATH off at 1024 characters.
fn add_to_path(dir: &Path, legacy: &Path) -> Result<bool, String> {
    let old = powershell("[Environment]::GetEnvironmentVariable('PATH','User')", None)?;
    match merged_path(&old, &dir.display().to_string(), &legacy.display().to_string()) {
        None => Ok(false),
        Some(new) => powershell("[Environment]::SetEnvironmentVariable('PATH',$env:PANTRY_PATH,'User')", Some(("PANTRY_PATH", &new))).map(|_| true),
    }
}

fn get(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(120))).build().into();
    let mut r = agent.get(url).call().map_err(|e| format!("couldn't reach GitHub ({e})"))?;
    r.body_mut().with_config().limit(limit).read_to_vec().map_err(|e| format!("download failed: {e}"))
}

const MARKETPLACE_COLORS: &str = "https://raw.githubusercontent.com/spicetify/marketplace/main/resources/color.ini";

/// Marketplace themes live in a placeholder folder that only Marketplace's installer creates, so profiles don't
/// carry it. Without it `spicetify apply` stops with `Theme "marketplace" not found`.
pub fn needs_marketplace_theme(current_theme: &str, userdata: &Path) -> bool {
    current_theme == "marketplace" && !userdata.join("Themes").join("marketplace").join("color.ini").is_file()
}

/// Puts Marketplace's placeholder `color.ini` in place, like its installer does.
pub fn marketplace_theme(userdata: &Path) -> Result<(), String> {
    let bytes = get(MARKETPLACE_COLORS, 1 << 20)?;
    let dir = userdata.join("Themes").join("marketplace");
    std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join("color.ini"), bytes)).map_err(|e| format!("{}: {e}", dir.display()))
}

/// Downloads and installs the latest Spicetify. Spotify must be closed. Returns the installed version.
pub fn install(roots: &Roots, progress: Progress) -> Result<String, String> {
    progress("Looking up the latest Spicetify…");
    let release: Value = serde_json::from_slice(&get(LATEST, 1 << 20)?).map_err(|e| format!("GitHub's answer isn't valid: {e}"))?;
    let (version, url) = asset_url(&release, arch())?;
    progress(&format!("Downloading Spicetify v{version}…"));
    let zip = get(&url, 100 << 20)?;
    progress(&format!("Installing Spicetify v{version}…"));
    let dir = roots.localappdata.join("spicetify");
    unpack(&zip, &dir)?;
    let exe = dir.join("spicetify.exe");
    if !exe.is_file() {
        return Err("the download has no spicetify.exe".into());
    }
    let legacy = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default().join("spicetify-cli");
    add_to_path(&dir, &legacy).map_err(|e| format!("couldn't add Spicetify to PATH: {e}"))?;
    let running = spotify::spicetify_version(&exe).ok_or("spicetify.exe was installed but doesn't run")?;
    progress("Setting up Spicetify…");
    let _ = spotify::spicetify(&exe, &["config"]);
    if !roots.appdata.join("spicetify").join("config-xpui.ini").is_file() {
        return Err("Spicetify was installed, but didn't create config-xpui.ini".into());
    }
    Ok(running)
}

/// A tiny zip shaped like the Spicetify release, for the tests and the self-test.
pub fn sample_zip() -> Vec<u8> {
    use std::io::Write;
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let o = zip::write::SimpleFileOptions::default();
    w.start_file("spicetify.exe", o).unwrap();
    w.write_all(b"exe").unwrap();
    w.add_directory("jsHelper/", o).unwrap();
    w.start_file("jsHelper/a.js", o).unwrap();
    w.write_all(b"js").unwrap();
    w.finish().unwrap().into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn picks_the_asset() {
        let r = json!({ "tag_name": "v2.42.1", "assets": [
            { "name": "spicetify-2.42.1-windows-arm64.zip", "browser_download_url": "https://x/arm" },
            { "name": "spicetify-2.42.1-windows-x64.zip", "browser_download_url": "https://x/x64" }
        ]});
        assert_eq!(asset_url(&r, "x64").unwrap(), ("2.42.1".into(), "https://x/x64".into()));
        assert!(asset_url(&r, "x32").is_err());
        assert!(asset_url(&json!({}), "x64").is_err());
    }

    #[test]
    fn unpacks() {
        let t = tempfile::tempdir().unwrap();
        assert_eq!(unpack(&sample_zip(), t.path()).unwrap(), 2);
        assert_eq!(std::fs::read(t.path().join("jsHelper/a.js")).unwrap(), b"js");
        assert!(unpack(b"not a zip", t.path()).is_err());
    }

    #[test]
    fn refuses_escaping_paths() {
        use std::io::Write;
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        w.start_file("../evil.txt", zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(b"x").unwrap();
        let z = w.finish().unwrap().into_inner();
        let t = tempfile::tempdir().unwrap();
        assert!(unpack(&z, &t.path().join("d")).is_err());
        assert!(!t.path().join("evil.txt").exists());
    }

    /// Live: the real latest release downloads, unpacks and runs. Touches only a temp folder.
    /// `cargo xwin test ... -- --ignored live_download`
    #[test]
    #[ignore]
    fn live_download() {
        let release: Value = serde_json::from_slice(&get(LATEST, 1 << 20).unwrap()).unwrap();
        let (v, url) = asset_url(&release, arch()).unwrap();
        let t = tempfile::tempdir().unwrap();
        assert!(unpack(&get(&url, 100 << 20).unwrap(), t.path()).unwrap() > 1);
        let ran = spotify::spicetify_version(&t.path().join("spicetify.exe")).unwrap();
        assert!(ran.contains(&v), "{ran} vs {v}");
        // `spicetify config` creates config-xpui.ini; a temp APPDATA keeps the real one untouched.
        let appdata = t.path().join("Roaming");
        std::fs::create_dir_all(&appdata).unwrap();
        let o = spotify::hidden(Command::new(t.path().join("spicetify.exe")).arg("config").env("APPDATA", &appdata)).output().unwrap();
        assert!(appdata.join("spicetify/config-xpui.ini").is_file(), "no ini: {}", String::from_utf8_lossy(&o.stdout));
        let ud = appdata.join("spicetify");
        assert!(needs_marketplace_theme("marketplace", &ud));
        marketplace_theme(&ud).unwrap();
        assert!(!needs_marketplace_theme("marketplace", &ud));
        println!("[pantry] live download ok: {v} ({url}) → {ran}");
    }

    #[test]
    fn marketplace_theme_only_when_missing() {
        let t = tempfile::tempdir().unwrap();
        assert!(needs_marketplace_theme("marketplace", t.path()));
        assert!(!needs_marketplace_theme("Sleek", t.path()));
        assert!(!needs_marketplace_theme("", t.path()));
        std::fs::create_dir_all(t.path().join("Themes/marketplace")).unwrap();
        std::fs::write(t.path().join("Themes/marketplace/color.ini"), "[Base]").unwrap();
        assert!(!needs_marketplace_theme("marketplace", t.path()));
    }

    #[test]
    fn path_merge() {
        let (d, l) = (r"C:\Users\a\AppData\Local\spicetify", r"C:\Users\a\spicetify-cli");
        assert_eq!(merged_path(r"C:\bin", d, l).unwrap(), format!(r"C:\bin;{d}"));
        assert_eq!(merged_path("", d, l).unwrap(), d);
        assert_eq!(merged_path(&format!(r"C:\bin;{d}\"), d, l), None);
        assert_eq!(merged_path(&format!(r"{l};C:\bin;{}", d.to_uppercase()), d, l).unwrap(), format!(r"C:\bin;{}", d.to_uppercase()));
    }
}
