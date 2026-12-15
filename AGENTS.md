# shellpresso

Native macOS terminal application. Rust app/UI (GPUI), Ghostty native Metal engine through pinned gpui-libghostty. No webview. Keep changes local; do not commit, push, branch, or create PRs without explicit request.

## Product requirements
- App name: shellpresso. Clean, compact UI without excessive cards/tabs. Collapsible task sidebar. One top-bar Search control merges aliases, history and terminal output with All/Aliases/History/Output filters. Preserve the query when switching filters; legacy shortcuts open the same panel with the appropriate filter. Configurable coding themes and font; user now prefers Cascadia Code SemiBold with ss01 cursive italics and calt ligatures; Neovim uses Gruvbox Light Hard syntax colours.
- Tasks render a user-selected Org file as source of truth. The sidebar stays view-only; “Edit tasks” explicitly opens that file in a dedicated Neovim tab, reusing its live editor and refreshing the sidebar after saves. Preserve original files until the user saves in the editor. Never execute Org source blocks. Task rendering follows the terminal font preferences, with compact spacing and subtle theme-aware highlighting; do not add per-task edit buttons. Keep the file-edit pencil in the sidebar header beside a `⋯` file-actions menu (New, Open existing, Show in Finder, Refresh). Disable file-dependent actions without a selected file. New file is explicit and must never overwrite existing notes.
- Real interactive zsh, preserve user's startup files/plugins/aliases. Never rewrite user .zshrc. Aliases must come from active session, not parsing a dotfile.
- Track foreground command wall duration in persisted history; no ticking elapsed timer in tabs (user found it distracting for long-lived editors/servers). First-output latency must not be claimed until reliably instrumented.
- Copy/paste, keyboard shortcuts, safely quoted dropped file paths, session management. History/alias selection inserts without auto-execution.
- User authorized building and local installation on this Mac. Do not overwrite existing different apps or kill user processes.

## Implementation
- Native adapter based on MIT gpui-libghostty 0.3.1; retain attribution and document local changes. gpui-pre 0.3.4 is its tested baseline.
- App settings/history under ~/Library/Application Support/shellpresso, private permissions. Renamed from shellwithcoffee: move legacy data/Keychain credentials once, never copy or merge over existing shellpresso data. Per-run integration files private and temporary. No telemetry/cloud sync. Spotify is optional and explicitly opt-in.
- Unit tests belong beside owning modules; avoid parallel test files and unrelated cleanup. Run fmt, test, clippy and packaged smoke test before reporting verified results.
- Build caches/tools are ignored. Use scripts/build.sh and scripts/install.sh. Dependencies locked in Cargo.lock. Do not claim production-ready based only on compilation.
- Packaged builds must use their own Ghostty resources/terminfo, not inherited GHOSTTY_* paths from a host terminal. Native smoke tests use isolated settings and ZDOTDIR; normal installed startup must preserve user configuration.
- Installed app location is ~/Applications/shellpresso.app. Do not replace/restart a running installed copy without checking with the user; open sessions may contain unsaved work.

- UI controls use explicitly colored vector icons, not tiny font-symbol substitutes. Preserve the coffee palette/terminal typography during polish. Use the existing optional visual-check smoke capture for native chrome validation; Ghostty surfaces are separate from GPUI screenshots.

- The user wants no installer backups: replace the canonical app transactionally (roll back only a failed final rename) and keep no ZIP or `.app` copies. Verify the canonical installed binary after an authorized update, and distinguish pending builds from installed fixes.

- Spotify is disabled by default. Use PKCE and macOS Keychain for tokens; never send terminal commands, history or Org contents to Spotify. Automated smoke tests must not access live Spotify accounts, Keychain credentials or OS notifications.

- Daily motivation is a quiet tab-bar line using the 365-entry dated `assets/daily-quotes.json` schedule. Change at 10:00 AM in the Mac’s local timezone (before then, keep the previous day); cache by that effective quote date across restarts. No runtime AI/network calls or background cron; catch up on wake/launch, preserve tab space and the hide option. Center the quote in the header with a subtle theme-accent highlight; hide it rather than overlap crowded tabs or controls.

- The logo watermark belongs behind text in the native Ghostty surface, never a pointer-intercepting overlay. Keep it centered, faint, static, and hideable; preserve user shell prompt/startup files when changing app chrome.

- Coffee Minimal and fzf-tab are independent opt-ins for new shellpresso tabs only. Never rewrite shell dotfiles or initialize a second prompt engine. Keep upstream fzf-tab pinned with MIT attribution; reuse installed fzf/Powerlevel10k, preserve existing plugin installations, and isolate prompt/completion scratch caches.

- Keep the optional Spotify mini-player in the compact top header, not a bottom bar; no idle marketing slogan or separate command/status block. Command palette and full app status belong in Settings (Cmd+K stays available). Tabs show the current directory by default, or the foreground command name while running (no elapsed timer), reverting when it finishes; explicit custom tab names remain an opt-in. Preserve tab close targets and centered-quote crowding rules. Spotify shows its logo, song title, play/pause and next; full metadata stays in its drawer.
- Settings use collapsed-by-default Appearance, Font & spacing, Shell & completion, Workflow & music, and Privacy & files groups; expand one at a time. Boolean preferences use labelled, accessible toggle switches with On/Off state. Do not rewrite shell dotfiles or change settings merely by expanding a group.

- When a shell or dedicated task editor exits, automatically remove only its tab after draining final shell events; preserve surviving tabs/focus and close the window when the last session exits.
- Spotify song search lives in its drawer, separate from terminal search input. Submit explicitly with Enter/Search, show up to 10 track results, and play only on explicit result selection through the existing Spotify device. Keep searches ephemeral and smoke tests offline.

- If this coding agent is running inside shellpresso, prepare and verify an independent one-shot updater before asking the user to quit. Never rely on a child of the terminal surviving shutdown. Check running apps using exact `ps -axo comm=` paths; `pgrep -f` has missed the installed process on this Mac.
- Build and verify before requesting quit. One-shot updates must install the pinned package with `scripts/install.sh --verified-package SHA256`, not rebuild after quit. Require sustained process absence and return to waiting on installer exit 75 if the app reopens; never terminate a reopened app.

- Port Doctor lives in Cmd+K and Settings, not the header. Local TCP snapshots for the current user only; no network probes, credentials, full argv/environment capture or persistence. Associate tabs by verified process ancestry, never directory guesses. Stop requires confirmation and revalidation, sends only SIGTERM to children of live tabs, and protects terminal roots/external processes. Smoke fixtures must not scan or signal real user processes.
