//! Starting and closing Spotify, and running the Spicetify CLI. Spotify is never killed: it's closed with
//! CDP `Browser.close` (what File → Exit does) and Pantry waits until the process is gone.

use crate::cdp;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Closed,
    /// Running with Pantry's debugging port: Pantry can read, write and close it.
    Connected,
    /// Running without the port: the user has to exit it first (File → Exit).
    RunningWithoutPort,
}

#[cfg(windows)]
pub fn hidden(c: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    c.creation_flags(0x0800_0000) // CREATE_NO_WINDOW
}
#[cfg(not(windows))]
pub fn hidden(c: &mut Command) -> &mut Command {
    c
}

/// Programs Pantry starts get the system's environment, not the AppImage's (#77): its runtime points library
/// and plugin paths (`LD_LIBRARY_PATH`, `GDK_PIXBUF_*`, `GIO_*`, `GST_*`, `XDG_DATA_DIRS`, …) into its own
/// folder, which breaks Spotify and other programs. Does nothing outside an AppImage.
pub fn host_env(c: &mut Command) -> &mut Command {
    let Some(appdir) = std::env::var("APPDIR").ok().filter(|d| !d.is_empty() && std::env::var_os("APPIMAGE").is_some()) else { return c };
    for (key, value) in host_env_changes(std::env::vars(), &appdir) {
        match value {
            Some(v) => c.env(key, v),
            None => c.env_remove(key),
        };
    }
    c
}

/// The variables to change so nothing points into `appdir`: path lists lose the entries inside it (the
/// variable goes when none are left), other values that mention it go. The AppImage's own markers go too.
fn host_env_changes(vars: impl IntoIterator<Item = (String, String)>, appdir: &str) -> Vec<(String, Option<String>)> {
    let appdir = appdir.trim_end_matches('/');
    let inside = |p: &str| p == appdir || p.starts_with(&format!("{appdir}/"));
    let mut out = vec![];
    for (key, value) in vars {
        if matches!(key.as_str(), "APPDIR" | "APPIMAGE" | "ARGV0" | "OWD") {
            out.push((key, None));
        } else if value.contains(appdir) {
            let kept: Vec<&str> = value.split(':').filter(|p| !p.is_empty() && !inside(p)).collect();
            let list = value.split(':').all(|p| p.is_empty() || p.starts_with('/'));
            out.push((key, (list && !kept.is_empty()).then(|| kept.join(":"))));
        }
    }
    out
}

#[cfg(windows)]
pub fn is_running() -> bool {
    let out = hidden(Command::new("tasklist").args(["/FI", "IMAGENAME eq Spotify.exe", "/NH", "/FO", "CSV"])).output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains("\"spotify.exe\"")).unwrap_or(false)
}

/// A live process named exactly `spotify`, from `/proc`. Zombies (exited, not yet reaped) don't count.
#[cfg(not(windows))]
pub fn is_running() -> bool {
    std::fs::read_dir("/proc").map(|d| d.flatten().any(|e| std::fs::read_to_string(e.path().join("stat")).is_ok_and(|s| is_live_spotify(&s)))).unwrap_or(false)
}

/// `/proc/<pid>/stat` is `pid (comm) state …`; comm may contain spaces and brackets, so split at the last `)`.
#[cfg_attr(windows, allow(dead_code))]
fn is_live_spotify(stat: &str) -> bool {
    let (Some(a), Some(b)) = (stat.find('('), stat.rfind(')')) else { return false };
    &stat[a + 1..b] == "spotify" && !matches!(stat[b + 1..].trim_start().chars().next(), Some('Z' | 'X' | 'x'))
}

pub fn state() -> State {
    if cdp::port_open(cdp::PORT) {
        State::Connected
    } else if is_running() {
        State::RunningWithoutPort
    } else {
        State::Closed
    }
}

