#!/usr/bin/env bash
# The checks CI runs. Run before every push: ./verify.sh
# CI calls this too, so both stay identical.
# The Rust tests run for both targets, Windows and Linux (#75):
#   from WSL: natively for Linux, then cargo-xwin cross-builds the Windows ones and scripts/win-runner.sh runs them
#   on the CI runners (Windows, Ubuntu): plain cargo test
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
step cargo test
if [[ $(uname -s) == Linux && -z ${CI:-} ]]; then
    CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER=../scripts/win-runner.sh \
        step cargo xwin test --target x86_64-pc-windows-msvc
fi

printf '{"verify":"spicetify-pantry","ok":true,"secs":%d}\n' "$(( $(date +%s) - start ))"
