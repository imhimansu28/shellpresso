#!/bin/bash
set -euo pipefail
umask 077
cd "$(dirname "$0")/.."
DEST="$HOME/Applications/shellpresso.app"
# Pre-rename install (the app was called shellwithcoffee). Its data folder is
# moved by the app itself on first launch, after a successful install.
LEGACY_DEST="$HOME/Applications/shellwithcoffee.app"
LSREGISTER=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister

check_destination() {
  if [[ -e "$DEST" ]]; then
    ID=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$DEST/Contents/Info.plist" 2>/dev/null || true)
    [[ "$ID" == dev.shellpresso.terminal ]] || { echo 'Refusing to overwrite an unrelated app.' >&2; exit 1; }
  fi
  if pgrep -f "^$DEST/Contents/MacOS/shellpresso( |$)" >/dev/null; then
    echo 'Close shellpresso yourself before updating it; no processes were stopped.' >&2; exit 1
  fi
  if pgrep -f "^$LEGACY_DEST/Contents/MacOS/shellwithcoffee( |$)" >/dev/null; then
    echo 'Close shellwithcoffee (the old name) before installing shellpresso; no processes were stopped.' >&2; exit 1
  fi
}
check_destination
# Installed builds must never inherit the debug/visual-check package profile.
SHELLPRESSO_PROFILE=release ./scripts/package.sh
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