pub fn launch(exe: &Path) -> std::io::Result<()> {
    use std::process::Stdio;
    // Only while Spotify is closed: a running Spotify would write the file again.
    if let Some(r) = crate::detect::Roots::from_env().filter(|_| !is_running()) {
        let _ = keep_devtools(&offline_bnk(&r));
    }
    let (program, args) = launch_command(exe);
    let mut child = host_env(&mut Command::new(program)).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    // On Linux an exited child stays a zombie until it's waited for; this reaps it whenever Spotify exits.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// How to start Spotify with the debugging port: the program itself, or for the Flatpak (#78)
/// `flatpak run com.spotify.Client`, which sets up its sandbox.
fn launch_command(exe: &Path) -> (std::path::PathBuf, Vec<String>) {
    let port = format!("--remote-debugging-port={}", cdp::PORT);
    if is_flatpak_program(exe) {
        ("flatpak".into(), vec!["run".into(), crate::detect::FLATPAK_ID.into(), port])
    } else {
        (exe.to_path_buf(), vec![port])
    }
}

/// The program lies inside a Flatpak installation of Spotify.
pub fn is_flatpak_program(exe: &Path) -> bool {
    let id = std::ffi::OsStr::new(crate::detect::FLATPAK_ID);
    exe.components().collect::<Vec<_>>().windows(2).any(|w| w[0].as_os_str() == "app" && w[1].as_os_str() == id)
}

/// Spotify's cached product state, which holds the devtools switch (#62).
pub fn offline_bnk(r: &crate::detect::Roots) -> std::path::PathBuf {
    r.spotify_cache.join("offline.bnk")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DevTools {
    Off,
    On,
    /// Turned on with `spicetify enable-devtools`, but Spotify has reset one of the two flags since.
    Reset,
}

/// Where `spicetify enable-devtools` writes its two flags ('2' = on, '0' = off), at the same offsets it uses.
fn devtools_offsets(d: &[u8]) -> Option<(usize, usize)> {
    const M: &[u8] = b"app-developer";
    let first = d.windows(M.len()).position(|w| w == M)? + 14;
    let second = d.windows(M.len()).rposition(|w| w == M)? + 15;
    (first != second && second < d.len() && first < d.len()).then_some((first, second))
}

pub fn devtools_state(d: &[u8]) -> Option<DevTools> {
    let (a, b) = devtools_offsets(d)?;
    match (d[a], d[b]) {
        (b'2', b'2') => Some(DevTools::On),
        (b'2', b'0') | (b'0', b'2') => Some(DevTools::Reset),
        (b'0', b'0') => Some(DevTools::Off),
        _ => None,
    }
}

/// Spotify rewrites offline.bnk shortly after it starts and resets one devtools flag, so devtools is gone after the
/// next start (#62). Before every start, Pantry sets that flag again if the other one is still on. Changes only
/// the one byte, in place; anything unexpected leaves the file alone. Returns whether it changed something.
pub fn keep_devtools(bnk: &Path) -> std::io::Result<bool> {
    use std::io::{Seek, SeekFrom, Write};
    let d = std::fs::read(bnk)?;
    if devtools_state(&d) != Some(DevTools::Reset) {
        return Ok(false);
    }
    let (a, b) = devtools_offsets(&d).unwrap();
    let at = if d[a] == b'0' { a } else { b };
    let mut f = std::fs::OpenOptions::new().write(true).open(bnk)?;
    f.seek(SeekFrom::Start(at as u64))?;
    f.write_all(b"2")?;
    Ok(true)
}

/// Waits until the xpui page answers and Spicetify is loaded (after `spicetify apply`).
pub fn wait_ready(timeout: Duration) -> Result<(), String> {
    wait_for(crate::js::READY, timeout).map_err(|_| format!("Spotify started, but Spicetify didn't load within {} s", timeout.as_secs()))
}

/// Waits until the xpui page has loaded, with or without Spicetify.
pub fn wait_page(timeout: Duration) -> Result<(), String> {
    wait_for(crate::js::PAGE_READY, timeout).map_err(|_| format!("Spotify didn't finish loading within {} s", timeout.as_secs()))
}

fn wait_for(expr: &str, timeout: Duration) -> Result<(), ()> {
    let t0 = Instant::now();
    while t0.elapsed() < timeout {
        if let Ok(serde_json::Value::Bool(true)) = cdp::eval_json(cdp::PORT, expr) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(700));
    }
    Err(())
}

/// Is Spicetify running in the page?
pub fn spicetify_loaded() -> bool {
    matches!(cdp::eval_json(cdp::PORT, crate::js::READY), Ok(serde_json::Value::Bool(true)))
}

/// Closes Spotify gracefully and waits for the process to end.
pub fn close(timeout: Duration) -> Result<(), String> {
    if !is_running() {
        return Ok(());
    }
    cdp::browser_close(cdp::PORT).map_err(|e| format!("couldn't ask Spotify to close: {e}"))?;
    let t0 = Instant::now();
    while t0.elapsed() < timeout {
        if !is_running() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Err("Spotify is still running. Exit it via File → Exit, then try again.".into())
}

pub struct CliOutput {
    pub ok: bool,
    pub text: String,
}

/// Runs `spicetify <args>` without a console window.
pub fn spicetify(exe: &Path, args: &[&str]) -> std::io::Result<CliOutput> {
    let o = hidden(host_env(&mut Command::new(exe)).args(args)).output()?;
    let mut text = String::from_utf8_lossy(&o.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&o.stderr));
    Ok(CliOutput { ok: o.status.success(), text: strip_ansi(&text) })
}

pub fn spicetify_version(exe: &Path) -> Option<String> {
    let o = spicetify(exe, &["-v"]).ok()?;
    o.text.lines().map(str::trim).rfind(|l| !l.is_empty()).map(str::to_owned)
}

pub fn strip_ansi(s: &str) -> String {
    let re = regex::Regex::new(r"\x1b\[[0-9;]*[A-Za-z]").unwrap();
    re.replace_all(s, "").into_owned()
}

#[cfg(test)]
mod tests {
    #[test]
    fn strips_colour_codes() {
        assert_eq!(super::strip_ansi("\x1b[1mspicetify v2.46.7\x1b[0m"), "spicetify v2.46.7");
    }

    #[test]
    fn flatpak_starts_through_flatpak_run() {
        let fp = crate::detect::flatpak_program(std::path::Path::new("/var/lib/flatpak"));
        let (prog, args) = super::launch_command(&fp);
        assert_eq!(prog, std::path::PathBuf::from("flatpak"));
        assert_eq!(args, ["run", "com.spotify.Client", "--remote-debugging-port=9222"]);
        let deb = std::path::Path::new("/usr/share/spotify/spotify");
        assert_eq!(super::launch_command(deb), (deb.to_path_buf(), vec!["--remote-debugging-port=9222".to_string()]));
        assert!(!super::is_flatpak_program(std::path::Path::new("/opt/com.spotify.Client/spotify")));
    }

    #[test]
    fn appimage_paths_dont_reach_started_programs() {
        let vars = [
            ("APPDIR", "/tmp/.mount_PantryX"),
            ("APPIMAGE", "/home/a/Pantry.AppImage"),
            ("LD_LIBRARY_PATH", "/tmp/.mount_PantryX/usr/lib:/tmp/.mount_PantryX/usr/lib64"),
            ("XDG_DATA_DIRS", "/tmp/.mount_PantryX/usr/share:/usr/local/share:/usr/share"),
            ("PATH", "/tmp/.mount_PantryX/usr/bin:/usr/bin:/bin"),
            ("GDK_PIXBUF_MODULE_FILE", "/tmp/.mount_PantryX/usr/lib/loaders.cache"),
            ("GTK_THEME", "Adwaita"),
            ("HOME", "/home/a"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()));
        let mut got = super::host_env_changes(vars, "/tmp/.mount_PantryX/");
        got.sort();
        let s = |k: &str, v: Option<&str>| (k.to_string(), v.map(str::to_owned));
        assert_eq!(
            got,
            vec![
                s("APPDIR", None),
                s("APPIMAGE", None),
                s("GDK_PIXBUF_MODULE_FILE", None),
                s("LD_LIBRARY_PATH", None),
                s("PATH", Some("/usr/bin:/bin")),
                s("XDG_DATA_DIRS", Some("/usr/local/share:/usr/share")),
            ]
        );
        // A folder that only starts with the same name isn't inside it.
        let near = super::host_env_changes([("P".to_string(), "/tmp/.mount_PantryX2/bin:/tmp/.mount_PantryX/bin".to_string())], "/tmp/.mount_PantryX");
        assert_eq!(near, vec![s("P", Some("/tmp/.mount_PantryX2/bin"))]);
    }

    use super::{devtools_state, is_live_spotify, keep_devtools, DevTools};

    #[test]
    fn proc_stat_finds_live_spotify_only() {
        assert!(is_live_spotify("592244 (spotify) S 584360 592244"));
        assert!(!is_live_spotify("592244 (spotify) Z 584360 592244"), "a zombie has exited");
        assert!(!is_live_spotify("1 (spotify-launcher) S 0 1"));
        assert!(!is_live_spotify("1 (a) b (spotify) S 0 1"), "comm is everything up to the last bracket");
        assert!(!is_live_spotify("garbage"));
    }

    /// The two places the flags sit in a real offline.bnk (Spotify 1.3.11): XML, then the binary record.
    fn bnk(xml: u8, bin: u8) -> Vec<u8> {
        let mut d = b"head<flags><app-developer>".to_vec();
        d.push(xml);
        d.extend_from_slice(b"</app-developer></flags>middle\x01\rapp-developer\t\x01");
        d.push(bin);
        d.extend_from_slice(b"x\x01 apply");
        d
    }

    #[test]
    fn reads_devtools_flags() {
        assert_eq!(devtools_state(&bnk(b'2', b'2')), Some(DevTools::On));
        assert_eq!(devtools_state(&bnk(b'0', b'0')), Some(DevTools::Off));
        assert_eq!(devtools_state(&bnk(b'2', b'0')), Some(DevTools::Reset));
        assert_eq!(devtools_state(&bnk(b'0', b'2')), Some(DevTools::Reset));
        assert_eq!(devtools_state(&bnk(b'2', b'7')), None);
        assert_eq!(devtools_state(b"no marker here"), None);
        assert_eq!(devtools_state(b"<app-developer>2</app"), None); // only one marker
    }

    #[test]
    fn sets_the_reset_flag_again() {
        let t = tempfile::tempdir().unwrap();
        let f = t.path().join("offline.bnk");
        for (before, after, changed) in [((b'2', b'0'), (b'2', b'2'), true), ((b'0', b'2'), (b'2', b'2'), true), ((b'0', b'0'), (b'0', b'0'), false), ((b'2', b'2'), (b'2', b'2'), false)] {
            std::fs::write(&f, bnk(before.0, before.1)).unwrap();
            assert_eq!(keep_devtools(&f).unwrap(), changed);
            assert_eq!(std::fs::read(&f).unwrap(), bnk(after.0, after.1));
        }
        std::fs::write(&f, b"unknown format").unwrap();
        assert!(!keep_devtools(&f).unwrap());
        assert_eq!(std::fs::read(&f).unwrap(), b"unknown format");
        assert!(keep_devtools(&t.path().join("missing.bnk")).is_err());
    }
}
