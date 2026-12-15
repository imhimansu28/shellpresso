#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ "$(uname -m)" != "arm64" ]]; then
  echo "shellpresso requires an Apple Silicon (arm64) Mac." >&2
  exit 1
fi
if [[ ! -x .tools/zig/zig ]]; then
  mkdir -p .tools
  curl --fail --location --retry 3 https://ziglang.org/download/0.16.0/zig-aarch64-macos-0.16.0.tar.xz -o .tools/zig.tar.xz
  echo 'b23d70deaa879b5c2d486ed3316f7eaa53e84acf6fc9cc747de152450d401489  .tools/zig.tar.xz' | shasum -a 256 -c -
  tar -xf .tools/zig.tar.xz -C .tools
  mv .tools/zig-aarch64-macos-0.16.0 .tools/zig
  rm .tools/zig.tar.xz
fi
