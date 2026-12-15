# shellpresso ☕

A fast, cozy Apple Silicon macOS workspace for `zsh`, built in Rust (GPUI) on top of **Ghostty's native Metal terminal engine**.

Ghostty handles the terminal core (PTY, escape sequences, Metal rendering, selection, scrollback search). **shellpresso** wraps it in a focused daily coding workspace — native tabs, collapsible multi-tab groups, a view-only Org task sidebar paired with Neovim, a read-only Git & worktree switcher, synchronized external-monitor zoom, and optional zero-config local `Spotify.app` controls — with **zero webviews, zero SQLite/history logging, and zero network dependencies**.

> **Status:** 0.1 beta. Requires Apple Silicon (`arm64`) macOS 14+.

![Org task sidebar](docs/screenshots/tasks.png)

## Features

- **Native terminal tabs & groups** – each tab is a native Ghostty Metal surface running your normal interactive `zsh` (`.zshrc`, plugins, prompt, and aliases load unmodified). Supports up to 16 tabs (`⌘1`–`⌘8`, `⌘9` for last tab), drag-and-drop or `⌃⌘←` / `⌃⌘→` tab reordering, color-coded collapsible multi-tab groups (`⌘⇧G` or right-click a tab; ungrouping never closes shells), and a two-pane split (`⌘D`) that automatically skips collapsed groups. Exiting a shell closes its tab; exiting the last shell closes the window.
- **Smart tab titles & failure indicators** – shows the current folder name when idle and the foreground program basename (e.g. `cargo`, `nvim`) while running, with no distracting ticking timer. Unfocused tabs display a quiet dot if a background command exits non-zero.
- **Org task sidebar** – renders a chosen `.org` file (`TODO` states, priorities, tags, dates, checklists). View-only in the sidebar; clicking ✏️ opens the file in a dedicated Neovim tab and auto-refreshes the sidebar when you save. Org source blocks are never executed.
- **Git & Projects (`⌘P`)** – read-only local snapshot of changed files, branches, worktrees, and visited project folders (`git --no-optional-locks`). Open modified files in Neovim, jump to an open project tab, or load a repo's `TODO.org` / `tasks.org`.
- **Minimal terminal Find (`⌘F`) & Command Palette (`⌘K`)** – fast scrollback search in the active tab (`Enter` / `Shift+Enter` for next/previous match) and keyboard-driven access to every workspace action.
- **Themes, typography & Retina/external-monitor zoom** – Coffee, Dracula, Catppuccin, Nord, and Gruvbox (Dark & Light Hard); Cascadia Code SemiBold with cursive italics (`ss01`) and ligatures (`calt`); synchronized zoom (`⌘=` / `⌘+`, `⌘-`, `⌘0`) across all tabs and mixed-DPI external monitors.
- **Completion notifications** – optional global notification for commands taking 10s+ across any tab, or one-shot `⌘K` → *Notify when command finishes*.
- **Zero-config local Spotify mini-player** – optional top-bar track display with 1-click previous, play/pause, and next controls talking directly to your local macOS `Spotify.app` via AppleEvents. No Spotify Developer Client ID, OAuth login, Keychain tokens, network requests, or background polling.
- **Quiet daily comforts** – offline daily header quote (365-entry schedule rolling over at 10:00 AM local time, auto-hidden when tabs need room), faint hideable terminal watermark, and per-tab opt-in Coffee Minimal prompt (Powerlevel10k) and fuzzy Tab completion (`fzf-tab`).

| Find in terminal | Settings | Local Spotify |
| --- | --- | --- |
| ![Find in terminal](docs/screenshots/search.png) | ![Settings](docs/screenshots/settings.png) | ![Spotify](docs/screenshots/spotify.png) |

_Screenshots use offline smoke fixtures. The terminal area is blank in GPUI window captures because Ghostty renders directly in its own native Metal layer._

## Architecture

