//! The built-in self-test (#14). The button copies only the summary line and failed checks.

use crate::attribute::{self, Attributor, Candidate, Owner};
use crate::capture::{self, Progress};
use crate::detect::{self, Roots};
use crate::profile::{self, Profile};
use crate::restore::{self, Options};
use crate::{cdp, js, spotify, transfer};
use serde::Serialize;
use std::path::Path;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckResult {
    pub id: usize,
    pub name: String,
    /// "pass", "fail" or "skip".
    pub status: &'static str,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfTest {
    /// The Spicetify Pantry version that ran the test (#51).
    pub version: String,
    pub summary: String,
    /// The summary line plus one line per failed check: what the button copies.
    pub clipboard: String,
    pub results: Vec<CheckResult>,
}

struct T(Vec<CheckResult>);
impl T {
    fn add(&mut self, name: &str, r: Result<String, String>) {
        let (status, detail) = match r {
            Ok(d) => ("pass", d),
            Err(d) => ("fail", d),
        };
        self.0.push(CheckResult { id: self.0.len() + 1, name: name.into(), status, detail });
    }
    fn skip(&mut self, name: &str, why: &str) {
        self.0.push(CheckResult { id: self.0.len() + 1, name: name.into(), status: "skip", detail: why.into() });
    }
}

fn ok_if(cond: bool, yes: impl Into<String>, no: impl Into<String>) -> Result<String, String> {
    if cond { Ok(yes.into()) } else { Err(no.into()) }
}

