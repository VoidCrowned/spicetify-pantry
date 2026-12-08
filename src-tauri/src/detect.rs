//! Finds Spotify and Spicetify on disk (docs/findings.md §1, §2). Read-only.

use crate::ini::Ini;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Every folder Pantry works with, named by what it holds. `from_env` fills them for the running OS
/// (docs/findings.md §1, §2, §8); tests build them under a temp folder with `under`.
#[derive(Clone, Debug)]
pub struct Roots {
    /// Spotify's settings (`prefs`): `%APPDATA%\Spotify`, `~/.config/spotify`.
    pub spotify_config: PathBuf,
    /// Spotify's browser data (Local Storage, `offline.bnk`): `%LOCALAPPDATA%\Spotify`, `~/.cache/spotify`.
    pub spotify_cache: PathBuf,
    /// The Spotify program: `%APPDATA%\Spotify\Spotify.exe`, `/usr/share/spotify/spotify`, or inside the Flatpak.
    pub spotify_exe: PathBuf,
    /// Spotify is the Flatpak `com.spotify.Client` (#78): its settings and cache are in `~/.var/app/…`, and it
    /// starts through `flatpak run`.
    pub spotify_flatpak: bool,
    /// Spicetify's settings and extensions: `%APPDATA%\spicetify`, `~/.config/spicetify`.
    pub spicetify_userdata: PathBuf,
    /// The Spicetify CLI's folder: `%LOCALAPPDATA%\spicetify`, `~/.spicetify`.
    pub spicetify_cli_dir: PathBuf,
    /// Pantry's own data: `%APPDATA%\Spicetify Pantry`, `~/.local/share/spicetify-pantry`.
    pub data_dir: PathBuf,
    /// The data folder before #49 (`%APPDATA%\Pantry`), moved over on first use. None on Linux.
    pub old_data_dir: Option<PathBuf>,
    /// Spotify installs Spicetify can't patch: (name, folder, entry-name prefix). Found when the folder
    /// exists, or with a prefix, when it has an entry starting with it.
    pub unsupported: Vec<(&'static str, PathBuf, Option<&'static str>)>,
}

/// The error when Spotify's regular install isn't there.
pub const NOT_INSTALLED: &str = if cfg!(windows) { "Spotify (regular installer) isn't installed." } else { "Spotify (the .deb from spotify.com or the Flatpak) isn't installed." };

/// The Flatpak's app id.
pub const FLATPAK_ID: &str = "com.spotify.Client";

/// The Spicetify CLI's file name.
pub const CLI: &str = if cfg!(windows) { "spicetify.exe" } else { "spicetify" };

impl Roots {
    #[cfg(windows)]
    pub fn from_env() -> Option<Roots> {
        let appdata: PathBuf = std::env::var_os("APPDATA")?.into();
        let local: PathBuf = std::env::var_os("LOCALAPPDATA")?.into();
        Some(Roots {
            spotify_exe: appdata.join("Spotify").join("Spotify.exe"),
            spotify_flatpak: false,
            spotify_config: appdata.join("Spotify"),
            spotify_cache: local.join("Spotify"),
            spicetify_userdata: appdata.join("spicetify"),
            spicetify_cli_dir: local.join("spicetify"),
            data_dir: appdata.join("Spicetify Pantry"),
            old_data_dir: Some(appdata.join("Pantry")),
            unsupported: vec![("Microsoft Store", local.join("Packages"), Some("SpotifyAB.SpotifyMusic_"))],
        })
    }

