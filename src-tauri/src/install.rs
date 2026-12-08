//! Installs the Spicetify CLI when it's missing (#36). Does what the official `install.ps1` (Windows) and
//! `install.sh` (Linux) do, without their questions: latest release from GitHub → unpack into
//! `%LOCALAPPDATA%\spicetify` or `~/.spicetify` → add that folder to the user PATH (registry on Windows, the
//! shell's startup file on Linux) → `spicetify config` creates `config-xpui.ini`.

use crate::capture::Progress;
use crate::detect::{Roots, CLI};
use crate::spotify;
use serde_json::Value;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const LATEST: &str = "https://api.github.com/repos/spicetify/cli/releases/latest";

/// `x64`, `arm64` or `x32`, picked the same way as `install.ps1`.
#[cfg(windows)]
pub fn arch() -> &'static str {
    match std::env::var("PROCESSOR_ARCHITECTURE").unwrap_or_default().to_ascii_uppercase().as_str() {
        "AMD64" => "x64",
        "ARM64" => "arm64",
        _ => "x32",
    }
}

/// `amd64` or `arm64`, picked the same way as `install.sh`.
#[cfg(not(windows))]
pub fn arch() -> &'static str {
    if std::env::consts::ARCH == "aarch64" { "arm64" } else { "amd64" }
}

/// The release file for this OS: `spicetify-2.46.7-windows-x64.zip`, `spicetify-2.46.7-linux-amd64.tar.gz`.
pub fn asset_name(v: &str, arch: &str) -> String {
    if cfg!(windows) { format!("spicetify-{v}-windows-{arch}.zip") } else { format!("spicetify-{v}-linux-{arch}.tar.gz") }
}

/// The version and download URL for this OS and architecture, from the GitHub release JSON.
pub fn asset_url(release: &Value, arch: &str) -> Result<(String, String), String> {
    let tag = release["tag_name"].as_str().ok_or("the release has no version")?;
    let v = tag.trim_start_matches('v');
    let name = asset_name(v, arch);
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

/// Unpacks a `.tar.gz` into `dest` with the system `tar`, which keeps the CLI's executable bit and refuses
/// entries with `..`. Returns how many files it unpacked.
#[cfg(not(windows))]
pub fn unpack_tar(tgz: &[u8], dest: &Path) -> Result<usize, String> {
    std::fs::create_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let file = dest.join(".pantry-download.tar.gz");
    std::fs::write(&file, tgz).map_err(|e| format!("{}: {e}", file.display()))?;
    let o = crate::spotify::host_env(&mut Command::new("tar")).arg("xzvf").arg(&file).arg("-C").arg(dest).output();
    let _ = std::fs::remove_file(&file);
    let o = o.map_err(|e| format!("couldn't run tar: {e}"))?;
    if !o.status.success() {
        return Err(format!("damaged download: {}", String::from_utf8_lossy(&o.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&o.stdout).lines().filter(|l| !l.is_empty() && !l.ends_with('/')).count())
}

/// The shell startup files and the line `install.sh` adds to them: `.zshrc` (in `$ZDOTDIR` when set), `.bashrc`
/// and `.bash_profile` when they exist, fish's `config.fish`. `create` says whether a missing file is created
/// (zsh and fish, like `install.sh`). An unknown shell gets none.
pub fn shell_rc(shell: &str, home: &Path, zdotdir: Option<&Path>, dir: &Path) -> Vec<(PathBuf, String, bool)> {
    let line = format!("export PATH=$PATH:{}", dir.display());
    let name = shell.rsplit('/').next().unwrap_or("");
    match name {
        "zsh" => vec![(zdotdir.unwrap_or(home).join(".zshrc"), line, true)],
        "bash" => [".bashrc", ".bash_profile"].iter().map(|f| home.join(f)).filter(|f| f.is_file()).map(|f| (f, line.clone(), false)).collect(),
        "fish" => vec![(home.join(".config/fish/config.fish"), format!("fish_add_path {}", dir.display()), true)],
        _ => vec![],
    }
}

/// Adds `dir` to PATH in the shell's startup files, unless a file already mentions it. Returns whether
/// something changed. Takes effect in new terminals; Pantry itself calls the CLI by its full path.
#[cfg(not(windows))]
fn add_to_path(dir: &Path, _legacy: &Path) -> Result<bool, String> {
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("HOME not set")?);
    let shell = std::env::var("SHELL").unwrap_or_default();
    let zdotdir = std::env::var_os("ZDOTDIR").filter(|z| !z.is_empty()).map(PathBuf::from);
    let mut changed = false;
    for (rc, line, create) in shell_rc(&shell, &home, zdotdir.as_deref(), dir) {
        let old = match std::fs::read_to_string(&rc) {
            Ok(t) => t,
            Err(_) if create => String::new(),
            Err(_) => continue,
        };
        if old.contains(&dir.display().to_string()) {
            continue;
        }
        let sep = if old.is_empty() || old.ends_with('\n') { "" } else { "\n" };
        if let Some(d) = rc.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&rc).map_err(|e| format!("{}: {e}", rc.display()))?;
        writeln!(f, "{sep}{line}").map_err(|e| format!("{}: {e}", rc.display()))?;
        changed = true;
    }
    Ok(changed)
}

/// The user PATH with `dir` added once and the old `%USERPROFILE%\spicetify-cli` folder removed, like `install.ps1`.
/// Returns None when nothing needs to change.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn merged_path(old: &str, dir: &str, legacy: &str) -> Option<String> {
    let same = |a: &str, b: &str| a.trim_end_matches('\\').eq_ignore_ascii_case(b.trim_end_matches('\\'));
    let parts: Vec<&str> = old.split(';').filter(|p| !p.is_empty()).collect();
    let mut kept: Vec<&str> = parts.iter().copied().filter(|p| !same(p, legacy)).collect();
    if !kept.iter().any(|p| same(p, dir)) {
        kept.push(dir);
    }
    (kept != parts).then(|| kept.join(";"))
}

