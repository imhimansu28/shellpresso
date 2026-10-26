# shellpresso

A cozy native **Rust/macOS** workspace for your shell, powered by Ghostty's terminal engine, with a compact Org task sidebar, on-demand command history, live zsh aliases and command timing. GPUI draws the application; **Ghostty's native Metal renderer** draws the terminal. No webview, required account, telemetry or cloud sync. Spotify is an optional, explicitly connected integration.

**Status: 0.1 local beta.** This is a working initial application, not a claim of production-level parity with Ghostty/iTerm2. Supported build target: Apple Silicon macOS (tested on this development Mac). Other platforms are not packaged.

## Screenshots

Real UI captures from isolated demo sessions, using sample tasks, commands and
fictional Spotify playback—not personal files or a connected Spotify account.
These captures show the header and panels; Ghostty's separate native terminal
surface and the macOS title bar are not included, so the central terminal area is blank.

### Org tasks

A compact outline with recurring tasks, priorities, tags and checklists, shown in
Gruvbox Light Hard with Cascadia cursive text. The header pencil opens the file in
Neovim; the `⋯` menu contains file actions.

![shellpresso task sidebar with highlighted TODO, WAIT and DONE states, dates, tags and checklists](docs/screenshots/tasks.png)

### Spotify

Keep playback controls in the header and open the drawer for track details,
volume and seeking. The track and device below are explicitly fictional demo data.

![shellpresso Spotify header mini-player and playback drawer showing a fictional track and device](docs/screenshots/spotify.png)

### Settings

Settings stay grouped and collapsed until needed. Here, **Shell & completion** is
expanded to show the Coffee Minimal prompt and Fuzzy Tab completion toggles.

![shellpresso grouped Settings with Shell and completion expanded and labelled On and Off toggles](docs/screenshots/settings.png)

### Unified search

One query across aliases, history and terminal output, with source filters.
Selecting an alias or history result inserts it without executing it.

![shellpresso Search drawer with All, Aliases, History and Output filters and sample search results](docs/screenshots/search.png)

## Included

- Real interactive login zsh. Original startup files are sourced by zsh, not parsed or rewritten by the app. Existing plugins, prompt and normal aliases are preserved where compatible.
- Native terminal input, ANSI/truecolor rendering, selection/copy/paste, scrollback, output search and resize.
- Up to eight sessions, a horizontally scrollable tab strip with visible close buttons, and a two-pane vertical split. Close operations ask before terminating sessions. Closing a background tab preserves the active session; collapsing a split keeps the focused pane.
- Collapsible, **view-only Org sidebar** (edit the file in a dedicated Neovim tab). The header `⋯` menu offers **New file…**, **Open existing file…**, **Show in Finder**, and **Refresh tasks**; Settings also retains its file picker. New file creates a minimal `.org` file through the native save dialog and never overwrites an existing path. Finder/Refresh and the header pencil are disabled until a file is selected. Use Up/Down and Enter in the menu; Escape or an outside click dismisses it. Headings, custom TODO states, priorities, tags, scheduled/deadline timestamps and checklists are extracted. File modifications refresh the view. The **Edit tasks** pencil beside `⋯` opens the selected file in a separate Neovim tab (or focuses its existing live editor), leaving your current terminal untouched. Save with `:w` to refresh the sidebar; `:q` exits the editor, then close its tab with ×. Neovim must be available on your login shell’s PATH; your normal editor configuration is preserved. Collapsing a heading does not edit the file. The outline follows the terminal font family, size and italic preference (including Cascadia SemiBold, cursive and ligatures), with compact spacing and theme-aware colours for states, priorities, tags and dates.
- One top-bar **Search** control with **All / Aliases / History / Output** filters and one shared query. History includes date/time, command duration, exit code and directory; search it by command or directory. Click or Enter inserts without running; the copy button preserves the original text, including multiline commands that are copy-only.
- Alias results come from the **active zsh session**, refreshed at prompts. Normal aliases are supported, not global/suffix aliases or shell functions. Output searches the selected terminal’s scrollback, not other tabs or saved output.
- A compact 40px top header contains tabs, Search, Settings and the optional Spotify player; there is no bottom status bar, separate command icon or idle slogan. Tabs show the current directory by default; while a command runs, its program name and live elapsed time replace the idle title. The directory title returns at the prompt. Explicit custom names remain an opt-in.
- Settings opens with five collapsed groups: Appearance, Font & spacing, Shell & completion, Workflow & music, and Privacy & files. Only one expands at a time. On/off preferences use labelled toggle switches. Command palette access (`Cmd+K` still works), full app feedback and last-command duration/exit status are available in Settings.
- Live elapsed status and persisted foreground-command wall duration/exit status. Commands that emit no output still get a duration. First-output latency is **not implemented or estimated**.
- Coffee/light, Dracula-light-inspired, Dracula, Catppuccin Mocha, Nord, Gruvbox-dark and Gruvbox Light Hard palettes. These are app-local palettes, not complete imports of each project's settings. Theme/font changes apply to running sessions.
- A centered, static logo watermark behind native terminal text: the existing 512×512-pixel app logo at 4.5% opacity, without tiling or an input overlay. Settings can hide/show it live. Each terminal pane owns its background; the asset uses native pixels, so its apparent size varies with display scaling.
- Fira Code iScript Italic by default when installed, plus font family/size/style and compact line-spacing controls. Fonts are not redistributed.
- Dropped local file paths are single-quote escaped and inserted without Enter. Paths containing control characters are rejected. Review insertion in an already quoted/partial command; local paths are not uploaded to SSH hosts.
- Native confirmation for unsafe keyboard pastes. Terminal-originated clipboard reads/writes are denied; explicit user Copy/Paste remains available.

