#!/bin/bash
set -euo pipefail
umask 077
cd "$(dirname "$0")/.."
DEST="$HOME/Applications/shellpresso.app"
# Pre-rename install (the app was called shellwithcoffee). Its data folder is
# moved by the app itself on first launch, after a successful install.
LEGACY_DEST="$HOME/Applications/shellwithcoffee.app"
LSREGISTER=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister

# The one-shot updater installs an already-tested release without rebuilding
# after its host terminal exits. Pin that exact executable; default installs build.
EXPECTED_SHA=""
if [[ $# -gt 0 ]]; then
  if [[ $# -ne 2 || "$1" != --verified-package || ! "$2" =~ ^[0-9a-f]{64}$ ]]; then
    echo 'Usage: scripts/install.sh [--verified-package SHA256]' >&2; exit 2
  fi
  EXPECTED_SHA="$2"
fi

check_destination() {
  if [[ -e "$DEST" ]]; then
    ID=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$DEST/Contents/Info.plist" 2>/dev/null || true)
    [[ "$ID" == dev.shellpresso.terminal ]] || { echo 'Refusing to overwrite an unrelated app.' >&2; exit 1; }
  fi
  # macOS can expose the executable in `comm` even when pgrep -f cannot
  # recover its argv. Fail closed if the process list cannot be read.
  local processes
  processes=$(ps -axo comm=) || { echo 'Could not check running apps; refusing to install.' >&2; exit 1; }
  if grep -Fxq "$DEST/Contents/MacOS/shellpresso" <<< "$processes"; then
    echo 'Close shellpresso yourself before updating it; no processes were stopped.' >&2; exit 75
  fi
  if grep -Fxq "$LEGACY_DEST/Contents/MacOS/shellwithcoffee" <<< "$processes"; then
    echo 'Close shellwithcoffee (the old name) before installing shellpresso; no processes were stopped.' >&2; exit 75
  fi
}
check_destination
# Installed builds must never inherit the debug/visual-check package profile.
if [[ -z "$EXPECTED_SHA" ]]; then
  SHELLPRESSO_PROFILE=release ./scripts/package.sh
fi
mkdir -p "$HOME/Applications"
STAGING=$(mktemp -d "$HOME/Applications/.shellpresso-install.XXXXXX")
cleanup() {
  # Restore the previous bundle if the final rename failed.
  if [[ ! -e "$DEST" && -d "$STAGING/previous.app" ]]; then
    mv "$STAGING/previous.app" "$DEST"
  fi
  rm -rf "$STAGING"
}
trap cleanup EXIT
# Verify the replacement before touching the installed bundle.
ditto dist/shellpresso.app "$STAGING/shellpresso.app"
codesign --verify --deep --strict "$STAGING/shellpresso.app"
if [[ -n "$EXPECTED_SHA" ]]; then
  ACTUAL_SHA=$(shasum -a 256 "$STAGING/shellpresso.app/Contents/MacOS/shellpresso" | awk '{print $1}')
  [[ "$ACTUAL_SHA" == "$EXPECTED_SHA" ]] || { echo 'Packaged binary does not match the verified SHA-256; nothing installed.' >&2; exit 1; }
fi
check_destination
# No backup is kept: the previous bundle is only held in staging so a failed
# final rename can be rolled back, and is deleted with staging on success.
if [[ -e "$DEST" ]]; then
  "$LSREGISTER" -u "$DEST" || true
  mv "$DEST" "$STAGING/previous.app"
fi
mv "$STAGING/shellpresso.app" "$DEST"
/usr/bin/touch "$DEST"
# Only the canonical installed copy should be registered as a launch target.
"$LSREGISTER" -u "$PWD/dist/shellpresso.app" || true
"$LSREGISTER" -f "$DEST"
# Remove the pre-rename bundle (app data lives outside it). Only our own app.
if [[ -d "$LEGACY_DEST" ]]; then
  ID=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$LEGACY_DEST/Contents/Info.plist" 2>/dev/null || true)
  if [[ "$ID" == dev.shellwithcoffee.terminal ]]; then
    "$LSREGISTER" -u "$LEGACY_DEST" || true
    rm -rf "$LEGACY_DEST"
    echo "Removed old app: $LEGACY_DEST"
  fi
fi
echo "Installed: $DEST"