```mermaid
flowchart TB
    ui["<b>shellpresso window</b> (GPUI)<br/>header · tab groups · Org sidebar · drawers"]
    adapter["gpui-libghostty adapter<br/>+ Objective-C Metal/AppKit shim"]
    ghostty["<b>Ghostty surface</b><br/>native NSView · Metal rendering"]
    zsh["<b>zsh -il</b> in a PTY<br/>your real dotfiles &amp; plugins"]
    bridge["Per-tab private temp dir<br/>append-only command lifecycle events"]
    store[("settings.json<br/>daily-quote.json")]

    ui -- "keys, mouse, zoom &amp; theme config" --> adapter
    adapter --> ghostty
    ghostty <-- "PTY input / output" --> zsh
    zsh -- "preexec / precmd hooks" --> bridge
    bridge -- "polled every 250 ms" --> ui
    ui -- "preferences" --> store
```

1. **UI (GPUI)** – Window chrome, tab groups, Org outline, and side drawers render natively via GPUI (from Zed) with inline vector icons and zero webviews.
2. **Terminal (libghostty)** – Each tab embeds a native `GhosttyHostView` (`CAMetalLayer`) synchronized dynamically with the screen's Retina backing scale (`1x`/`2x`) when moving across monitors.
3. **Shell bridge** – Each tab launches `/bin/zsh -il` via a private `0700` temporary `ZDOTDIR` wrapper that sources your real dotfiles unchanged, attaches lightweight `preexec`/`precmd` hooks (pure `zsh` builtins, zero subshell forks per prompt), and emits command start/finish/cwd records for tab titles and notifications. Deleted automatically when the tab closes.
4. **Zero-database storage** – Only `settings.json` and `daily-quote.json` are stored under `~/Library/Application Support/shellpresso/` (`0700`). No command history, keystrokes, or terminal output are ever persisted by the app.

## Tech stack