- A quiet daily quote in the tab bar from a dated schedule of 365 original AI-written notes about programming and everyday progress. It changes at 10:00 AM local time and stays the same across launches until then (see Daily quote below). Tabs take priority in narrow/crowded windows; Settings shows the full quote and a visibility toggle.
- Command palette for app actions, switching tabs, and safely inserting history/aliases. Keyboard navigation uses arrows and Enter.
- Per-session tab names, with rename/save/cancel; names currently last only for that live session.
- One-shot completion notifications for the current or next integrated foreground command. Arm/cancel from the palette or menu; notifications contain duration/exit status, not command text or paths. macOS notification permission is required. Private commands have no recorded completion status; returning to their prompt clears the one-shot flag without notifying for a later unrelated command.
- Optional compact Spotify mini-player: a single-line top-header player with the Spotify logo, song title and play/pause/next; clicking the song opens full track/artist/progress details, previous, volume where supported, seeking, refresh and disconnect. Hide it without cluttering the terminal.

## Shortcuts

| Action | Shortcut |
| --- | --- |
| Command palette | `Cmd+K` |
| Rename active session | `Cmd+Shift+R` |
| Spotify drawer | `Cmd+Shift+M` |
| Tasks sidebar | `Cmd+B` |
| Search → History | `Cmd+Shift+H` |
| Search → Aliases | `Cmd+Shift+A` |
| Search → Output | `Cmd+F` |
| Settings | `Cmd+,` |
| New session | `Cmd+T` |
| Toggle split | `Cmd+D` |
| Next / previous session | `Cmd+Shift+]` / `Cmd+Shift+[` |
| Close session | `Cmd+W` |
| Copy selection / paste | `Cmd+C` / `Cmd+V` |
| Increase / decrease terminal font | `Cmd+=` / `Cmd+-` |
| Close drawer | `Esc` while the drawer is focused |
| Quit (with confirmation) | `Cmd+Q` |

`Ctrl+C`, `Ctrl+R`, `Tab`, arrows and other shell shortcuts remain shell input. The menu bar exposes the main app actions. The Search icon opens All; switching filters keeps your query. In All/Aliases/History, `↑` / `↓` select a result and `Enter` inserts it without execution. `Cmd+A` clears the query. Drawer search is a small keyboard-driven filter, not a full-featured editor/IME field. The Output filter shows real match counts; `Enter` / `Shift+Enter` move to the next / previous match. Search follows the selected tab. Switching to Aliases/History or closing the panel clears output highlights; All/Output restores them. All offers Previous/Next buttons for output matches alongside alias/history results; when no alias/history result matches, Enter/Shift+Enter also navigates output matches. The command palette remains available for app actions with `Cmd+K`.

