# Pinned native dependency

gpui-libghostty 0.3.1, as distributed by crates.io. Vendored because its build script assumes full Xcode even though the documented requirements permit Command Line Tools.

Local patch: `NativeTools::toolchain()` resolves clang through `xcrun --find clang` instead of appending `Toolchains/XcodeDefault.xctoolchain/usr/bin` to the developer directory. Native Ghostty source is pinned by upstream's VENDOR.md.

Expose the existing NativeSurface::update_theme method through the internal adapter API so the app can apply its font/spacing/config as well as palette, without touching user Ghostty config. No ABI change.

The macOS shim exposes Ghostty binding_action through its existing surface owner for terminal search/selection. It forwards only a borrowed string synchronously; no Ghostty engine changes.

A separate macOS paste-approval helper presents NSAlert only when the app clipboard policy explicitly requests it. It rejects non-main-thread calls and does not approve OSC clipboard reads/writes.

Paste confirmations are deferred: `runtime_confirm_read_clipboard` copies the text and completes Ghostty's pending request from a later main-queue block. Ghostty invokes that callback inside the embedder's key/tick handling; running the modal there let GPUI's queued main-thread tasks re-borrow its `RefCell` app state during the alert's run loop and abort. Surfaces get a monotonically increasing id in a main-thread registry, so a request whose tab closed meanwhile is dropped and never touches freed memory. Clipboard read/write policy decisions stay synchronous (they never show UI).

## Multiline prompt resize fix

`src/terminal/Screen.zig` tracks the original OSC 133 prompt-start pin before
reflow and clears from that tracked position only after a successful resize.
Looking up the start after reflow could select a duplicated semantic mark on the
tail of a full-width prompt, leaving stale prompt fragments on each sidebar toggle.
Unlike moving the clear before resize, this preserves the existing guarantee that
allocation failure leaves the screen unchanged. The existing failure-injection
case also covers the new pin allocation; one inline regression covers a full-width
multiline prompt without erasing earlier command output. The prompt-relative
cursor offset is restored after resize so removed prompt wraps do not accumulate
blank lines or move the next shell redraw downward.

The app's custom zsh launcher explicitly loads the unchanged pinned Ghostty zsh
integration from a private per-session file, alongside its own timing/alias hooks.
Only semantic prompt and CWD reporting are enabled; PATH/sudo/SSH/title/cursor
features are not enabled. Original startup files remain untouched. This script
retains its GPL-3.0-or-later header; see THIRD_PARTY_NOTICES.md.

## Search feedback

The macOS shim retains Ghostty's `search_total` and `search_selected` runtime
notifications and exposes a read-only `NativeSurface::search_status()` accessor.
The app displays real match counts/selected results instead of silently dropping
those notifications. Closing search resets feedback; the existing native null
surface test covers the new FFI getter. No terminal search algorithm changes.

## GPUI external file drops after typing

`gpui-pre` remains pinned to 0.3.4 (upstream Zed revision recorded in its
Cargo.toml), now vendored with its Apache-2.0 license. In `src/window.rs`, external
file-drag Entered/Pending/Submit events switch input modality to Mouse before
conversion to mouse events. Previously keyboard modality suppressed the drop
hitbox after typing, silently ignoring paths dragged into the terminal. The
existing drag lifecycle test now types before re-entry and checks the modality;
the app's packaged smoke also drops a quoted filename after keyboard search.
No global hover behavior, platform activation, or dependency version changes.

Validation note: the crates.io GPUI source omits two font fixtures referenced
by its unit-test compilation (`assets/fonts/ibm-plex-sans` and `assets/fonts/lilex`).
The upstream drag test cannot be run from this source archive alone. The real
packaged app smoke exercises this regression through GPUI's dispatch path and
checks insertion into the native zsh terminal, without requesting app activation.

## Shift+Enter with GPUI control-character text

The native adapter consumes Shift only for printable text, not GPUI's newline,
carriage-return or tab payloads. Previously Enter's newline consumed Shift before
Ghostty's keyboard protocol encoder, so Neovim received plain Enter for `<S-CR>`.
Printable shifted characters retain their existing behavior. The existing modifier
test covers control text; `SHELLPRESSO_NVIM_SMOKE=1 ./scripts/smoke.sh` additionally
checks distinct Enter/Shift+Enter mappings in a real, isolated Neovim TUI without
user configuration, plugins or AI requests. No hardcoded terminal escape bindings.

The crates.io extraction markers `.cargo-ok` and the path dependency's unused `Cargo.lock` were removed; `.cargo_vcs_info.json` keeps the upstream commit.

## External monitor backing scale sync

Because Ghostty's `Metal.zig` installs an `IOSurfaceLayer` onto `GpuiGhosttyView` directly (`wantsLayer = true`), AppKit treats it as a layer-hosting view and does not automatically update `layer.contentsScale` when moving windows between 2x Retina and 1x external monitors. `shim/ghostty_surface.m` overrides `viewDidChangeBackingProperties` and `viewDidMoveToWindow` and syncs `layer.contentsScale`, `ghostty_surface_set_display_id`, `ghostty_surface_set_content_scale`, and `ghostty_surface_set_size` on backing, window, frame, and visibility changes.
