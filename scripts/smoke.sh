#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
APP="${1:-$PWD/dist/shellpresso.app}"
[[ -x "$APP/Contents/MacOS/shellpresso" ]] || { echo 'Package the app first.' >&2; exit 1; }
umask 077
# The binary validates this empty, private root and creates all trusted fixtures
# itself before loading settings or starting a shell. Never reuse live overrides.
ROOT=$(mktemp -d "$(cd /tmp && pwd -P)/shellpresso-smoke.XXXXXX")
trap 'rm -rf "$ROOT"' EXIT
mkdir -p .build
unset SHELLPRESSO_NVIM_BIN
if [[ "${SHELLPRESSO_NVIM_SMOKE:-0}" == 1 ]]; then
  export SHELLPRESSO_NVIM_BIN
  SHELLPRESSO_NVIM_BIN=$(command -v nvim)
fi
SHELLPRESSO_SMOKE_ROOT="$ROOT" SHELLPRESSO_DATA_DIR="$ROOT/data" ZDOTDIR="$ROOT/zsh" \
  "$APP/Contents/MacOS/shellpresso" --smoke-test > .build/smoke.log 2>&1
if [[ ! -f "$ROOT/data/smoke-result.txt" ]]; then tail -60 .build/smoke.log; exit 1; fi
cp "$ROOT/data/smoke-result.txt" .build/smoke-result.txt
# Optional GPUI visual-check feature exports the real chrome without screen capture.
find "$ROOT/data" -maxdepth 1 -name 'ui-*.png' -exec cp {} .build/ \;
cat .build/smoke-result.txt; echo
grep -q '^PASS:' .build/smoke-result.txt