## Local data and privacy

Default data directory:

```text
~/Library/Application Support/shellpresso/
  settings.json
  history.sqlite3
```

The app was previously named **shellwithcoffee**. On first launch (or `./scripts/install.sh`), an existing `~/Library/Application Support/shellwithcoffee/` folder is moved once to the new location; it is never copied or merged into existing shellpresso data. The installer also removes the old `~/Applications/shellwithcoffee.app` bundle when it is not running. A saved Spotify login is read from the old Keychain service `dev.shellwithcoffee.spotify`, re-saved under the new one after a successful refresh, then removed. The bundle identifier changed to `dev.shellpresso.terminal`, so macOS asks again for notification permission.

Directory permissions are `0700`; settings and history database use `0600`. SQLite may create WAL/SHM sidecars. No terminal output or raw keystrokes are saved by the app. History retains the most recent 10,000 completed commands; each query displays up to 200 matching entries. Commands may contain secrets: disable app history before sensitive work. Commands starting with a space are excluded from app history and use a redacted busy indicator while running, retaining Search's busy-state insertion guard. **This does not disable zsh's own history.** Clearing app history is logical deletion, not guaranteed forensic erasure from filesystem snapshots/backups.

Per-session wrapper/config/event files are private and temporary, removed when their owning session closes normally. A crash can leave temporary directories. The live bridge necessarily observes commands even with persisted app history disabled; private app history is not a zero-footprint secure shell mode.

The sidebar never rewrites existing Org files or evaluates source blocks; only an explicit **New file…** action creates a new file. Neovim edits the original file when you save. The viewer accepts UTF-8 files up to 8 MiB. Use **Edit tasks** to open the original file in Neovim, or edit it in Emacs/your preferred editor. This is an Org outline/task viewer, not the complete Emacs Org agenda/export implementation.

## Optional shell appearance and completion

Settings → **Shell & completion** (new tabs only) provides two independent, off-by-default options:

- **Coffee Minimal (Powerlevel10k):** a transparent two-line prompt with directory,
  Git state and a small input marker. No ribbon, frame, OS icon or clock. Remote/root
  identity remains visible. Colours follow the terminal palette; transient prompts
  remain enabled. Requires Powerlevel10k already loaded by your Zsh configuration.
- **Fuzzy Tab completion:** bundled, pinned MIT-licensed `fzf-tab`, using the `fzf`
  executable already on your PATH and your existing `compinit` completion definitions.
  Type a path/command and press Tab, filter candidates, then Enter to insert the
  selection; press Enter again to execute the command. A first Tab may extend the
  common prefix before opening the selector. Escape cancels. No preview commands,
  cloud service or automatic plugin download is configured.

Open a **new tab** after changing either option. Existing sessions are never injected
with reload commands. Turn the options off and open another tab to restore your own
configuration. No `.zshrc` or `.p10k.zsh` is rewritten, and Starship is not initialized.
Nested shells use your usual startup files rather than inheriting these overrides.

Powerlevel10k's profile cache is isolated in the private session directory: while the
user's `.zshrc` loads, `XDG_CACHE_HOME` temporarily points there (other plugins that
cache during startup also see that directory). Its prior value/export state is then
restored, unless the startup file explicitly changed it. The existing Gitstatus cache
is reused. The minimal profile disables instant prompt in that session to avoid an
old-ribbon flash; this can make slow shell startup more visible. Configurations that
load Powerlevel10k before `.zshrc`, or override `XDG_CACHE_HOME` within it, are not
covered by this cache-isolation mechanism. If startup makes `ZDOTDIR` readonly
before `.zshrc`, the bridge initializes at the first prompt without rewriting it.
Coffee Minimal is skipped with a notice because its startup cache cannot be isolated;
your existing prompt is preserved. Plugins must retain the bridge's additive hooks.

Fuzzy completion is loaded after user startup and before the first prompt, when
zsh-autosuggestions normally wraps widgets. It is validated with this Mac's existing
fzf, autosuggestions and modern syntax-highlighting plugins. Custom early widget
wrappers may need their own load-order adjustment; turn the option off if they
conflict. An existing `fzf-tab` installation is left alone. Missing fzf/compinit prints
an actionable notice and keeps ordinary completion; missing Powerlevel10k leaves
the prompt unchanged. No native fzf-tab module is bundled or built.

