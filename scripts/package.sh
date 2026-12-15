#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
PROFILE="${SHELLPRESSO_PROFILE:-release}"
# Explicit Cargo profile arguments take precedence over the packaging default.
PROFILE_ARGS=()
for arg in "$@"; do
  case "$arg" in
    --release|-r|--profile|--profile=*) PROFILE_ARGS=(explicit); break ;;
  esac
done
if [[ ${#PROFILE_ARGS[@]} == 0 ]]; then
  case "$PROFILE" in
    release) PROFILE_ARGS=(--release) ;;
    debug|dev) PROFILE_ARGS=() ;;
    *) PROFILE_ARGS=(--profile "$PROFILE") ;;
  esac
else
  PROFILE_ARGS=()
fi
mkdir -p .build
ARTIFACTS=$(mktemp "$PWD/.build/cargo-artifacts.XXXXXX")
trap 'rm -f "$ARTIFACTS"' EXIT
SHELLPRESSO_BUILD_ARTIFACTS="$ARTIFACTS" ./scripts/build.sh --locked ${PROFILE_ARGS[@]+"${PROFILE_ARGS[@]}"} "$@"
# Swift/Foundation is already required for the bundle icon. Parse Cargo's JSON
# instead of assuming target-dir, target triple, or custom profile locations.
EXECUTABLE=$(swift - "$ARTIFACTS" "$PWD/Cargo.toml" <<'SWIFT'
import Foundation
let arguments = CommandLine.arguments
let manifest = URL(fileURLWithPath: arguments[2]).standardizedFileURL.resolvingSymlinksInPath().path
let lines = try String(contentsOfFile: arguments[1], encoding: .utf8).split(separator: "\n")
var executables = Set<String>()
var finished = false
for line in lines {
    guard let message = try JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any] else { continue }
    if message["reason"] as? String == "build-finished" {
        finished = message["success"] as? Bool == true
    }
    guard message["reason"] as? String == "compiler-artifact",
          let target = message["target"] as? [String: Any],
          target["name"] as? String == "shellpresso",
          (target["kind"] as? [String]) == ["bin"],
          let profile = message["profile"] as? [String: Any],
          profile["test"] as? Bool == false,
          let artifactManifest = message["manifest_path"] as? String,
          URL(fileURLWithPath: artifactManifest).standardizedFileURL.resolvingSymlinksInPath().path == manifest,
          let executable = message["executable"] as? String else { continue }
    executables.insert(executable)
}
guard finished, executables.count == 1, let executable = executables.first,
      executable.hasPrefix("/"), FileManager.default.isExecutableFile(atPath: executable) else {
    FileHandle.standardError.write(Data("Expected exactly one shellpresso executable from this successful Cargo build.\n".utf8))
    exit(1)
}
print(executable)
SWIFT
)
APP="$PWD/dist/shellpresso.app"
# Rebuild the bundle from scratch so files dropped from packaging never linger.
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$EXECUTABLE" "$APP/Contents/MacOS/shellpresso"
VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
[[ -n "$VERSION" ]] || { echo 'Could not read the package version from Cargo.toml.' >&2; exit 1; }
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>shellpresso</string>
<key>CFBundleDisplayName</key><string>shellpresso</string>
<key>CFBundleIdentifier</key><string>dev.shellpresso.terminal</string>
<key>CFBundleExecutable</key><string>shellpresso</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$VERSION</string>
<key>CFBundleVersion</key><string>1</string>
<key>CFBundleIconFile</key><string>AppIcon</string>
<key>LSMinimumSystemVersion</key><string>14.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSPrincipalClass</key><string>NSApplication</string>
<key>NSAppleEventsUsageDescription</key><string>shellpresso uses Apple Events to read and control playback in your local Spotify app when enabled.</string>
</dict></plist>
PLIST
if [[ ! -f .build/AppIcon.icns || scripts/icon.swift -nt .build/AppIcon.icns ]]; then
  mkdir -p .build/AppIcon.iconset
  swift scripts/icon.swift .build/icon-1024.png
  for size in 16 32 128 256 512; do
    sips -z "$size" "$size" .build/icon-1024.png --out ".build/AppIcon.iconset/icon_${size}x${size}.png" >/dev/null
    double=$((size*2))
    sips -z "$double" "$double" .build/icon-1024.png --out ".build/AppIcon.iconset/icon_${size}x${size}@2x.png" >/dev/null
  done
  iconutil -c icns .build/AppIcon.iconset -o .build/AppIcon.icns
fi
mkdir -p "$APP/Contents/Resources/ghostty/shell-integration/zsh"
.tools/zig/zig run --dep ghostty -Mroot=scripts/terminfo.zig -Mghostty=vendor/gpui-libghostty/vendor/ghostty/src/terminfo/ghostty.zig -lc > .build/ghostty.terminfo
# Generated app resources only; start fresh to avoid stale compiled aliases.
rm -rf "$APP/Contents/Resources/terminfo"
/usr/bin/tic -x -o "$APP/Contents/Resources/terminfo" .build/ghostty.terminfo
cp vendor/gpui-libghostty/vendor/ghostty/src/shell-integration/zsh/ghostty-integration "$APP/Contents/Resources/ghostty/shell-integration/zsh/"
cp .build/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"
cp LICENSE "$APP/Contents/Resources/LICENSE"
cp THIRD_PARTY_NOTICES.md "$APP/Contents/Resources/"
cp vendor/GPL-3.0.txt "$APP/Contents/Resources/"
cp vendor/gpui-pre/LICENSE-APACHE "$APP/Contents/Resources/GPUI-LICENSE-APACHE"
cp vendor/gpui-libghostty/vendor/ghostty/LICENSE "$APP/Contents/Resources/Ghostty-LICENSE"
codesign --force --sign - "$APP"
codesign --verify --deep --strict "$APP"
echo "Packaged: $APP"
