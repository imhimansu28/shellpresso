# shellpresso ☕

A cozy macOS workspace for my shell, built in Rust on top of **Ghostty's terminal engine**.

This is a personal project. I didn't write a terminal emulator: Ghostty does the hard
part (PTY, escape sequences, Metal rendering, selection, search). shellpresso is the
layer around it — tabs, a task sidebar, searchable history, command timing, themes
and a few small comforts I wanted in my daily terminal.

> **Status:** 0.1, personal beta. Apple Silicon macOS only. Not a replacement for
> Ghostty/iTerm2 and not tested beyond my own Mac.

![Org task sidebar](docs/screenshots/tasks.png)

## What it does

- **Real terminal tabs** – each tab is a native Ghostty surface running your normal
  interactive `zsh`. Your `.zshrc`, plugins, prompt and aliases load as usual and are
  never edited. Up to 8 tabs (`⌘1`–`⌘8`), drag-and-drop or `⌃⌘←` / `⌃⌘→` tab
  reordering, color-coded collapsible multi-tab groups (`⌘⇧G` or right-click a tab,
  ungrouping never closes shells), and a two-pane split. Exiting a shell closes its tab;
  exiting the last shell closes the window.
- **Smart tab titles** – the folder name when idle; the running program's name
  (e.g. `cargo`) while a command runs. No ticking timer in the tab; unfocused tabs show
  a quiet indicator dot if a background command exits non-zero until you return.
- **Command history & pinned runbooks** – every finished command is saved with its
  duration, exit code and folder (local SQLite, last 10,000). Commands starting with a
  space, or matching your `HISTORY_IGNORE`, are skipped. Pin frequent commands per
  directory and filter history by *All folders*, *This folder*, or *Pinned*.
- **One search box** – search aliases, history and terminal output together, with
  All / Aliases / History / Output filters. Picking a result **inserts** it at the
  prompt; it never runs it.
- **Git & Projects** – `⌘P` (or `⌘K` → *Git & Projects*, or Settings) shows an
  explicit read-only local snapshot of changed files, worktrees and recent project
  folders. Open modified files in a dedicated Neovim tab, insert safely quoted paths
  without running, jump to an open project tab, or load a repo's `TODO.org` / `tasks.org`.
- **Org task sidebar** – shows a `.org` file (TODO states, priorities, tags,
  dates, checklists). The sidebar is view-only; the ✏️ button opens the file in
  Neovim in its own tab, and the sidebar refreshes when you save.
- **Themes & fonts** – Coffee, Dracula, Catppuccin, Nord, Gruvbox (dark / light hard);
  Cascadia Code with cursive italics and ligatures, plus synchronized zoom
  (`⌘=` / `⌘+`, `⌘-`, `⌘0` to reset). Changes apply across all open tabs and external monitors.
- **Done notifications** – a saved Settings option notifies when any command in
  any tab takes 10 seconds or more; `⌘K` → *Notify when command finishes* covers
  a single command regardless of length.
- **Port Doctor** – `⌘K` → *Port Doctor*, or Settings → *Port Doctor*. Filter local
  TCP listeners by port, process, PID or working directory; inspect details, open a
  localhost HTTP URL, or jump to the owning tab. Refresh takes a new snapshot.
  Stop asks for confirmation and sends **SIGTERM only** to verified child processes
  of open tabs, rechecking process identity and listener ownership first. It stops
  the whole process, including its other ports. External services and terminal shells
  are protected; a server may ignore SIGTERM or be restarted by its supervisor.
  Discovery covers your macOS user, not UDP, remote hosts or container interiors.
  No network probes, command/environment capture, sudo, force kill or persistence.
- **Small extras** – one quote a day in the header (changes at 10 AM, offline),
  a faint logo watermark, an optional Coffee Minimal prompt (Powerlevel10k) and
  fuzzy Tab completion (fzf-tab).
- **Optional Spotify remote** – manual sync/refresh and play/pause/next in the
  header (no background polling or automatic retries). Search songs or artists in
  the Spotify drawer (Enter or Search), then use a result’s Play button to start it
  on your active Spotify device. Premium required; off by default.

| Search | Settings | Spotify |
| --- | --- | --- |
| ![Search](docs/screenshots/search.png) | ![Settings](docs/screenshots/settings.png) | ![Spotify](docs/screenshots/spotify.png) |

_Screenshots use sample data. The terminal area is blank because Ghostty draws in its
own native view, which these captures don't include._

## How it works

```mermaid
flowchart TB
    ui["<b>shellpresso window</b> (GPUI)<br/>header · tabs · Org sidebar · search &amp; settings drawers"]
    adapter["gpui-libghostty adapter<br/>+ Objective-C shim"]
    ghostty["<b>Ghostty surface</b><br/>native NSView · Metal rendering"]
    zsh["<b>zsh -il</b> in a PTY<br/>your normal dotfiles and plugins"]
    bridge["Per-tab bridge files<br/>events + alias snapshot in a private temp dir"]
    store[("SQLite history<br/>settings.json")]

    ui -- "keys, mouse, theme config" --> adapter
    adapter --> ghostty
    ghostty <-- "PTY input / output" --> zsh
    zsh -- "preexec / precmd hooks" --> bridge
    bridge -- "read every 250 ms" --> ui
    ui -- "finished commands" --> store
```

1. **UI (GPUI).** The window, header, sidebar and drawers are drawn with GPUI, the
   GPU UI framework from the Zed editor. No webview.
2. **Terminal (Ghostty).** Each tab embeds a libghostty surface as a native child
   view. Ghostty runs the shell in a PTY, parses output and renders with Metal. The
   app forwards keyboard/mouse input and writes a small generated Ghostty config for
   colors, font and watermark (your own Ghostty config is never loaded).