## Daily quote

`assets/daily-quotes.json` contains **365 original AI-written quotes**, each with a
`date` (`YYYY-MM-DD`) and `quote`. The first dated schedule covers **October 23,
2026 through October 22, 2027**. Quotes advance in date order, not randomly or per
launch. The app bundles the JSON (also available in the installed app's
`Contents/Resources/daily-quotes.json`) and makes **no runtime AI/network calls**.

The header changes at **10:00 AM in the Mac's local timezone**. Before 10 AM it
continues showing the previous day's quote; midnight does not change it. The
existing 250 ms UI poll checks the calendar boundary, so a running, responsive app
updates on its next tick. If the Mac sleeps or the app is closed, the correct
calendar quote appears on wake/next launch; missed days are skipped. No cron job,
background service or notification is needed. After the dated year ends, the same
365-quote sequence repeats so the header does not go blank.

The displayed text is cached by its **10 AM quote date** in the existing private
SQLite `daily_quotes` table. Reopening, hiding/showing the line, clearing command
history and updating the app do not reshuffle a cached period. A quote cached by
an earlier app version is preserved for that period; the new schedule takes over
at the following 10 AM boundary. No command history or user settings are reset.

In **Settings → Workflow & music**, turn **Daily quote** off to hide it. The quiet
line is centered in the header with a subtle theme-accent highlight and automatically
gives way to crowded tabs; its full text and the 10 AM schedule
are visible in Settings. Quotes are original AI-written content, not attributed
quotations from named people.

## Spotify setup (optional)

This controls playback on an existing Spotify player; it does not stream audio inside the terminal. Your Spotify Premium account and a personal Spotify developer app are needed.

1. Open the Spotify drawer (`Cmd+Shift+M`) and use **Spotify developer dashboard** to create a Web API app.
2. Register this exact redirect URI in that app:

   ```text
   http://127.0.0.1:43821/callback
   ```

3. Add your own Spotify account to the developer app's user allowlist.
4. Paste the public **Client ID** into the drawer and choose **Connect Spotify Premium**. Approve access in your browser. No client secret or password belongs in shellpresso.
5. Start a track in Spotify on your phone, desktop app or web player, then refresh the drawer. Controls operate on the active device; restricted devices and unsupported volume controls are handled separately.

Authorization uses PKCE and a temporary loopback callback listener. Refresh tokens are stored in macOS Keychain (service `dev.shellpresso.spotify`, account = Client ID); access tokens remain in memory. Settings contain only the public Client ID and opt-in/UI flags. Disconnect immediately saves the opt-out and stops playback controls while removing the stored refresh token. If Keychain deletion fails, the app stays opted out and offers a cleanup retry in that session rather than claiming success. Complete that retry before quitting; an undeleted credential can remain in Keychain, but startup stays opted out. No terminal commands, output, history or Org content are sent to Spotify.

Spotify is off by default. Once connected, startup can restore that account; a restore that fails transiently (offline, rate limit, server error) retries after its delay while the player is visible, while rejected authorization waits for you to reconnect. Hiding the mini-player persists across restarts. The header player exposes empty playback and errors instead of silently showing only the Spotify name. Playback polls every five seconds while the mini-player or Spotify drawer is visible, with only one refresh pending at a time; HTTP failures retain their status code and actionable cause throughout cooldowns, rather than becoming a generic rate-limit warning. The drawer displays the remaining wait; background and manual refreshes respect it, including Spotify Retry-After. Hiding both pauses regular polling. Browser authorization, network requests and Keychain work run outside the UI thread.

**Validation boundary:** automated checks use offline playback fixtures and a loopback callback fixture, never a real Spotify account, token store or playback device. Live authorization/playback still requires the user's Client ID and consent. OS notification delivery also needs a real permission-enabled manual check.

## Build and install

Requirements: Apple Silicon macOS, Rust 1.96+, Apple Command Line Tools, `curl`, `swift`, `tic`, `iconutil`, `codesign`. The bootstrap script downloads **Zig 0.16.0** into ignored `.tools/` and verifies its published SHA-256. No global compiler installation or Xcode settings changes are needed.

