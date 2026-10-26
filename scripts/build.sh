#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
./scripts/bootstrap.sh
export ZIG="$PWD/.tools/zig/zig"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
# Packaging consumes this invocation's Cargo artifact stream, never a guessed path.
# Plain build.sh callers retain Cargo's usual output and argument handling.
if [[ -n "${SHELLPRESSO_BUILD_ARTIFACTS:-}" ]]; then
  cargo build "$@" --message-format=json-render-diagnostics > "$SHELLPRESSO_BUILD_ARTIFACTS"
else
  cargo build "$@"
fi
