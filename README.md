# Spicetify Pantry

Spicetify forgets. Pantry doesn't.

![Spicetify Pantry](assets/screenshots/main-window.png)

Spicetify Pantry backs up and restores Spicetify extensions **and their settings** from outside Spotify, so nothing is lost when Spotify updates, Spicetify breaks or Spicetify is removed. Spicetify's own backup keeps the extension list, but Marketplace installs and every extension setting live only inside Spotify's browser storage. Pantry backs those up too.

## Download

Get the latest installer from [Releases](https://github.com/VoidCrowned/spicetify-pantry/releases/latest). Pantry updates itself after that.

- **Windows:** `…_x64-setup.exe`. Needs the regular Spotify installer (not the Microsoft Store version). Pantry isn't code-signed, so SmartScreen asks first (More info → Run anyway), and Smart App Control blocks it.
- **Linux:** Ubuntu 22.04, Linux Mint 21 or newer, and similar. Needs Spotify's own `.deb` from [spotify.com](https://www.spotify.com/download/linux/) or the Flatpak (`com.spotify.Client`, for example from Linux Mint's Software Manager); Snap isn't supported. Spicetify has to be able to write to Spotify's program folder once; Pantry shows the command and copies it for you.
  - `…_amd64.deb`: `sudo apt install ./Spicetify-Pantry_<version>_amd64.deb`, then start it from the app menu.
  - `…_amd64.AppImage`: `chmod +x Spicetify-Pantry_<version>_amd64.AppImage`, then run it. Ubuntu 24.04 and newer need `sudo apt install libfuse2t64` first.

Pantry can install Spicetify if it's missing.

## Use

- **Start Spotify** opens Spotify through Pantry, then **Back up Spicetify** saves a profile.
- **Restore** puts a profile back, after saving your current setup first.
- **Export** / **Import** move a profile to another PC.

Profiles stay in `%APPDATA%\Spicetify Pantry\profiles` (Windows) or `~/.local/share/spicetify-pantry/profiles` (Linux). They can contain API tokens that extensions store, so think before sharing one.

## Building

From WSL or Ubuntu: `npm install`, then `scripts/build-win.sh` (Windows installer, cross-built) or `scripts/build-linux.sh` (`.deb`, for local tests). Release builds for Linux (`.deb` and AppImage) come from the `Linux build` workflow on Ubuntu 22.04, so they run on older systems too; `scripts/release.sh <notes.md>` starts it, builds for Windows and publishes a release. The workflow needs the updater key as the `TAURI_SIGNING_PRIVATE_KEY` secret. `pantry --cli self-test <out.json>` runs the self-test without the window.

## Licence
Copyright © 2026 VoidCrowned. This program is free software. It comes without any warranty, to the extent permitted by applicable law. You can redistribute it and/or modify it under the terms of the Do What The Fuck You Want To Public License, Version 2, as published by Sam Hocevar. See [LICENSE](LICENSE) or http://www.wtfpl.net/ for more details.