```sh
./scripts/build.sh --locked                # development binary
./scripts/package.sh                      # optimized, ad-hoc signed .app in dist/
./scripts/smoke.sh                         # packaged native GUI + isolated zsh fixtures
./scripts/install.sh                      # ~/Applications/shellpresso.app
open "$HOME/Applications/shellpresso.app"
```

For a faster development package:

```sh
SHELLPRESSO_PROFILE=debug ./scripts/package.sh
```

The installer refuses to overwrite an unrelated application or update a running installed copy. No backup copy is kept. The installer stages and verifies the normal release before replacing the canonical app and updates its Launch Services registration. The bundle includes its pinned Ghostty resource/terminfo files; no separately installed Ghostty is required. Signing is local/ad-hoc, **not Developer ID signing or Apple notarization**.

## Verification

Tests live next to their owning modules; there is no parallel tests tree for app code.

```sh
export ZIG="$PWD/.tools/zig/zig"
cargo fmt --all -- --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
./scripts/smoke.sh
```

The smoke script runs the actual app bundle with private temporary settings, an Org fixture and isolated zsh startup files. The binary validates an empty private sandbox and creates its own trusted fixtures before loading any settings or shell files; ordinary data/ZDOTDIR overrides alone cannot enable smoke mode. It verifies Metal frames, alias discovery, command insertion without execution, explicit Enter, elapsed duration/exit status, SQLite persistence, native copy/paste/search, theme application, 12 sidebar toggles with a full-width multiline prompt and unsubmitted command (checking for duplicates/lost input), and a second session. It also sends keyboard events through GPUI to check tab-switch focus, unified source-filter clicks/query preservation, mixed alias/history results, keyboard selection without execution, real native search counts and next/previous navigation, and clicks the search close button to verify cleanup. The same isolated journey checks tab overflow at minimum window width, background/active tab closure, cancellation (including the last tab), focused-pane preservation when collapsing a split, Org outline auto-refresh, and platform file drops with spaces/quotes. Close/cancel responses use a controlled GPUI prompt fixture; the production app retains native confirmation dialogs. It does not assert every external GUI event, every interactive program or compatibility with arbitrary user plugins. It temporarily uses the system clipboard during its copy/paste checks and restores the previous clipboard item if the test-owned text is still present.

To include the real Neovim keyboard and **Edit tasks → save → sidebar refresh** checks:

```sh
SHELLPRESSO_NVIM_SMOKE=1 ./scripts/smoke.sh
```

These checks use a disposable Org copy and disable user Neovim configuration, plugins,
modelines, swap and editor history. Normal Edit tasks launches keep your configuration.

The optional native chrome check uses GPUI's real offscreen renderer (no Screen Recording permission needed):

```sh
SHELLPRESSO_PROFILE=debug ./scripts/package.sh --features visual-check
./scripts/smoke.sh
```

It exports `.build/ui-start.png`, `ui-history.png` and `ui-settings.png` and checks that the Tasks SVG paints visible pixels. `ui-tasks-light.png`, `ui-tasks-dark.png` and `ui-tasks-large.png` exercise the compact Org outline with Cascadia/alternative fonts, recurring timestamps, custom states, priorities, tags, checkboxes and larger text; the light/dark captures also assert painted semantic colours. `ui-tasks-large-scrolled.png` checks that the last task remains reachable with larger text. `ui-task-menu-empty.png` and `ui-task-menu-file.png` show disabled/available file actions; the smoke journey checks menu keyboard navigation, refresh, dismissal, header editing and new-file selection without launching Finder or native file dialogs. It also exports `ui-terminal-open.png` and `ui-terminal-closed.png` directly from the isolated terminal’s native Metal surface after repeated toggles. `ui-watermark-off.png` and `ui-watermark-dark.png` check native background reload in light/dark states. The other captures contain GPUI chrome only; Ghostty's separate native terminal surface and the macOS title bar are not in those images. `ui-tabs.png` captures the minimum-width tab overflow state; `ui-tab-running.png` captures a real foreground command name and elapsed time in its tab. The same native journey follows an actual directory change and clicks the Settings accordion, verifies toggle persistence in both directions, and opens the command palette from Settings. Search checks additionally export `ui-search-all.png` (combined results), `ui-search.png` (output filter chrome) and `ui-search-terminal.png` (native highlights). The same journey checks daily-quote caching, visibility stability and date rollover, command-palette navigation, safe history insertion, rename/save/cancel, one-shot notification state and Spotify setup validation. OS notifications and the Spotify worker are disabled in smoke mode. `ui-palette.png`, `ui-spotify-setup.png` and `ui-spotify-player-fixture.png` show the panels; `ui-header-player-wide.png` checks the compact player alongside the centered quote. Spotify captures use explicitly fictional playback, not a connected account. Test windows do not request activation. Build a normal release package again before installation; the `visual-check` feature is not needed in the installed app.

