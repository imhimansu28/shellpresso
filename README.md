# shellpresso

A native macOS terminal workspace built around **Ghostty's Metal terminal engine** (`libghostty`) and **GPUI**.

Ghostty runs the terminal itself (PTY, escape sequences, Metal rendering, selection, scrollback search). `shellpresso` adds the workspace layer around your existing `zsh` — tab groups, a view-only Org-mode task sidebar backed by Neovim, a local Git & worktree switcher, and top-bar `Spotify.app` playback controls — without modifying your dotfiles.

> **Platform:** Apple Silicon (`arm64`), macOS 14+.

![shellpresso workspace](docs/screenshots/tasks.png)

## Install

### Option 1: Prebuilt release

1. Download `shellpresso-v0.1.0-macos-arm64.zip` (and `.sha256`) from [GitHub Releases](https://github.com/imhimansu28/shellpresso/releases):
   ```sh
   shasum -a 256 -c shellpresso-v0.1.0-macos-arm64.zip.sha256
   unzip shellpresso-v0.1.0-macos-arm64.zip
   mkdir -p ~/Applications && mv shellpresso.app ~/Applications/
   ```
2. Clear macOS Gatekeeper quarantine once (releases are ad-hoc signed, not Apple-notarized):
   ```sh
   xattr -dr com.apple.quarantine ~/Applications/shellpresso.app
   open ~/Applications/shellpresso.app
   ```

### Option 2: Build from source

Requires **Rust 1.96+** and **Xcode Command Line Tools** (first build automatically downloads SHA-256-verified Zig `0.16.0` into `.tools/` to compile `libghostty`). Building locally avoids Gatekeeper prompts altogether:

```sh
git clone https://github.com/imhimansu28/shellpresso.git
cd shellpresso
./scripts/package.sh --no-default-features && ./scripts/install.sh
```

Installs to `~/Applications/shellpresso.app`.

## What's inside

- **Tabs, groups & split panes** — Up to 16 interactive `zsh` tabs. Reorder via drag-and-drop or `⌃⌘←` / `⌃⌘→`, bundle related tabs into collapsible color-coded groups (`⌘⇧G` or right-click a tab), and split two active tabs side-by-side (`⌘D`, automatically skipping collapsed groups). Tab titles show the folder when idle, the running program name while busy, and a red dot on unfocused tabs if a command exits non-zero.
- **Org task sidebar (`⌘B`)** — Renders a `.org` file (`TODO` states, priorities, tags, `SCHEDULED`/`DEADLINE`, checklists). Read-only in the sidebar; clicking `✏️` opens the file in a dedicated `nvim` tab and refreshes the outline whenever you `:w`.
- **Git & Projects (`⌘P`)** — Read-only snapshot (`git --no-optional-locks`) of changed files, branches, worktrees, and open/visited project folders. Press `Enter` to open a modified file in `nvim`, insert its safely quoted path at the prompt, or switch/open a tab in another worktree.
- **Scrollback Find (`⌘F`) & Command Palette (`⌘K`)** — Search the active tab's scrollback (`Enter` / `Shift+Enter` for next/previous match) or trigger any workspace action from the keyboard.
- **Top-bar `Spotify.app` controls (`⌘⇧M`)** — Optional header mini-player (`Prev` / `Play-Pause` / `Next`) talking directly to the local macOS `Spotify.app` over AppleEvents. No Spotify Developer Client ID, OAuth login, or background polling.
- **Themes, fonts & multi-monitor zoom** — Coffee, Dracula, Catppuccin, Nord, and Gruvbox (Dark & Light Hard); Cascadia Code SemiBold cursive italics (`ss01`) + ligatures (`calt`); synchronized zoom (`⌘=` / `⌘-` / `⌘0`) across mixed-DPI external displays; optional 10s+ command completion notifications.

| Terminal Find (`⌘F`) | Settings (`⌘,`) | Local Spotify (`⌘⇧M`) |
| --- | --- | --- |
| ![Find in terminal](docs/screenshots/search.png) | ![Settings](docs/screenshots/settings.png) | ![Spotify](docs/screenshots/spotify.png) |

## Keyboard shortcuts

| Action | Shortcut |
| --- | --- |
| New / close tab | `⌘T` / `⌘W` |
| Jump to tab 1–8 / last tab | `⌘1`–`⌘8` / `⌘9` |
| Next / previous tab | `⌘⇧]` / `⌘⇧[` |
| Tab groups & reorder | `⌘⇧G` (or right-click tab) |
| Move tab left / right | `⌃⌘←` / `⌃⌘→` (or drag) |
| Split terminal | `⌘D` |
| Command palette | `⌘K` |
| Git & Projects | `⌘P` |
| Find in terminal | `⌘F` |
| Toggle task sidebar | `⌘B` |
| Rename tab | `⌘⇧R` |
| Spotify controls | `⌘⇧M` |
| Settings | `⌘,` |
| Zoom in / out / reset | `⌘=` (`⌘+`) / `⌘-` / `⌘0` |

All other keys (`Ctrl+C`, `Ctrl+R`, `Tab`, …) go straight to `zsh` and TUI programs.

## Optional tools & local data

`shellpresso` works with plain macOS `/bin/zsh` out of the box and pairs with existing local tools when present:

| Tool | Used for |
| --- | --- |
| `nvim` on `PATH` | Opening `.org` task files (`✏️`) and modified files from `⌘P` |
| `git` on `PATH` | Populating `⌘P` status and worktrees |
| `Spotify.app` | Local playback controls when enabled in `⌘⇧M` / Settings |
| `fzf` / Powerlevel10k | Per-tab *Fuzzy Tab completion* (`fzf-tab`) and *Coffee Minimal prompt* toggles in Settings |

**Where files live & privacy:**
- **Dotfiles untouched** — Each tab launches `/bin/zsh -il` through a private `0700` temp wrapper (`$TMPDIR/shellpresso-*`, removed on tab close) that sources your real `.zshenv`/`.zshrc` as-is and attaches lightweight `preexec`/`precmd` hooks for tab titles and exit codes.
- **App config** — `~/Library/Application Support/shellpresso/` (`0700`) stores only `settings.json` and `daily-quote.json`.
- **Zero logging or network** — No command history, keystrokes, or terminal output are recorded by the app, and the binary makes zero network requests. Terminal apps can copy via OSC 52; clipboard reads are blocked and multi-line pastes prompt first.

## Development

```sh
./scripts/bootstrap.sh
export ZIG="$PWD/.tools/zig/zig"
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
./scripts/package.sh && ./scripts/smoke.sh
```

Local patches to vendored `gpui-pre` and `gpui-libghostty` (including AppKit Retina backing-scale sync) are documented in [`vendor/PATCHES.md`](vendor/PATCHES.md). Pushing a `v*` tag triggers [`.github/workflows/release.yml`](.github/workflows/release.yml) to run tests, verify the smoke suite, and publish a clean `--no-default-features` bundle to GitHub Releases.

## License

MIT ([`LICENSE`](LICENSE)). Third-party notices — Apache-2.0 GPUI, MIT Ghostty / `gpui-libghostty` / `fzf-tab`, standalone GPL-3.0 `ghostty-integration` resource script, and Spotify trademark SVGs in `assets/spotify/` — are in [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).