#[cfg(windows)]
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
#[cfg(windows)]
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
    let bytes = get(&url, 100 << 20)?;
    progress(&format!("Installing Spicetify v{version}…"));
    let dir = roots.spicetify_cli_dir.clone();
    #[cfg(windows)]
    unpack(&bytes, &dir)?;
    #[cfg(not(windows))]
    unpack_tar(&bytes, &dir)?;
    let exe = dir.join(CLI);
    if !exe.is_file() {
        return Err(format!("the download has no {CLI}"));
    }
    let legacy = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default().join("spicetify-cli");
    add_to_path(&dir, &legacy).map_err(|e| format!("couldn't add Spicetify to PATH: {e}"))?;
    let running = spotify::spicetify_version(&exe).ok_or(format!("{CLI} was installed but doesn't run"))?;
    progress("Setting up Spicetify…");
    let _ = spotify::spicetify(&exe, &["config"]);
    let ini = roots.spicetify_userdata.join("config-xpui.ini");
    if !ini.is_file() {
        return Err("Spicetify was installed, but didn't create config-xpui.ini".into());
    }
    if let Some(sp) = crate::detect::detect(roots).spotify {
        spotify_paths(&ini, &sp)?;
    }
    Ok(running)
}

/// Points Spicetify at a Flatpak Spotify (#78), which it doesn't look for itself: `spotify_path` is the
/// program's folder, `prefs_path` its `prefs` under `~/.var/app`. Spotify's `.deb` and the Windows installer
/// need nothing. Returns whether the file changed.
pub fn spotify_paths(ini_path: &Path, sp: &crate::detect::Spotify) -> Result<bool, String> {
    if !sp.flatpak {
        return Ok(false);
    }
    let err = |e: std::io::Error| format!("config-xpui.ini: {e}");
    let mut ini = crate::ini::Ini::load(ini_path).map_err(err)?;
    let dir = sp.exe.parent().unwrap_or(Path::new("/")).to_string_lossy().into_owned();
    let prefs = sp.prefs.to_string_lossy().into_owned();
    if ini.get("Setting", "spotify_path") == Some(dir.as_str()) && ini.get("Setting", "prefs_path") == Some(prefs.as_str()) {
        return Ok(false);
    }
    ini.set("Setting", "spotify_path", &dir);
    ini.set("Setting", "prefs_path", &prefs);
    ini.save(ini_path).map_err(err)?;
    Ok(true)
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

/// A tiny `.tar.gz` shaped like the Linux Spicetify release (an executable `spicetify` and `jsHelper/a.js`), made
/// with the system `tar`, for the tests and the self-test.
#[cfg(not(windows))]
pub fn sample_tar() -> Vec<u8> {
    use std::os::unix::fs::PermissionsExt;
    let src = std::env::temp_dir().join(format!("pantry-sample-tar-{}-{:?}", std::process::id(), std::thread::current().id()));
    let _ = std::fs::remove_dir_all(&src);
    std::fs::create_dir_all(src.join("jsHelper")).unwrap();
    std::fs::write(src.join("spicetify"), b"#!/bin/sh\n").unwrap();
    std::fs::set_permissions(src.join("spicetify"), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(src.join("jsHelper/a.js"), b"js").unwrap();
    let out = Command::new("tar").arg("czf").arg("-").arg("-C").arg(&src).args(["spicetify", "jsHelper"]).output().unwrap();
    let _ = std::fs::remove_dir_all(&src);
    out.stdout
}

#[cfg(test)]
mod tests {
    #[test]
    fn flatpak_spotify_paths_go_into_the_ini() {
        let t = tempfile::tempdir().unwrap();
        let ini = t.path().join("config-xpui.ini");
        std::fs::write(&ini, "[Setting]\nspotify_path = \nprefs_path = \ncurrent_theme = \n").unwrap();
        let exe = crate::detect::flatpak_program(Path::new("/var/lib/flatpak"));
        let mut sp = crate::detect::Spotify {
            exe: exe.clone(),
            version: None,
            flatpak: false,
            prefs: "/h/.var/app/com.spotify.Client/config/spotify/prefs".into(),
            local_storage: "l".into(),
            writable: true,
            chmod_commands: vec![],
        };
        assert_eq!(spotify_paths(&ini, &sp), Ok(false), "the .deb needs nothing");
        sp.flatpak = true;
        assert_eq!(spotify_paths(&ini, &sp), Ok(true));
        let i = crate::ini::Ini::load(&ini).unwrap();
        assert_eq!(i.get("Setting", "spotify_path"), exe.parent().unwrap().to_str());
        assert_eq!(i.get("Setting", "prefs_path"), Some("/h/.var/app/com.spotify.Client/config/spotify/prefs"));
        assert_eq!(spotify_paths(&ini, &sp), Ok(false), "already set");
    }

    use super::*;
    use serde_json::json;

    #[cfg(windows)]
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

    #[cfg(not(windows))]
    #[test]
    fn picks_the_linux_asset() {
        let r = json!({ "tag_name": "v2.46.7", "assets": [
            { "name": "spicetify-2.46.7-darwin-amd64.tar.gz", "browser_download_url": "https://x/mac" },
            { "name": "spicetify-2.46.7-linux-amd64.tar.gz", "browser_download_url": "https://x/linux" },
            { "name": "spicetify-2.46.7-windows-x64.zip", "browser_download_url": "https://x/win" }
        ]});
        assert_eq!(asset_url(&r, "amd64").unwrap(), ("2.46.7".into(), "https://x/linux".into()));
        assert!(asset_url(&r, "arm64").is_err());
    }

    #[cfg(not(windows))]
    #[test]
    fn unpacks_tar_keeping_the_executable_bit() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let n = unpack_tar(&sample_tar(), &t.path().join("d")).unwrap();
        assert_eq!(n, 2);
        let mode = std::fs::metadata(t.path().join("d/spicetify")).unwrap().permissions().mode();
        assert!(mode & 0o100 != 0, "spicetify must stay executable");
        assert!(!t.path().join("d/.pantry-download.tar.gz").exists());
        assert!(unpack_tar(b"not a tarball", &t.path().join("e")).is_err());
    }

    #[test]
    fn shell_startup_files() {
        let t = tempfile::tempdir().unwrap();
        let (home, dir) = (t.path(), Path::new("/home/a/.spicetify"));
        let line = "export PATH=$PATH:/home/a/.spicetify".to_string();
        assert_eq!(shell_rc("/usr/bin/zsh", home, None, dir), vec![(home.join(".zshrc"), line.clone(), true)]);
        assert_eq!(shell_rc("/bin/zsh", home, Some(&home.join("z")), dir)[0].0, home.join("z/.zshrc"));
        assert!(shell_rc("/bin/bash", home, None, dir).is_empty(), "bash: only files that exist");
        std::fs::write(home.join(".bashrc"), "").unwrap();
        assert_eq!(shell_rc("/bin/bash", home, None, dir), vec![(home.join(".bashrc"), line, false)]);
        assert_eq!(shell_rc("/usr/bin/fish", home, None, dir)[0].1, "fish_add_path /home/a/.spicetify");
        assert!(shell_rc("/bin/tcsh", home, None, dir).is_empty());
    }

    /// Live: the real latest release downloads, unpacks and runs. Touches only a temp folder.
    /// `cargo xwin test ... -- --ignored live_download` (Windows), `cargo test -- --ignored live_download` (Linux)
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn live_download() {
        let release: Value = serde_json::from_slice(&get(LATEST, 1 << 20).unwrap()).unwrap();
        let (v, url) = asset_url(&release, arch()).unwrap();
        let t = tempfile::tempdir().unwrap();
        assert!(unpack(&get(&url, 100 << 20).unwrap(), t.path()).unwrap() > 1);
        let ran = spotify::spicetify_version(&t.path().join(CLI)).unwrap();
        assert!(ran.contains(&v), "{ran} vs {v}");
        // `spicetify config` creates config-xpui.ini; a temp APPDATA keeps the real one untouched.
        let appdata = t.path().join("Roaming");
        std::fs::create_dir_all(&appdata).unwrap();
        let o = spotify::hidden(Command::new(t.path().join(CLI)).arg("config").env("APPDATA", &appdata)).output().unwrap();
        assert!(appdata.join("spicetify/config-xpui.ini").is_file(), "no ini: {}", String::from_utf8_lossy(&o.stdout));
        let ud = appdata.join("spicetify");
        assert!(needs_marketplace_theme("marketplace", &ud));
        marketplace_theme(&ud).unwrap();
        assert!(!needs_marketplace_theme("marketplace", &ud));
        println!("[pantry] live download ok: {v} ({url}) → {ran}");
    }

    /// Live, Linux: the real latest release downloads, unpacks and runs; `spicetify config` writes its ini to a
    /// temp XDG_CONFIG_HOME, so the real one stays untouched.
    #[cfg(not(windows))]
    #[test]
    #[ignore]
    fn live_download() {
        let release: Value = serde_json::from_slice(&get(LATEST, 1 << 20).unwrap()).unwrap();
        let (v, url) = asset_url(&release, arch()).unwrap();
        let t = tempfile::tempdir().unwrap();
        assert!(unpack_tar(&get(&url, 100 << 20).unwrap(), t.path()).unwrap() > 1);
        let ran = spotify::spicetify_version(&t.path().join(CLI)).unwrap();
        assert!(ran.contains(&v), "{ran} vs {v}");
        let config = t.path().join("config");
        std::fs::create_dir_all(&config).unwrap();
        let o = Command::new(t.path().join(CLI)).arg("config").env("XDG_CONFIG_HOME", &config).output().unwrap();
        assert!(config.join("spicetify/config-xpui.ini").is_file(), "no ini: {}", String::from_utf8_lossy(&o.stdout));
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

    #[cfg(windows)]
    #[test]
    fn path_merge() {
        let (d, l) = (r"C:\Users\a\AppData\Local\spicetify", r"C:\Users\a\spicetify-cli");
        assert_eq!(merged_path(r"C:\bin", d, l).unwrap(), format!(r"C:\bin;{d}"));
        assert_eq!(merged_path("", d, l).unwrap(), d);
        assert_eq!(merged_path(&format!(r"C:\bin;{d}\"), d, l), None);
        assert_eq!(merged_path(&format!(r"{l};C:\bin;{}", d.to_uppercase()), d, l).unwrap(), format!(r"C:\bin;{}", d.to_uppercase()));
    }
}