    /// The XDG folders, with their usual defaults under the home folder.
    #[cfg(not(windows))]
    pub fn from_env() -> Option<Roots> {
        let home: PathBuf = std::env::var_os("HOME").filter(|h| !h.is_empty())?.into();
        let xdg = |var: &str, default: &str| std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home.join(default));
        let (config, cache, data) = (xdg("XDG_CONFIG_HOME", ".config"), xdg("XDG_CACHE_HOME", ".cache"), xdg("XDG_DATA_HOME", ".local/share"));
        Some(Roots::linux(&home, &config, &cache, &data, |p| p.is_file()))
    }

    /// The Linux layout: Spotify's own `.deb` when it's there, else the Flatpak (system install first), else
    /// where the `.deb` would be. `is_file` says which programs exist.
    #[cfg(not(windows))]
    fn linux(home: &Path, config: &Path, cache: &Path, data: &Path, is_file: impl Fn(&Path) -> bool) -> Roots {
        let deb = SPOTIFY_DIRS.iter().map(|d| Path::new(d).join("spotify"));
        let flatpak = [PathBuf::from("/var/lib/flatpak"), data.join("flatpak")].map(|root| flatpak_program(&root));
        let found = deb.into_iter().find(|p| is_file(p)).map(|p| (p, false)).or_else(|| flatpak.into_iter().find(|p| is_file(p)).map(|p| (p, true)));
        let (exe, spotify_flatpak) = found.unwrap_or_else(|| (Path::new(SPOTIFY_DIRS[0]).join("spotify"), false));
        // Inside the sandbox, Spotify's XDG folders are the app's own under ~/.var/app.
        let sandbox = home.join(".var/app").join(FLATPAK_ID);
        let (spotify_config, spotify_cache) =
            if spotify_flatpak { (sandbox.join("config/spotify"), sandbox.join("cache/spotify")) } else { (config.join("spotify"), cache.join("spotify")) };
        Roots {
            spotify_exe: exe,
            spotify_flatpak,
            spotify_config,
            spotify_cache,
            spicetify_userdata: config.join("spicetify"),
            spicetify_cli_dir: home.join(".spicetify"),
            data_dir: data.join("spicetify-pantry"),
            old_data_dir: None,
            unsupported: vec![("Snap", "/snap/spotify".into(), None)],
        }
    }

    /// A Windows-shaped layout under `base` (`Roaming`, `Local`), for tests and the self-test.
    pub fn under(base: &Path) -> Roots {
        let (appdata, local) = (base.join("Roaming"), base.join("Local"));
        Roots {
            spotify_exe: appdata.join("Spotify").join(if cfg!(windows) { "Spotify.exe" } else { "spotify" }),
            spotify_flatpak: false,
            spotify_config: appdata.join("Spotify"),
            spotify_cache: local.join("Spotify"),
            spicetify_userdata: appdata.join("spicetify"),
            spicetify_cli_dir: local.join("spicetify"),
            data_dir: appdata.join("Spicetify Pantry"),
            old_data_dir: Some(appdata.join("Pantry")),
            unsupported: vec![("Microsoft Store", local.join("Packages"), Some("SpotifyAB.SpotifyMusic_"))],
        }
    }
}

/// Where Spotify's own `.deb` puts the program, newest layout first.
#[cfg(not(windows))]
const SPOTIFY_DIRS: [&str; 2] = ["/usr/share/spotify", "/opt/spotify"];