3. **Shell bridge.** Each tab starts `zsh -il` with `ZDOTDIR` pointing to a private
   temp folder. Its wrapper files `source` your real startup files, then add a few
   hooks (`preexec`/`precmd`). The hooks append small NUL-separated records —
   *started*, *finished* (duration + exit code), *ready* (current folder) — to a file,
   and save a snapshot of the live aliases. The app reads these every 250 ms: that is
   how tab titles, history and alias search work without parsing dotfiles or
   typing into your shell. The folder is deleted when the tab closes.
4. **Storage.** History and the daily-quote cache live in SQLite; settings in a JSON
   file. Spotify tokens go to the macOS Keychain.
5. **Tasks.** A small read-only Org parser builds the outline. File changes are
   detected by modification time; edits happen only in Neovim.

## Tech stack

| Part | Used |
| --- | --- |
| Language | Rust 2024 (1.96) |
| UI | [GPUI](https://www.gpui.rs) (`gpui-pre 0.3.4`, vendored with a small drag-and-drop fix) |
| Terminal engine | [Ghostty](https://ghostty.org) (libghostty, built with Zig 0.16) via [`gpui-libghostty 0.3.1`](https://crates.io/crates/gpui-libghostty) (vendored + patched) |
| Native glue | Objective-C shim (AppKit, Metal) |
| Shell | zsh hooks, optional [fzf-tab](https://github.com/Aloxaf/fzf-tab) (vendored) and Powerlevel10k |
| Storage | SQLite (`rusqlite`, bundled), `serde_json` |
| Spotify | `reqwest` (rustls), PKCE (`sha2`, `base64`, `rand`), Keychain (`security-framework`) |
| Packaging | bash scripts, Swift (app icon), `codesign` (ad-hoc) |

## Project layout

```text
src/
  main.rs            startup, environment cleanup, fatal-error alert
  app.rs             window lifecycle, tabs, header, drawer shell, actions
  app/tasks.rs       Org task sidebar, file menu, dedicated Neovim launcher
  app/search.rs      unified Search (aliases, history, pinned, output) & palette
  app/git.rs         Git & Projects drawer UI
  app/ports.rs       Port Doctor drawer UI
  app/settings_ui.rs grouped Settings drawer UI
  app/music.rs       Spotify header mini-player & drawer UI
  app/smoke.rs       end-to-end test run inside the real app (--smoke-test)
  terminal.rs        GPUI wrapper around one Ghostty surface (input, focus, clipboard)
  shell.rs           per-tab zsh bridge: wrapper files, hooks, event parser
  git.rs             read-only local Git status, worktree & project discovery
  ports.rs           local TCP listener discovery & safe termination
  org.rs             Org file parser
  store.rs           SQLite history, pinned runbooks & daily quote
  settings.rs        settings, themes, generated Ghostty config
  spotify.rs         Spotify Web API worker (PKCE, Keychain)
  icons.rs           inline SVG icons
assets/              daily quotes, shell scripts (including integration.zsh), watermark, Spotify logos
scripts/         bootstrap, build, package, install, smoke
vendor/          gpui-libghostty, gpui-pre, fzf-tab (local changes: vendor/PATCHES.md)
```

## Build and install

Needs Apple Silicon macOS, Rust 1.96+ and Xcode Command Line Tools. The first build
downloads Zig 0.16.0 into `.tools/` (checksum-verified) to compile libghostty.

```sh
./scripts/package.sh   # build dist/shellpresso.app (release)
./scripts/smoke.sh     # run the end-to-end test against that app
./scripts/install.sh   # install to ~/Applications/shellpresso.app
```

The installer refuses to replace a running copy or an unrelated app and keeps no
backups. The app is ad-hoc signed (not notarized).

Before committing changes:

```sh
export ZIG="$PWD/.tools/zig/zig"
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
./scripts/smoke.sh
```

## Shortcuts

| Action | Keys |
| --- | --- |
| New tab / close tab | `⌘T` / `⌘W` |
| Jump to tab 1–8 | `⌘1` – `⌘8` |
| Next / previous tab | `⌘⇧]` / `⌘⇧[` |
| Split | `⌘D` |
| Git & Projects | `⌘P` |
| Search (history / aliases / output) | `⌘⇧H` / `⌘⇧A` / `⌘F` |
| Command palette | `⌘K` |
| Tasks sidebar | `⌘B` |
| Settings | `⌘,` |
| Rename tab | `⌘⇧R` |
| Spotify | `⌘⇧M` |
| Font size | `⌘=` / `⌘-` |

All other keys (`Ctrl+C`, `Ctrl+R`, `Tab`, …) go straight to the shell.

## Privacy

- Everything stays on the Mac: `~/Library/Application Support/shellpresso/`
  (`settings.json`, `history.sqlite3`, private permissions). No telemetry or account.
- Terminal output and keystrokes are never saved. Saved history can be turned off or
  cleared in Settings; your own zsh history is separate.
- Org files are only read; source blocks are never run.
- Programs in the terminal may **copy** to the clipboard (OSC 52, used by TUIs such
  as Textual apps) but can't read it. Pasting multi-line text asks first.
- Spotify is opt-in. To use it, create a Spotify developer app with redirect URI
  `http://127.0.0.1:43821/callback`, paste its Client ID in the Spotify drawer and log
  in. Only Spotify authorization, playback requests and explicitly submitted song
  searches are sent to Spotify—not terminal commands, history or Org contents.

## Credits

Built on [Ghostty](https://ghostty.org), [gpui-libghostty](https://crates.io/crates/gpui-libghostty),
[GPUI](https://www.gpui.rs) and [fzf-tab](https://github.com/Aloxaf/fzf-tab).
Licenses and attributions: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
shellpresso itself is MIT licensed.
