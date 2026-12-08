# Spicetify Pantry

Spicetify forgets. Pantry doesn't.

![Spicetify Pantry](assets/screenshots/main-window.png)

Spicetify Pantry backs up and restores Spicetify extensions **and their settings** from outside Spotify, so nothing is lost when Spotify updates, Spicetify breaks or Spicetify is removed. Spicetify's own backup keeps the extension list, but Marketplace installs and every extension setting live only inside Spotify's browser storage. Pantry backs those up too.

## Download

Get the latest installer from [Releases](https://github.com/VoidCrowned/spicetify-pantry/releases/latest). Pantry updates itself after that.

- **Windows:** `…_x64-setup.exe`. Needs the regular Spotify installer (not the Microsoft Store version). Pantry isn't code-signed, so SmartScreen asks first (More info → Run anyway), and Smart App Control blocks it.
- **Linux (Ubuntu):** `…_amd64.deb`, installed with `sudo apt install ./Spicetify-Pantry_<version>_amd64.deb`. Needs Spotify's own `.deb` from [spotify.com](https://www.spotify.com/download/linux/) (Snap and Flatpak aren't supported yet). Spicetify has to be able to write to `/usr/share/spotify` once; Pantry shows the command and copies it for you.

Pantry can install Spicetify if it's missing.

## Use

- **Start Spotify** opens Spotify through Pantry, then **Back up Spicetify** saves a profile.
- **Restore** puts a profile back, after saving your current setup first.
- **Export** / **Import** move a profile to another PC.

Profiles stay in `%APPDATA%\Spicetify Pantry\profiles` (Windows) or `~/.local/share/spicetify-pantry/profiles` (Linux). They can contain API tokens that extensions store, so think before sharing one.

## Building

From WSL or Ubuntu: `npm install`, then `scripts/build-win.sh` (Windows installer, cross-built) or `scripts/build-linux.sh` (`.deb`). `scripts/release.sh <notes.md>` builds both and publishes a release. `pantry --cli self-test <out.json>` runs the self-test without the window.

## Licence
Copyright © 2026 VoidCrowned. This program is free software. It comes without any warranty, to the extent permitted by applicable law. You can redistribute it and/or modify it under the terms of the Do What The Fuck You Want To Public License, Version 2, as published by Sam Hocevar. See [LICENSE](LICENSE) or http://www.wtfpl.net/ for more details.
