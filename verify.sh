#!/usr/bin/env bash
# The checks CI runs. Run before every push: ./verify.sh
# CI calls this too, so both stay identical.
# The Rust tests always run as Windows binaries, the app's real target:
#   from WSL: cargo-xwin cross-builds them, scripts/win-runner.sh runs them
#   on the Windows CI runner: plain cargo test
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
start=$(date +%s)
step() { printf '\n== %s\n' "$*"; "$@"; }

[[ -d node_modules ]] || step npm ci
step npm run build

# ROADMAP.md ticks match the issues (needs gh, signed in, and network)
py=$(command -v python3 || command -v python)
step "$py" scripts/roadmap-check.py --self-test
step "$py" scripts/roadmap-check.py

cd src-tauri
if [[ $(uname -s) == Linux ]]; then
    CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER=../scripts/win-runner.sh \
        step cargo xwin test --target x86_64-pc-windows-msvc
else
    step cargo test
fi

printf '{"verify":"spicetify-pantry","ok":true,"secs":%d}\n' "$(( $(date +%s) - start ))"
