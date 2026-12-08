#!/usr/bin/env bash
# Publishes the version in tauri.conf.json as a GitHub Release; installed copies update to it (#39).
# Usage: scripts/release.sh <notes.md>   (Markdown, shown on GitHub and in the app's "What's new")
set -euo pipefail
cd "$(dirname "$0")/.."
die() { echo "release: $*" >&2; exit 1; }

notes=${1:-}
[ -n "$notes" ] && [ -s "$notes" ] || die "usage: scripts/release.sh <notes.md> (the notes file must not be empty)"
[ "$(git branch --show-current)" = main ] || die "not on main"
git fetch -q origin main
[ -z "$(git status --porcelain)" ] || die "uncommitted changes"
[ "$(git rev-parse HEAD)" = "$(git rev-parse origin/main)" ] || die "main isn't the same as origin/main"

v=$(node -p "require('./src-tauri/tauri.conf.json').version")
tag="v$v"
[ -z "$(git ls-remote --tags origin "refs/tags/$tag")" ] || die "$tag already exists; bump the version first"

scripts/build-win.sh
scripts/build-linux.sh
win_src="src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis/Spicetify Pantry_${v}_x64-setup.exe"
deb_src="src-tauri/target/release/bundle/deb/Spicetify Pantry_${v}_amd64.deb"
for f in "$win_src" "$deb_src"; do
  [ -f "$f" ] && [ -f "$f.sig" ] || die "installer or signature missing: $f"
done

# GitHub turns spaces in asset names into dots, so name them without any.
win="Spicetify-Pantry_${v}_x64-setup.exe"
deb="Spicetify-Pantry_${v}_amd64.deb"
out=$(mktemp -d)
cp "$win_src" "$out/$win"
cp "$win_src.sig" "$out/$win.sig"
cp "$deb_src" "$out/$deb"
cp "$deb_src.sig" "$out/$deb.sig"
base="https://github.com/VoidCrowned/spicetify-pantry/releases/download/$tag"
# Windows keeps the plain key; the Linux .deb build looks up linux-x86_64-deb first.
python3 -I - "$v" "$notes" "$base" "$out" "$win" "$deb" > "$out/latest.json" <<'PY'
import datetime, json, sys
v, notes, base, out, win, deb = sys.argv[1:]
entry = lambda a: {"signature": open(f"{out}/{a}.sig").read().strip(), "url": f"{base}/{a}"}
print(json.dumps({
    "version": v,
    "notes": open(notes, encoding="utf-8").read().strip(),
    "pub_date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "platforms": {"windows-x86_64": entry(win), "linux-x86_64-deb": entry(deb)},
}, indent=2, ensure_ascii=False))
PY

gh release create "$tag" --target main --title "Spicetify Pantry $v" --notes-file "$notes" \
  "$out/$win" "$out/$win.sig" "$out/$deb" "$out/$deb.sig" "$out/latest.json"

# The feed installed copies read must now point at this release.
feed=$(curl -fsSL https://github.com/VoidCrowned/spicetify-pantry/releases/latest/download/latest.json)
[ "$(printf '%s' "$feed" | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["version"])')" = "$v" ] || die "the feed doesn't show $v yet"
echo "released $tag: https://github.com/VoidCrowned/spicetify-pantry/releases/tag/$tag"
echo "installers: $win_src, $deb_src"