The README screenshots are unmodified copies of the isolated visual-check captures.
After running the visual-check commands above, refresh them with:

```sh
cp .build/ui-tasks-light.png docs/screenshots/tasks.png
cp .build/ui-spotify-brand-6.png docs/screenshots/spotify.png
cp .build/ui-shell-options.png docs/screenshots/settings.png
cp .build/ui-search-all.png docs/screenshots/search.png
```

Use only demo fixtures for this gallery, not screenshots of personal terminal
sessions or live Spotify accounts. Copy the images before another smoke run,
which clears previous captures from `.build/`.

macOS window capture may require Screen Recording permission. A passed smoke test is not a substitute for a visual/accessibility audit. The current native backend may log a display-link creation warning and use its rendering fallback. Font bold-italic may be synthesized if the installed family lacks that face.

The watermark asset (`assets/terminal-watermark.png`) is the unchanged 512-pixel rendition of the app logo generated by `scripts/icon.swift`. It is embedded in the binary and materialized in a private temporary PNG for Ghostty; no host-terminal resources or runtime downloads are needed.

## Architecture

```text
GPUI Workspace (Rust)
 ├─ Org parser/viewer                 src/org.rs
 ├─ Settings + coding palettes       src/settings.rs
 ├─ SQLite command history          src/store.rs
 ├─ Optional Spotify worker/PKCE     src/spotify.rs
 └─ Session
     ├─ private zsh bridge          src/shell.rs
     └─ native surface adapter      src/terminal.rs
          └─ gpui-libghostty 0.3.1 → Ghostty/Metal + PTY + real zsh
```

Pinned native dependency: `vendor/gpui-libghostty`. See `vendor/PATCHES.md` for the small integration/build patches and `THIRD_PARTY_NOTICES.md` for attribution. The adapter's tested GPUI baseline is pinned to `gpui-pre` 0.3.4, vendored with a targeted external-drop event fix. `Cargo.lock` locks transitive dependencies. Engine APIs are still evolving; upgrades require another native smoke test, not just compilation.

## Important limits / next work

- Timing covers integrated **local foreground shell commands**, not remote SSH command boundaries, nested shells, individual background jobs or CPU profiling. Legacy scalar `precmd`/`preexec` functions run before hook arrays, so their work may affect measurements. Wall-clock changes can affect persisted durations; live elapsed uses a monotonic clock after observing the event.
- `exec`, abnormal process death or shell hooks removed by plugins can leave an incomplete command without persisted completion. Integration events grow for the session lifetime.
- Full session restore/live process persistence, arbitrary split trees, resizable sidebar/pane handles, horizontal splits, inline Org editing, task focus/timers, project workspaces, Git/ports panels, snippets and AI are **not yet included**.
- Full IME/accessibility coverage, large-scrollback performance, all TUIs/SSH/tmux scenarios and broad plugin compatibility still need extended validation.
- No automatic execution of Org blocks, history entries, aliases or project configuration. No `.zshrc` modifications.

### Cascadia Code font preset

Settings → Font & spacing → Cascadia Code uses the installed Microsoft font's
SemiBold face, explicit `calt` coding ligatures, `ss01` cursive alternates and real
bold/italic faces. The Italic
toggle switches base text between SemiBold Italic and upright SemiBold; application
italic attributes still select the cursive face. Install both `CascadiaCode.ttf`
and `CascadiaCodeItalic.ttf` from Microsoft's official release first; the app does
not download fonts. Other font presets keep their existing behaviour.