| Layer | Technology |
| --- | --- |
| Language | Rust 2024 (`1.96+`) |
| UI | [GPUI](https://www.gpui.rs) (`gpui-pre 0.3.4`, vendored; patches in `vendor/PATCHES.md`) |
| Terminal engine | [Ghostty](https://ghostty.org) (`libghostty`, built with Zig `0.16.0`) via `gpui-libghostty 0.3.1` |
| Native bridge | Objective-C (AppKit, Metal, Retina backing-scale sync) |
| Shell | `zsh` hooks, optional vendored [fzf-tab](https://github.com/Aloxaf/fzf-tab) & user's Powerlevel10k |
| Spotify | Local macOS AppleEvents (`/usr/bin/osascript` to `Spotify.app`, offline-isolated in tests) |
| Packaging | Bash scripts, Swift (`AppIcon.icns`), `tic` terminfo compiler, ad-hoc `codesign` |

## Project layout

```text
src/
  main.rs            startup, isolated smoke sandbox check, fatal-error alert
  app.rs             window lifecycle, session management, header, drawer dispatch
  app/tabs.rs        tab strip, drag-and-drop reordering, collapsible multi-tab groups
  app/tasks.rs       Org task sidebar, file menu, dedicated Neovim launcher
  app/search.rs      minimal Cmd+F terminal scrollback Find & Cmd+K Command Palette
  app/git.rs         Git & Projects drawer UI
  app/settings_ui.rs grouped Settings drawer UI
  app/music.rs       zero-config local Spotify header mini-player & drawer UI
  app/smoke.rs       end-to-end packaged smoke test (--smoke-test, feature-gated)
  terminal.rs        GPUI wrapper around one Ghostty surface (input, focus, clipboard)
  shell.rs           per-tab zsh bridge: startup wrappers, event parser
  git.rs             read-only local Git status, worktree & project discovery
  org.rs             Org-mode outline parser
  store.rs           10:00 AM daily quote cache & duration formatter
  settings.rs        preferences, themes, generated Ghostty config
  spotify.rs         background local macOS Spotify.app AppleScript worker
  icons.rs           inline SVG icons & official Spotify brand renderer
assets/              365 daily quotes, zsh integration scripts, watermark, Spotify SVGs
scripts/             bootstrap, build, package, smoke, install
vendor/              gpui-libghostty, gpui-pre, fzf-tab (local patches: vendor/PATCHES.md)
```

## Install

Both paths require an **Apple Silicon Mac running macOS 14 or later**.

### Build from source (recommended)

Requires **Rust 1.96+** and **Xcode Command Line Tools**. The first build downloads Zig `0.16.0` into `.tools/` (SHA-256 verified) to compile `libghostty`. The app is ad-hoc signed on your Mac, so this path avoids the Gatekeeper warning for downloaded apps.

```sh
git clone https://github.com/imhimansu28/shellpresso.git
cd shellpresso
./scripts/package.sh --no-default-features && ./scripts/install.sh
```

The installer places the app at `~/Applications/shellpresso.app`.

### Download a prebuilt release

1. Download `shellpresso-v0.1.0-macos-arm64.zip` and its matching `.zip.sha256` file from [GitHub Releases](https://github.com/imhimansu28/shellpresso/releases). In the download directory, verify the ZIP before extracting it:

   ```sh
   shasum -a 256 -c shellpresso-v0.1.0-macos-arm64.zip.sha256
   ```

2. Unzip the archive and move `shellpresso.app` to `~/Applications` (create that folder if needed).
3. The release is ad-hoc signed, not notarized. If you trust the download, remove quarantine **only for this app**, then open it:

   ```sh
   xattr -dr com.apple.quarantine ~/Applications/shellpresso.app
   ```

### Verify a local build

```sh
./scripts/bootstrap.sh
export ZIG="$PWD/.tools/zig/zig"
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
./scripts/package.sh && ./scripts/smoke.sh
```

The smoke test needs the default features enabled. The release workflow runs it before rebuilding the bundle without the test harness for distribution.

### Publish a release

Review, stage, and commit the release changes on `main`, then push `main`. For the first release, make the repository public after reviewing what will be exposed, including its history. Tag the release commit with `v` followed by the version in `Cargo.toml`:

```sh
git tag v0.1.0
git push origin v0.1.0
```

The **Release** workflow runs unit tests and the packaged smoke test on Apple Silicon macOS, then publishes the ZIP and SHA-256 checksum to GitHub Releases if both pass.

## Shortcuts

| Action | Keys |
| --- | --- |
| New tab / close tab | `⌘T` / `⌘W` |
| Jump to tab 1–8 / last tab | `⌘1` – `⌘8` / `⌘9` |
| Next / previous tab | `⌘⇧]` / `⌘⇧[` |
| Tab groups & reorder | `⌘⇧G` (or right-click tab) |
| Move active tab left / right | `⌃⌘←` / `⌃⌘→` (or drag tab) |
| Split terminal | `⌘D` |
| Command palette | `⌘K` |
| Git & Projects | `⌘P` |
| Find in terminal | `⌘F` |
| Tasks sidebar | `⌘B` |
| Rename tab | `⌘⇧R` |
| Spotify controls | `⌘⇧M` |
| Settings | `⌘,` |
| Zoom in / out / reset | `⌘=` (`⌘+`) / `⌘-` / `⌘0` |

All other keys (`Ctrl+C`, `Ctrl+R`, `Tab`, …) pass directly to `zsh` and TUI apps.

## Privacy & license

- **100% local & offline** – `shellpresso` makes zero network calls. Preferences live in `~/Library/Application Support/shellpresso/` with owner-only permissions (`0700`/`0600`).
- **Zero history/output capture** – keystrokes, terminal output, and command history are never stored by `shellpresso`; your `zsh` history remains untouched in your own dotfiles.
- **Clipboard safety** – terminal programs can copy selections via OSC 52, while reading the clipboard is blocked and multi-line pastes ask for confirmation.
- **License** – MIT ([LICENSE](LICENSE)). Third-party notices (Apache-2.0 GPUI, MIT Ghostty/`gpui-libghostty`/`fzf-tab`, standalone GPL-3.0 `ghostty-integration` resource script, and non-MIT Spotify trademark SVGs in `assets/spotify/`) are documented in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