pub fn run(roots: &Roots, dir: &Path, progress: Progress) -> SelfTest {
    let mut t = T(vec![]);
    let det = detect::detect(roots);

    progress("Checking Spotify and Spicetify…");
    t.add("Spotify (regular installer) found", det.spotify.as_ref().map(|s| format!("{}{}", s.exe.display(), if s.flatpak { " (Flatpak)" } else { "" })).ok_or_else(|| format!("not found at {}", roots.spotify_exe.display())));
    t.add("Spotify version readable", det.spotify.as_ref().and_then(|s| s.version.clone()).ok_or_else(|| "no app.last-launched-version in prefs".into()));
    t.add("Local Storage folder found", det.spotify.as_ref().map(|s| s.local_storage.clone()).filter(|p| p.is_dir()).map(|p| p.display().to_string()).ok_or_else(|| "missing".into()));
    t.add(
        "Not an unsupported install only",
        match (&det.spotify, &det.unsupported_spotify) {
            (None, Some(name)) => Err(format!("only the {name} version is installed; Spicetify needs the regular one")),
            _ => Ok("ok".into()),
        },
    );
    if let Some(s) = &det.spotify {
        t.add("Spicetify can write to Spotify's folder", ok_if(s.writable, "ok", format!("run: {}", s.chmod_commands.join(" && "))));
    }
    t.add("config-xpui.ini found", det.spicetify.as_ref().map(|s| s.ini.display().to_string()).ok_or_else(|| format!("not found in {}", roots.spicetify_userdata.display())));
    let cli = det.spicetify.as_ref().and_then(|s| s.exe.clone());
    t.add("Spicetify CLI runs", cli.as_ref().and_then(|e| spotify::spicetify_version(e)).ok_or_else(|| "spicetify -v failed".into()));
    let bnk = spotify::offline_bnk(roots);
    match std::fs::read(&bnk).ok().map(|d| spotify::devtools_state(&d)) {
        None => t.skip("DevTools flags", "offline.bnk not found (start Spotify once)"),
        Some(None) => t.skip("DevTools flags", "offline.bnk has an unknown layout; Pantry leaves it alone"),
        Some(Some(s)) => t.add("DevTools flags", Ok(match s {
            spotify::DevTools::On => "on",
            spotify::DevTools::Off => "off",
            spotify::DevTools::Reset => "on, reset by Spotify; Pantry turns it back on at the next start",
        }.into())),
    }

    progress("Checking profiles…");
    let probe = dir.join(".pantry-selftest");
    t.add(
        "Profiles folder writable",
        std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&probe, b"x")).and_then(|_| std::fs::remove_file(&probe)).map(|_| dir.display().to_string()).map_err(|e| e.to_string()),
    );
    let tmp = std::env::temp_dir().join(format!("pantry-selftest-{}", std::process::id()));
    let mut p = Profile { format: profile::FORMAT, id: "selftest".into(), ..Default::default() };
    p.storage.local_storage.insert("k".into(), "v ✓".into());
    p.files.insert("Extensions/a.js".into(), capture::file_entry(b"a"));
    t.add("Profile save and load round trip", p.save(&tmp).and_then(|f| Profile::load(&f)).map_err(|e| e.to_string()).and_then(|q| ok_if(q == p, "identical", "differs after loading")));
    let _ = std::fs::remove_dir_all(&tmp);
    let (a, b) = (tmp.join("a"), tmp.join("b"));
    let mut q = Profile { format: profile::FORMAT, id: "2026-01-01_00-00-00".into(), account_hash: Some("h".into()), ..Default::default() };
    q.storage.local_storage.insert("ext:setting".into(), "1".into());
    q.storage.local_storage.insert("spotify:own".into(), "1".into());
    q.spotify_keys.push("spotify:own".into());
    q.ini.raw = "prefs_path = C:\\Users\\someone".into();
    let file = tmp.join("export.json");
    t.add(
        "Export and import round trip",
        q.save(&a).map_err(|e| e.to_string()).and_then(|_| transfer::export(&a, &q.id, &file, false)).and_then(|_| transfer::import(&b, &file, chrono::Utc::now())).and_then(|i| {
            let back = Profile::load(&b.join(format!("{}.json", i.id))).map_err(|e| e.to_string())?;
            ok_if(!i.already_there && Profile { imported_at: None, ..back } == q, "identical after import", "differs after import")
        }),
    );
    t.add(
        "Shared export leaves out private data",
        transfer::export(&a, &q.id, &file, true).and_then(|_| std::fs::read_to_string(&file).map_err(|e| e.to_string())).and_then(|text| {
            ok_if(!text.contains("spotify:own") && !text.contains("someone") && !text.contains("\"h\"") && text.contains("ext:setting"), "no Spotify keys, account hash or paths", "private data in the shared file")
        }),
    );
    let _ = std::fs::remove_dir_all(&tmp);
    let cet = chrono::FixedOffset::east_opt(3600).unwrap();
    let at = chrono::DateTime::parse_from_rfc3339("2026-11-27T09:10:04Z").unwrap();
    let local_now = profile::new_id(&chrono::Local::now());
    t.add(
        "Profile names in local time",
        ok_if(
            profile::new_id(&at.with_timezone(&cet)) == "2026-11-27_10-10-04" && profile::valid_id(&local_now) && profile::id_base(&local_now) == Some(local_now.as_str()),
            format!("09:10:04 UTC at +01:00 → 2026-11-27_10-10-04; now → {local_now}"),
            "wrong id format",
        ),
    );
    let mig = tmp.join("migrate");
    let old = Profile { format: profile::FORMAT, id: "2026-11-27T09-10-04Z".into(), created_at: "2026-11-27T09:10:04+00:00".into(), ..Default::default() };
    t.add(
        "Old UTC profile names converted",
        old.save(&mig).map_err(|e| e.to_string()).and_then(|_| {
            Profile { id: "2026-11-27_10-10-04".into(), ..old.clone() }.save(&mig).map_err(|e| e.to_string())?;
            let moved = profile::migrate(&mig, &cet);
            let ids: Vec<String> = profile::list(&mig).into_iter().map(|s| s.id).collect();
            ok_if(
                moved.len() == 1 && moved[0].1 == "2026-11-27_10-10-04-2" && ids.len() == 2 && !mig.join("2026-11-27T09-10-04Z.json").exists(),
                "2026-11-27T09-10-04Z → 2026-11-27_10-10-04-2 (the plain name was taken)",
                format!("got {moved:?}, listed {ids:?}"),
            )
        }),
    );
    let ren = tmp.join("rename");
    let named = Profile { id: "2026-11-27_10-10-04".into(), ..old.clone() };
    t.add(
        "Rename profiles",
        named.save(&ren).map_err(|e| e.to_string()).and_then(|_| {
            let set = profile::rename(&ren, &named.id, "  Laptop   setup ")?;
            let listed = profile::list(&ren).first().and_then(|s| s.name.clone());
            let file = ren.join("named.json");
            transfer::export(&ren, &named.id, &file, false)?;
            let travels = std::fs::read_to_string(&file).map_err(|e| e.to_string())?.contains("\"name\": \"Laptop setup\"");
            let too_long = profile::rename(&ren, &named.id, &"x".repeat(profile::NAME_MAX + 1)).is_err();
            let cleared = profile::rename(&ren, &named.id, "")?;
            let mut v = serde_json::to_value(&named).map_err(|e| e.to_string())?;
            v.as_object_mut().unwrap().remove("name");
            let old_loads = serde_json::from_value::<Profile>(v).is_ok_and(|p| p.name.is_none());
            ok_if(
                set.as_deref() == Some("Laptop setup") && listed == set && travels && too_long && cleared.is_none() && old_loads,
                "set, tidied, exported, length limit, cleared, old profiles load",
                format!("set {set:?}, listed {listed:?}, in export {travels}, limit {too_long}, cleared {cleared:?}, old loads {old_loads}"),
            )
        }),
    );
    let (old_dir, new_dir) = (tmp.join("Pantry"), tmp.join("Spicetify Pantry"));
    t.add(
        "Old data folder moved, clash keeps both",
        old.save(&new_dir.join("profiles")).and_then(|_| Profile { shared: true, ..old.clone() }.save(&old_dir.join("profiles"))).map_err(|e| e.to_string()).and_then(|_| {
            let n = profile::move_data_dir(&old_dir, &new_dir);
            let ids: Vec<String> = profile::list(&new_dir.join("profiles")).into_iter().map(|s| s.id).collect();
            ok_if(n == 1 && ids.len() == 2 && !old_dir.exists(), "Pantry → Spicetify Pantry, both copies kept", format!("moved {n}, listed {ids:?}, old folder left: {}", old_dir.exists()))
        }),
    );
    let _ = std::fs::remove_dir_all(&tmp);
    progress("Checking for updates…");
    t.add("Updater key", crate::update::pubkey_ok());
    match crate::update::check_feed(env!("CARGO_PKG_VERSION")) {
        crate::update::FeedCheck::Ok(d) => t.add("Update feed", Ok(d)),
        crate::update::FeedCheck::Bad(d) => t.add("Update feed", Err(d)),
        crate::update::FeedCheck::Skip(d) => t.skip("Update feed", &d),
    }
    t.add("SHA-256", ok_if(capture::sha256_hex(b"abc") == "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", "known vector matches", "wrong digest"));

    let mut bad = vec![];
    let list = profile::list(dir);
    for s in &list {
        match Profile::load(&dir.join(format!("{}.json", s.id))) {
            Err(e) => bad.push(format!("{}: {e}", s.id)),
            Ok(q) => {
                if !q.ungrouped_keys().is_empty() {
                    bad.push(format!("{}: {} keys in no group", q.id, q.ungrouped_keys().len()));
                }
                for (rel, f) in &q.files {
                    if capture::decode_file(f).map(|b| capture::sha256_hex(&b)) != Some(f.sha256.clone()) {
                        bad.push(format!("{}: {rel} checksum", q.id));
                    }
                }
            }
        }
    }
    t.add("Saved profiles intact", ok_if(bad.is_empty(), format!("{} profiles, files and key groups verified", list.len()), bad.join("; ")));

    let km = attribute::keymap();
    t.add("Key map has my extensions", ok_if(["gradient-progress-bar", "gradient-connect-bar", "gradient-bars"].iter().all(|k| km.extensions.contains_key(*k)), format!("{} entries", km.extensions.len()), "entries missing"));
    let c = vec![Candidate { id: "x".into(), source: "gradientBars.js".into(), code: Some("'catjam-settings.'".into()) }];
    let a = Attributor { keymap: &km, candidates: &c, username: None };
    t.add(
        "Key attribution rules",
        ok_if(
            a.owner_of_key("gpb:settings") == Owner::Extensions(vec!["x".into()])
                && a.owner_of_key("catjam-settings.x") == Owner::Extensions(vec!["x".into()])
                && a.owner_of_key("ES|1") == Owner::Spotify
                && a.owner_of_key("abcdefghijklmnopqrstuvwxy:x") == Owner::Spotify
                && a.owner_of_key("nobody") == Owner::Unassigned,
            "key map, scan, Spotify and unassigned",
            "a rule gave the wrong owner",
        ),
    );
    let mut rp = Profile::default();
    rp.storage.local_storage.insert("ES|1".into(), "x".into());
    rp.storage.local_storage.insert("ext".into(), "x".into());
    rp.spotify_keys.push("ES|1".into());
    let sel = restore::select(&rp, &Options { include_spotify: true, ..Default::default() }, "indexeddb", true);
    t.add("Telemetry is never restored", ok_if(!sel.local_storage.contains_key("ES|1") && sel.local_storage.contains_key("ext"), "ok", "ES| key selected"));
    t.add("LevelDB read-only decode", leveldb_fixture());
    t.add("Spicetify installer", installer_fixture());

    progress("Checking the connection to Spotify…");
    match spotify::state() {
        spotify::State::RunningWithoutPort => {
            for n in ["Spotify connection", "Page round trip", "Capture script", "Marketplace storage"] {
                t.skip(n, "Spotify runs without Pantry's connection; exit it and run the self-test again");
            }
        }
        _ => match capture::connect(&det, progress) {
            Err(e) => {
                t.add("Spotify connection", Err(e.to_string()));
                for n in ["Page round trip", "Capture script", "Marketplace storage"] {
                    t.skip(n, "no connection");
                }
            }
            Ok(()) => {
                t.add("Spotify connection", ok_if(spotify::spicetify_loaded(), "Spicetify loaded", "Spotify runs, but Spicetify isn't applied (run spicetify apply)"));
                t.add(
                    "Page round trip",
                    cdp::eval_json(cdp::PORT, &js::selftest_roundtrip("pantry:selftest")).map_err(|e| e.to_string()).and_then(|v| {
                        ok_if(v["codec"] == true && v["wrote"] == true && v["removed"] == true, "codec, write and cleanup ok", v.to_string())
                    }),
                );
                t.add(
                    "Capture script",
                    cdp::eval_json(cdp::PORT, &js::capture()).map_err(|e| e.to_string()).and_then(|v| {
                        let l = capture::parse_live(&v);
                        ok_if(!l.local_storage.is_empty() && !l.local_storage.contains_key("pantry:selftest"), format!("{} keys, {} databases", l.local_storage.len(), l.indexed_db.len()), "no keys or leftover self-test key")
                    }),
                );
                t.add("Marketplace storage", cdp::eval_json(cdp::PORT, js::MARKETPLACE_STATE).map_err(|e| e.to_string()).map(|v| if v["indexedDb"] == true { "IndexedDB".to_string() } else if v["legacyKeys"] == true { "localStorage (old Marketplace)".to_string() } else { "no Marketplace data".to_string() }));
            }
        },
    }

    let pass = t.0.iter().filter(|r| r.status == "pass").count();
    let skip = t.0.iter().filter(|r| r.status == "skip").count();
    let total = t.0.len() - skip;
    let mut summary = format!("[pantry] v{} self-test: {pass}/{total} passed", env!("CARGO_PKG_VERSION"));
    if skip > 0 {
        summary.push_str(&format!(", {skip} skipped"));
    }
    let mut clipboard = summary.clone();
    for r in t.0.iter().filter(|r| r.status == "fail") {
        clipboard.push_str(&format!("\n#{} {}: {}", r.id, r.name, r.detail));
    }
    SelfTest { version: env!("CARGO_PKG_VERSION").into(), summary, clipboard, results: t.0 }
}

