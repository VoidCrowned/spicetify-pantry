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

# Linux builds come from GitHub Actions on Ubuntu 22.04, so they run on older glibc too (#77). The job runs
# while Windows builds here.
head=$(git rev-parse HEAD)
since=$(date -u +%Y-%m-%dT%H:%M:%SZ)
gh workflow run linux-build.yml --ref main
run=""
for _ in $(seq 30); do
  run=$(gh run list --workflow linux-build.yml --branch main --event workflow_dispatch --limit 5 \
    --json databaseId,headSha,createdAt \
    --jq "[.[] | select(.headSha == \"$head\" and .createdAt >= \"$since\")][0].databaseId // empty")
  [ -n "$run" ] && break
  sleep 2
done
[ -n "$run" ] || die "the Linux build didn't start"
echo "Linux build: https://github.com/VoidCrowned/spicetify-pantry/actions/runs/$run"

scripts/build-win.sh
win_src="src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis/Spicetify Pantry_${v}_x64-setup.exe"
[ -f "$win_src" ] && [ -f "$win_src.sig" ] || die "installer or signature missing: $win_src"

gh run watch "$run" --exit-status > /dev/null || die "the Linux build failed: https://github.com/VoidCrowned/spicetify-pantry/actions/runs/$run"
linux=$(mktemp -d)
gh run download "$run" --name linux-bundles --dir "$linux"
deb_src="$linux/Spicetify Pantry_${v}_amd64.deb"
img_src="$linux/Spicetify Pantry_${v}_amd64.AppImage"
for f in "$deb_src" "$img_src"; do
  [ -f "$f" ] && [ -f "$f.sig" ] || die "Linux build or signature missing: $f"
done

# GitHub turns spaces in asset names into dots, so name them without any.
win="Spicetify-Pantry_${v}_x64-setup.exe"
deb="Spicetify-Pantry_${v}_amd64.deb"
img="Spicetify-Pantry_${v}_amd64.AppImage"
out=$(mktemp -d)
for pair in "$win_src|$win" "$deb_src|$deb" "$img_src|$img"; do
  cp "${pair%%|*}" "$out/${pair#*|}"
  cp "${pair%%|*}.sig" "$out/${pair#*|}.sig"
done
chmod +x "$out/$img"
base="https://github.com/VoidCrowned/spicetify-pantry/releases/download/$tag"
# Windows keeps the plain key; Linux builds look up linux-x86_64-<bundle> first.
python3 -I - "$v" "$notes" "$base" "$out" "$win" "$deb" "$img" > "$out/latest.json" <<'PY'
import datetime, json, sys
v, notes, base, out, win, deb, img = sys.argv[1:]
entry = lambda a: {"signature": open(f"{out}/{a}.sig").read().strip(), "url": f"{base}/{a}"}
print(json.dumps({
    "version": v,
    "notes": open(notes, encoding="utf-8").read().strip(),
    "pub_date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "platforms": {"windows-x86_64": entry(win), "linux-x86_64-deb": entry(deb), "linux-x86_64-appimage": entry(img)},
}, indent=2, ensure_ascii=False))
PY

gh release create "$tag" --target main --title "Spicetify Pantry $v" --notes-file "$notes" \
  "$out/$win" "$out/$win.sig" "$out/$deb" "$out/$deb.sig" "$out/$img" "$out/$img.sig" "$out/latest.json"

# The feed installed copies read must now point at this release.
feed=$(curl -fsSL https://github.com/VoidCrowned/spicetify-pantry/releases/latest/download/latest.json)
[ "$(printf '%s' "$feed" | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["version"])')" = "$v" ] || die "the feed doesn't show $v yet"
echo "released $tag: https://github.com/VoidCrowned/spicetify-pantry/releases/tag/$tag"
echo "installers: $out"