/// The Spotify program in a Flatpak installation (`/var/lib/flatpak` or `~/.local/share/flatpak`); Spicetify
/// patches the files next to it.
#[cfg_attr(windows, allow(dead_code))]
pub fn flatpak_program(root: &Path) -> PathBuf {
    root.join("app").join(FLATPAK_ID).join("x86_64/stable/active/files/extra/share/spotify/spotify")
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Spotify {
    pub exe: PathBuf,
    /// From prefs `app.last-launched-version`, e.g. `1.3.10.2586.g81a118a22460`.
    pub version: Option<String>,
    /// The Flatpak (#78), not the `.deb` or the Windows installer.
    pub flatpak: bool,
    pub prefs: PathBuf,
    pub local_storage: PathBuf,
    /// Spicetify can write into Spotify's program folder. Always true on Windows (it's in `%APPDATA%`); on Linux
    /// `/usr/share/spotify` belongs to root until the user runs `chmod_commands`.
    pub writable: bool,
    /// The commands that make it writable, for the user to run (Pantry never runs sudo). Empty when writable.
    pub chmod_commands: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Spicetify {
    pub exe: Option<PathBuf>,
    pub userdata: PathBuf,
    pub ini: PathBuf,
    /// `[Backup] with`: the Spicetify version that last applied. The live version comes from `spicetify -v`.
    pub backup_with: Option<String>,
    /// `[Backup] version`: the Spotify build Spicetify backed up.
    pub backup_spotify: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Detection {
    pub spotify: Option<Spotify>,
    /// A Spotify install Spicetify can't patch (Microsoft Store, Snap), by name. Pantry only reports it.
    pub unsupported_spotify: Option<String>,
    pub spicetify: Option<Spicetify>,
}

/// Can files be created in `dir`? Checked by creating and removing a probe file, which also covers ACLs.
fn can_write(dir: &Path) -> bool {
    let probe = dir.join(format!(".pantry-write-test-{}", std::process::id()));
    let ok = std::fs::OpenOptions::new().write(true).create_new(true).open(&probe).is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

/// Spicetify writes into the program folder and its `Apps` folder; on Linux these need opening up once.
fn writable(exe: &Path) -> (bool, Vec<String>) {
    let dir = exe.parent().unwrap_or(Path::new("/"));
    if cfg!(windows) {
        return (true, vec![]);
    }
    let apps = dir.join("Apps");
    let ok = can_write(dir) && (!apps.is_dir() || can_write(&apps));
    let d = dir.display();
    (ok, if ok { vec![] } else { vec![format!("sudo chmod a+wr {d}"), format!("sudo chmod a+wr -R {d}/Apps")] })
}

pub fn detect(r: &Roots) -> Detection {
    let exe = r.spotify_exe.clone();
    let prefs = r.spotify_config.join("prefs");
    let spotify = exe.is_file().then(|| {
        let (writable, chmod_commands) = writable(&exe);
        Spotify { version: std::fs::read_to_string(&prefs).ok().and_then(|p| prefs_version(&p)), flatpak: r.spotify_flatpak, exe, prefs, local_storage: local_storage_dir(r), writable, chmod_commands }
    });
    let unsupported_spotify = r
        .unsupported
        .iter()
        .find(|(_, dir, prefix)| match prefix {
            None => dir.is_dir(),
            Some(p) => std::fs::read_dir(dir).map(|d| d.flatten().any(|e| e.file_name().to_string_lossy().starts_with(p))).unwrap_or(false),
        })
        .map(|(name, _, _)| name.to_string());
    let userdata = r.spicetify_userdata.clone();
    let ini_path = userdata.join("config-xpui.ini");
    let spicetify = ini_path.is_file().then(|| {
        let ini = Ini::load(&ini_path).unwrap_or_default();
        let cli = r.spicetify_cli_dir.join(CLI);
        Spicetify {
            exe: cli.is_file().then_some(cli),
            backup_with: ini.get("Backup", "with").filter(|s| !s.is_empty()).map(str::to_owned),
            backup_spotify: ini.get("Backup", "version").filter(|s| !s.is_empty()).map(str::to_owned),
            userdata,
            ini: ini_path,
        }
    });
    Detection { spotify, unsupported_spotify, spicetify }
}

pub fn local_storage_dir(r: &Roots) -> PathBuf {
    r.spotify_cache.join("Browser").join("Local Storage").join("leveldb")
}

/// `app.last-launched-version="1.3.10.2586.g81a118a22460"` → `1.3.10.2586.g81a118a22460`.
pub fn prefs_version(prefs: &str) -> Option<String> {
    prefs.lines().find_map(|l| {
        let v = l.strip_prefix("app.last-launched-version=")?;
        Some(v.trim().trim_matches('"').to_owned())
    })
}

/// `1.3.10.2586.g81a118a22460` → `1.3.10.2586`, so builds compare by number only.
pub fn short_version(v: &str) -> String {
    v.split('.').take_while(|p| p.chars().all(|c| c.is_ascii_digit())).collect::<Vec<_>>().join(".")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefs_version_is_read() {
        let p = "storage.size=1024\napp.last-launched-version=\"1.3.10.2586.g81a118a22460\"\n";
        assert_eq!(prefs_version(p).as_deref(), Some("1.3.10.2586.g81a118a22460"));
        assert_eq!(prefs_version("x=1"), None);
    }

    #[test]
    fn short_version_drops_hash() {
        assert_eq!(short_version("1.3.10.2586.g81a118a22460"), "1.3.10.2586");
        assert_eq!(short_version("2.46.7"), "2.46.7");
    }

    #[test]
    fn detects_a_fake_install() {
        let t = tempfile::tempdir().unwrap();
        let r = Roots::under(t.path());
        std::fs::create_dir_all(&r.spotify_config).unwrap();
        std::fs::create_dir_all(&r.spicetify_userdata).unwrap();
        assert_eq!(detect(&r).unsupported_spotify, None);
        std::fs::create_dir_all(t.path().join("Local/Packages/SpotifyAB.SpotifyMusic_zpdnekdrzrea0")).unwrap();
        std::fs::write(&r.spotify_exe, b"").unwrap();
        std::fs::write(r.spotify_config.join("prefs"), "app.last-launched-version=\"1.3.10.2586.gabc\"\n").unwrap();
        std::fs::write(r.spicetify_userdata.join("config-xpui.ini"), "[Backup]\nversion = 1.3.10.2586.gabc\nwith    = 2.46.7\n").unwrap();
        let d = detect(&r);
        let sp = d.spotify.unwrap();
        assert_eq!(sp.version.as_deref(), Some("1.3.10.2586.gabc"));
        assert!(sp.writable && sp.chmod_commands.is_empty(), "a folder of the user's is writable");
        assert_eq!(d.unsupported_spotify.as_deref(), Some("Microsoft Store"));
        let s = d.spicetify.unwrap();
        assert_eq!(s.backup_with.as_deref(), Some("2.46.7"));
        assert!(s.exe.is_none());
    }

    /// A program folder the user can't write to gets the two chmod commands (Linux, `/usr/share/spotify`).
    #[cfg(unix)]
    #[test]
    fn read_only_program_folder_gets_chmod_commands() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("spotify");
        std::fs::create_dir_all(dir.join("Apps")).unwrap();
        std::fs::write(dir.join("spotify"), b"").unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let (ok, cmds) = writable(&dir.join("spotify"));
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        // root can write anywhere, so the check only means something as a normal user
        if !can_write(Path::new("/")) {
            assert!(!ok);
            assert_eq!(cmds, vec![format!("sudo chmod a+wr {}", dir.display()), format!("sudo chmod a+wr -R {}/Apps", dir.display())]);
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn linux_finds_the_deb_first_then_the_flatpak() {
        let (home, config, cache, data) = (Path::new("/h"), Path::new("/h/.config"), Path::new("/h/.cache"), Path::new("/h/.local/share"));
        let system = flatpak_program(Path::new("/var/lib/flatpak"));
        let user = Path::new("/h/.local/share/flatpak/app/com.spotify.Client/x86_64/stable/active/files/extra/share/spotify/spotify");
        let deb = Path::new("/usr/share/spotify/spotify");

        let r = Roots::linux(home, config, cache, data, |p| p == deb || p == system || p == user);
        assert!(!r.spotify_flatpak && r.spotify_exe == deb && r.spotify_config == Path::new("/h/.config/spotify"));

        let r = Roots::linux(home, config, cache, data, |p| p == user);
        assert!(r.spotify_flatpak && r.spotify_exe == user);
        assert_eq!(r.spotify_config, Path::new("/h/.var/app/com.spotify.Client/config/spotify"));
        assert_eq!(r.spotify_cache, Path::new("/h/.var/app/com.spotify.Client/cache/spotify"));
        assert_eq!(r.spicetify_userdata, Path::new("/h/.config/spicetify"), "Spicetify itself runs outside the sandbox");

        let r = Roots::linux(home, config, cache, data, |p| p == system || p == user);
        assert!(r.spotify_flatpak && r.spotify_exe == system);

        let r = Roots::linux(home, config, cache, data, |_| false);
        assert!(!r.spotify_flatpak && r.spotify_exe == deb, "nothing installed: where the .deb would be");
        assert!(r.unsupported.iter().all(|(name, _, _)| *name == "Snap"));
    }

    #[cfg(not(windows))]
    #[test]
    fn linux_folders_follow_xdg() {
        let r = Roots::from_env().unwrap();
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        assert!(r.spicetify_cli_dir == home.join(".spicetify"));
        assert!(r.spotify_config.ends_with("spotify") && r.spotify_cache.ends_with("spotify"));
        assert!(r.data_dir.ends_with("spicetify-pantry") && r.old_data_dir.is_none());
    }
}