fn leveldb_fixture() -> Result<String, String> {
    use rusty_leveldb::{Options, DB};
    let dir = std::env::temp_dir().join(format!("pantry-selftest-ldb-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    {
        let mut db = DB::open(&dir, Options::default()).map_err(|e| e.to_string())?;
        db.put(b"_https://xpui.app.spotify.com\0\x01gpb:settings", b"\x01{}").map_err(|e| e.to_string())?;
        db.flush().map_err(|e| e.to_string())?;
    }
    let r = crate::leveldb::read_local_storage(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    let m = r?;
    ok_if(m.get("gpb:settings").map(String::as_str) == Some("{}"), "decoded from a copy", format!("got {m:?}"))
}

/// The offline parts of installing Spicetify (#36): picking the download, unpacking it, merging PATH.
#[cfg(windows)]
fn installer_fixture() -> Result<String, String> {
    use crate::install;
    let rel = serde_json::json!({ "tag_name": "v2.42.1", "assets": [{ "name": format!("spicetify-2.42.1-windows-{}.zip", install::arch()), "browser_download_url": "https://x/z" }] });
    let (v, url) = install::asset_url(&rel, install::arch())?;
    let dir = std::env::temp_dir().join(format!("pantry-selftest-install-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let n = install::unpack(&install::sample_zip(), &dir);
    let exe = dir.join("spicetify.exe").is_file();
    let _ = std::fs::remove_dir_all(&dir);
    let n = n?;
    let path = install::merged_path(r"C:\old\spicetify-cli;C:\bin", r"C:\sp", r"C:\old\spicetify-cli");
    ok_if(
        v == "2.42.1" && url == "https://x/z" && n == 2 && exe && path.as_deref() == Some(r"C:\bin;C:\sp"),
        format!("{} download picked, unpacked, PATH merged", install::arch()),
        format!("version {v}, url {url}, files {n}, exe {exe}, PATH {path:?}"),
    )
}

/// The offline parts of installing Spicetify on Linux: picking the download, unpacking it with its executable
/// bit, the shell startup file that gets the PATH line.
#[cfg(not(windows))]
fn installer_fixture() -> Result<String, String> {
    use crate::install;
    use std::os::unix::fs::PermissionsExt;
    let name = install::asset_name("2.46.7", install::arch());
    let rel = serde_json::json!({ "tag_name": "v2.46.7", "assets": [{ "name": name, "browser_download_url": "https://x/t" }] });
    let (v, url) = install::asset_url(&rel, install::arch())?;
    let dir = std::env::temp_dir().join(format!("pantry-selftest-install-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let n = install::unpack_tar(&install::sample_tar(), &dir);
    let exe = std::fs::metadata(dir.join(crate::detect::CLI)).is_ok_and(|m| m.permissions().mode() & 0o100 != 0);
    let _ = std::fs::remove_dir_all(&dir);
    let n = n?;
    let rc = install::shell_rc("/usr/bin/zsh", Path::new("/home/a"), None, Path::new("/home/a/.spicetify"));
    let rc_ok = rc.len() == 1 && rc[0].0 == Path::new("/home/a/.zshrc") && rc[0].1 == "export PATH=$PATH:/home/a/.spicetify";
    ok_if(
        v == "2.46.7" && url == "https://x/t" && n == 2 && exe && rc_ok,
        format!("{name} picked, unpacked executable, PATH line for zsh"),
        format!("version {v}, url {url}, files {n}, executable {exe}, zshrc {rc:?}"),
    )
}
