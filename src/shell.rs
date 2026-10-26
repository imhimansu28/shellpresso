//! Private, per-session zsh integration. No user startup file is read by Rust or
//! rewritten: zsh itself sources each original at its normal startup stage.
//!
//! Limits: hook arrays are additive and our hooks occupy their first slot. A
//! legacy scalar `precmd`/`preexec` function still runs before the corresponding
//! array (zsh's ordering); we deliberately do not replace such plugin functions.
//! Consequently legacy scalar precmd work can be included in the duration.
//! Later plugins can also reorder/remove hooks. System startup files which
//! redirect ZDOTDIR before a wrapper runs can bypass integration; system files
//! between wrappers see the temporary ZDOTDIR. User startup files and runtime
//! shells see the user's real ZDOTDIR, including changes made during startup.
//! `exec`, SIGKILL, and crashes may leave a Started event without a Finished one.
//! Background jobs are timed only until the foreground prompt returns. Timing is
//! elapsed wall time (clock adjustments can affect it), not CPU or first-output
//! latency. Nothing records terminal output or individual keystrokes.
//!
//! Protocol: every event has exactly six NUL-terminated fields. Reads and partial
//! records are bounded; malformed/oversized complete records are discarded.
//! Private (leading-space), oversized and NUL-containing commands emit only a
//! redacted busy marker and no Finished/history event. Alias snapshots contain
//! normal aliases, bounded to 2 MiB/8192 entries. Non-UTF-8 text is displayed lossy.
//! Event files grow for the session lifetime and are removed with the TempDir;
//! keep this bridge alive until its shell has stopped, and poll once after exit.

use anyhow::{Context, Result, ensure};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use tempfile::TempDir;

const FZF_TAB_FILES: &[(&str, &str)] = &[
    ("LICENSE", include_str!("../vendor/fzf-tab/LICENSE")),
    ("fzf-tab.zsh", include_str!("../vendor/fzf-tab/fzf-tab.zsh")),
    (
        "lib/-ftb-build-module",
        include_str!("../vendor/fzf-tab/lib/-ftb-build-module"),
    ),
    (
        "lib/-ftb-colorize",
        include_str!("../vendor/fzf-tab/lib/-ftb-colorize"),
    ),
    (
        "lib/-ftb-fzf",
        include_str!("../vendor/fzf-tab/lib/-ftb-fzf"),
    ),
    (
        "lib/-ftb-generate-complist",
        include_str!("../vendor/fzf-tab/lib/-ftb-generate-complist"),
    ),
    (
        "lib/-ftb-generate-header",
        include_str!("../vendor/fzf-tab/lib/-ftb-generate-header"),
    ),
    (
        "lib/-ftb-generate-query",
        include_str!("../vendor/fzf-tab/lib/-ftb-generate-query"),
    ),
    (
        "lib/-ftb-preview.tpl",
        include_str!("../vendor/fzf-tab/lib/-ftb-preview.tpl"),
    ),
    (
        "lib/-ftb-version",
        include_str!("../vendor/fzf-tab/lib/-ftb-version"),
    ),
    (
        "lib/ftb-switch-group",
        include_str!("../vendor/fzf-tab/lib/ftb-switch-group"),
    ),
    (
        "lib/ftb-tmux-popup",
        include_str!("../vendor/fzf-tab/lib/ftb-tmux-popup"),
    ),
    (
        "lib/zsh-ls-colors/LICENSE",
        include_str!("../vendor/fzf-tab/lib/zsh-ls-colors/LICENSE"),
    ),
    (
        "lib/zsh-ls-colors/ls-colors.zsh",
        include_str!("../vendor/fzf-tab/lib/zsh-ls-colors/ls-colors.zsh"),
    ),
];

const READ_BYTES: usize = 256 * 1024;
const RECORD_BYTES: usize = 128 * 1024;
const ALIAS_BYTES: usize = 2 * 1024 * 1024;
const ALIAS_COUNT: usize = 8192;
const EVENT_FIELDS: usize = 6;

#[derive(Debug, Clone)]
pub enum ShellEvent {
    /// The live indicator uses the app's monotonic clock; the shell's wall
    /// start time is validated here and carried by the matching Finished event.
    /// Busy-only private commands use `[private]` and have no Finished event;
    /// Ready (or session exit) clears the running state without persisting history.
    Started {
        command: String,
        cwd: String,
    },
    Finished {
        command: String,
        cwd: String,
        started_at: f64,
        duration: f64,
        exit_code: i32,
    },
    Ready {
        cwd: String,
    },
}

/// Quote one POSIX/zsh shell argument, including empty strings and newlines.
/// NUL cannot be represented in an OS argument; callers must not pass it.
pub fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub struct SessionBridge {
    directory: TempDir,
    events: File,
    parser: EventParser,
}

impl SessionBridge {
    pub fn new(coffee_prompt: bool, fuzzy_completion: bool) -> Result<Self> {
        let directory = tempfile::Builder::new()
            .prefix("shellpresso-")
            .tempdir()
            .context("create private shell session directory")?;
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700))?;
        // Do not silently corrupt a non-UTF-8 TMPDIR when constructing shell code.
        let root = directory
            .path()
            .to_str()
            .context("session path is not UTF-8")?;
        write_private(&directory.path().join("integration.zsh"), INTEGRATION)?;
        if coffee_prompt {
            write_private(
                &directory.path().join("coffee-minimal.zsh"),
                include_str!("../assets/shell/coffee-minimal.zsh"),
            )?;
            create_private_dir(&directory.path().join("prompt-cache"))?;
        }
        if fuzzy_completion {
            write_private(
                &directory.path().join("fuzzy-tab.zsh"),
                include_str!("../assets/shell/fuzzy-tab.zsh"),
            )?;
            let plugin = directory.path().join("fzf-tab");
            create_private_dir(&plugin.join("lib/zsh-ls-colors"))?;
            for (name, contents) in FZF_TAB_FILES {
                write_private(&plugin.join(name), contents)?;
            }
        }
        // Our custom launcher bypasses Ghostty's automatic shell detection.
        // Load its pinned prompt markers explicitly, without touching dotfiles.
        write_private(
            &directory.path().join("ghostty-integration.zsh"),
            include_str!(
                "../vendor/gpui-libghostty/vendor/ghostty/src/shell-integration/zsh/ghostty-integration"
            ),
        )?;
        for name in [".zshenv", ".zprofile", ".zshrc", ".zlogin"] {
            write_private(&directory.path().join(name), &startup_wrapper(root, name))?;
        }
        write_private(&directory.path().join("events"), "")?;
        write_private(&directory.path().join("aliases"), "")?;
        let events = File::open(directory.path().join("events"))?;
        Ok(Self {
            directory,
            events,
            parser: EventParser::default(),
        })
    }

    /// A shell command string, not an argv vector. Capture inherited ZDOTDIR
    /// before env redirects it; an unset variable is different from an empty one.
    /// No command is injected into the interactive terminal to query its state.
    pub fn command(&self) -> String {
        format!(
            "/usr/bin/env TERM_PROGRAM=shellpresso TERM_PROGRAM_VERSION={} __SPR_ZDOTDIR_SET=\"${{ZDOTDIR+x}}\" \
             __SPR_ZDOTDIR=\"${{ZDOTDIR-}}\" ZDOTDIR={} /bin/zsh -il",
            env!("CARGO_PKG_VERSION"),
            quote(
                self.directory
                    .path()
                    .to_str()
                    .expect("validated session path")
            )
        )
    }

    /// At most 256 KiB is consumed per poll; incomplete writes wait for the next.
    pub fn poll(&mut self) -> Result<Vec<ShellEvent>> {
        let mut bytes = Vec::new();
        Read::by_ref(&mut self.events)
            .take(READ_BYTES as u64)
            .read_to_end(&mut bytes)
            .context("read shell events")?;
        Ok(self.parser.feed(&bytes))
    }

    /// Read the atomic snapshot populated by the live shell's `$aliases` array.
    /// No dotfile parsing, subprocess queries, or terminal-input injection.
    pub fn aliases(&self) -> Result<Vec<(String, String)>> {
        let mut bytes = Vec::new();
        File::open(self.directory.path().join("aliases"))?
            .take(ALIAS_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= ALIAS_BYTES,
            "shell alias snapshot exceeds limit"
        );
        if bytes.is_empty() {
            return Ok(Vec::new());
        }
        ensure!(bytes.last() == Some(&0), "incomplete shell alias snapshot");
        let mut fields = bytes[..bytes.len() - 1].split(|byte| *byte == 0);
        let mut aliases = Vec::new();
        while let Some(name) = fields.next() {
            ensure!(aliases.len() < ALIAS_COUNT, "too many shell aliases");
            let value = fields.next().context("invalid shell alias snapshot")?;
            ensure!(!name.is_empty(), "empty shell alias name");
            aliases.push((text(name), text(value)));
        }
        aliases.sort_by(|left, right| left.0.cmp(&right.0));
        Ok(aliases)
    }
}

/// Creates `path` and any missing parents as owner-only directories.
fn create_private_dir(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    Ok(())
}

fn write_private(path: &Path, contents: &str) -> Result<()> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?
        .write_all(contents.as_bytes())?;
    Ok(())
}

#[derive(Default)]
struct EventParser {
    pending: Vec<u8>,
    fields: usize,
    oversized: bool,
}

impl EventParser {
    fn feed(&mut self, bytes: &[u8]) -> Vec<ShellEvent> {
        let mut events = Vec::new();
        for &byte in bytes {
            if !self.oversized {
                if self.pending.len() == RECORD_BYTES {
                    self.pending.clear();
                    self.oversized = true;
                } else {
                    self.pending.push(byte);
                }
            }
            if byte == 0 {
                self.fields += 1;
                if self.fields == EVENT_FIELDS {
                    if !self.oversized
                        && let Some(event) = parse_record(&self.pending)
                    {
                        events.push(event);
                    }
                    self.pending.clear();
                    self.fields = 0;
                    self.oversized = false;
                }
            }
        }
        events
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn number(bytes: &[u8]) -> Option<f64> {
    let value: f64 = std::str::from_utf8(bytes).ok()?.parse().ok()?;
    (value.is_finite() && value >= 0.0).then_some(value)
}

fn parse_record(record: &[u8]) -> Option<ShellEvent> {
    let fields: Vec<_> = record.split(|byte| *byte == 0).collect();
    let [kind, command, cwd, started, duration, code, b""] = fields.as_slice() else {
        return None;
    };
    match *kind {
        b"S" if duration.is_empty() && code.is_empty() => {
            number(started)?;
            Some(ShellEvent::Started {
                command: text(command),
                cwd: text(cwd),
            })
        }
        b"P" if command.is_empty() && duration.is_empty() && code.is_empty() => {
            number(started)?;
            Some(ShellEvent::Started {
                command: "[private]".into(),
                cwd: text(cwd),
            })
        }
        b"F" => Some(ShellEvent::Finished {
            command: text(command),
            cwd: text(cwd),
            started_at: number(started)?,
            duration: number(duration)?,
            exit_code: std::str::from_utf8(code).ok()?.parse().ok()?,
        }),
        b"R" if command.is_empty()
            && started.is_empty()
            && duration.is_empty()
            && code.is_empty() =>
        {
            Some(ShellEvent::Ready { cwd: text(cwd) })
        }
        _ => None,
    }
}

fn startup_wrapper(root: &str, name: &str) -> String {
    let mut script =
        String::from("# Generated per-session wrapper; original files remain untouched.\n");
    if name == ".zshenv" {
        script.push_str(&format!("builtin typeset -g __spr_root={}\n", quote(root)));
        script.push_str(
            "builtin typeset -g __spr_zd_set=${__SPR_ZDOTDIR_SET-}\n\
             builtin typeset -g __spr_zd=${__SPR_ZDOTDIR-}\n\
             builtin typeset -g __spr_zd_type=scalar-export\n\
             builtin unset __SPR_ZDOTDIR_SET __SPR_ZDOTDIR\n",
        );
    }
    script.push_str(
        "if [[ -n $__spr_zd_set ]]; then\n\
           ZDOTDIR=$__spr_zd\n\
           if [[ $__spr_zd_type == *export* ]]; then\n\
             builtin typeset -gx ZDOTDIR\n\
           else\n\
             builtin typeset -g +x ZDOTDIR\n\
           fi\n\
         else\n\
           builtin unset ZDOTDIR\n\
         fi\n",
    );
    // macOS /etc/zshrc runs while ZDOTDIR is our session dir and defaults
    // HISTFILE to ${ZDOTDIR:-$HOME}/.zsh_history. Point it back at the user's
    // real location before their files run, or history would vanish with the tab.
    script.push_str(
        "if [[ ${HISTFILE-} == \"$__spr_root\"/* ]]; then\n\
           HISTFILE=${ZDOTDIR:-$HOME}/${HISTFILE:t}\n\
         fi\n",
    );
    if name == ".zshrc" {
        // P10k caches its profile outside .p10k.zsh. Isolate startup caches so
        // our app-only profile never replaces another terminal's instant prompt.
        script.push_str(r#"if [[ -r "$__spr_root/coffee-minimal.zsh" ]]; then
  builtin typeset -g __spr_cache_set=${XDG_CACHE_HOME+x} __spr_cache=${XDG_CACHE_HOME-} __spr_cache_type=${(t)XDG_CACHE_HOME-}
  # Reuse the existing daemon instead of downloading it into each private cache.
  if [[ -z ${GITSTATUS_CACHE_DIR-} ]]; then
    builtin typeset -g GITSTATUS_CACHE_DIR=${XDG_CACHE_HOME:-$HOME/.cache}/gitstatus
  fi
  builtin export XDG_CACHE_HOME="$__spr_root/prompt-cache"
fi
"#);
    }
    // Source at file scope, not in a function: user typeset/options/return must
    // behave as they do in a regular startup file. Re-evaluate ZDOTDIR each stage.
    script.push_str(&format!(
        "if [[ -r \"${{ZDOTDIR-$HOME}}/{name}\" ]]; then\n\
           builtin source \"${{ZDOTDIR-$HOME}}/{name}\"\n\
         fi\n"
    ));
    if name == ".zshrc" {
        script.push_str(
            r#"if [[ -r "$__spr_root/coffee-minimal.zsh" ]]; then
  if [[ ${XDG_CACHE_HOME-} == "$__spr_root/prompt-cache" ]]; then
    if [[ -n $__spr_cache_set ]]; then
      XDG_CACHE_HOME=$__spr_cache
      if [[ $__spr_cache_type == *export* ]]; then
        builtin typeset -gx XDG_CACHE_HOME
      else
        builtin typeset -g +x XDG_CACHE_HOME
      fi
    else
      builtin unset XDG_CACHE_HOME
    fi
  fi
  builtin unset __spr_cache_set __spr_cache __spr_cache_type
fi
"#,
        );
    }
    let coffee = r#"[[ ! -r "$__spr_root/coffee-minimal.zsh" ]] || builtin source "$__spr_root/coffee-minimal.zsh"
"#;
    let initialize = r#"[[ ! -r "$__spr_root/fuzzy-tab.zsh" ]] || builtin source "$__spr_root/fuzzy-tab.zsh"
# Only our integration gets normalized options. User startup options survive.
() {
  builtin emulate -L zsh
  builtin setopt no_aliases
  builtin source "$__spr_root/integration.zsh"
}
builtin unset __spr_zd_set __spr_zd __spr_zd_type
"#;
    if name != ".zlogin" {
        script.push_str(
            r#"if [[ -o rcs ]]; then
  if [[ ${(t)ZDOTDIR-} == *readonly* ]]; then
    # Do not assign/unset a user's readonly ZDOTDIR. Let zsh load the remaining
    # startup files natively, at file scope, then install the bridge at the prompt.
    function __spr_deferred_init {
      builtin emulate -L zsh
      builtin setopt no_aliases
      precmd_functions=(${precmd_functions:#__spr_deferred_init})
"#,
        );
        if name == ".zshrc" {
            script.push_str(coffee);
        } else {
            // Native startup bypasses our .zshrc cache isolation in this case.
            // Do not apply an app-only p10k profile against shared user caches.
            script.push_str(r#"[[ ! -r "$__spr_root/coffee-minimal.zsh" ]] || builtin print -u2 -- 'shellpresso: readonly ZDOTDIR keeps your startup prompt; Coffee Minimal needs a writable ZDOTDIR before .zshrc.'
"#);
        }
        script.push_str(initialize);
        script.push_str(
            r#"      __spr_precmd
      builtin unfunction __spr_deferred_init
    }
    builtin typeset -ga precmd_functions
    precmd_functions=(__spr_deferred_init ${precmd_functions:#__spr_deferred_init})
  else
    __spr_zd_set=${ZDOTDIR+x}
    __spr_zd=${ZDOTDIR-}
    __spr_zd_type=${(t)ZDOTDIR-}
    builtin export ZDOTDIR=$__spr_root
  fi
else
"#,
        );
    }
    script.push_str(coffee);
    script.push_str(initialize);
    if name != ".zlogin" {
        script.push_str("fi\n");
    }
    script
}

const INTEGRATION: &str = r#"# Loaded after user startup; inherited by neither nested zsh nor subprocesses.
builtin zmodload zsh/datetime 2>/dev/null || return 0
builtin zmodload zsh/parameter 2>/dev/null || return 0
builtin typeset -g __spr_active=0 __spr_command='' __spr_cwd='' __spr_started=0

function __spr_preexec {
    builtin local __spr_now=$EPOCHREALTIME
    builtin emulate -L zsh
    builtin local LC_ALL=C
    __spr_active=0
    # $1 is the command just accepted by zsh, never a historical fc entry.
    [[ -z $1 ]] && return 0
    # Leading-space commands and the user's HISTORY_IGNORE pattern are private.
    if [[ $1 == ' '* || $1 == *$'\0'* || ${#1} -gt 65536 ||
          ( -n ${HISTORY_IGNORE-} && ${1%$'\n'} == ${~HISTORY_IGNORE} ) ]]; then
        # Never put private text in the event file or a Finished/history event.
        # The generic Started decoded from P protects insertion until Ready/exit.
        __spr_command='' __spr_cwd='' __spr_started=0
        builtin printf '%s\0' P '' "$PWD" "$__spr_now" '' '' >> "$__spr_root/events"
        return 0
    fi
    __spr_command=$1
    __spr_cwd=$PWD
    __spr_started=$__spr_now
    __spr_active=1
    builtin printf '%s\0' S "$__spr_command" "$__spr_cwd" "$__spr_started" '' '' >> "$__spr_root/events"
    return 0
}

function __spr_finish {
    builtin emulate -L zsh
    [[ $__spr_active == 1 ]] || return 0
    builtin local -F 6 __spr_elapsed
    (( __spr_elapsed = $2 - __spr_started ))
    (( __spr_elapsed < 0 )) && __spr_elapsed=0
    __spr_active=0
    builtin printf '%s\0' F "$__spr_command" "$__spr_cwd" "$__spr_started" "$__spr_elapsed" "$1" >> "$__spr_root/events"
    return 0
}

function __spr_snapshot {
    # The subshell confines umask/locale/options; mv publishes a complete inode.
    (
        builtin emulate -L zsh
        builtin umask 077
        builtin local LC_ALL=C __spr_key __spr_value
        builtin local -i __spr_bytes=0 __spr_count=0 __spr_size=0
        {
            for __spr_key in ${(ok)aliases}; do
                __spr_value=${aliases[$__spr_key]}
                [[ $__spr_key == *$'\0'* || $__spr_value == *$'\0'* ]] && continue
                (( __spr_size = ${#__spr_key} + ${#__spr_value} + 2 ))
                (( __spr_bytes + __spr_size > 2097152 || __spr_count >= 8192 )) && break
                builtin printf '%s\0%s\0' "$__spr_key" "$__spr_value"
                (( __spr_bytes += __spr_size, __spr_count += 1 ))
            done
            builtin true
        } >| "$__spr_root/aliases.next" &&
            command /bin/mv -f -- "$__spr_root/aliases.next" "$__spr_root/aliases"
    ) 2>/dev/null
    return 0
}

function __spr_precmd {
    # Capture both BEFORE emulate, declarations, I/O, or prompt-array plugins.
    builtin local __spr_exit=$? __spr_now=$EPOCHREALTIME
    builtin emulate -L zsh
    __spr_finish "$__spr_exit" "$__spr_now"
    __spr_snapshot
    builtin printf '%s\0' R '' "$PWD" '' '' '' >> "$__spr_root/events"
    return 0
}

function __spr_zshexit {
    builtin local __spr_exit=$? __spr_now=$EPOCHREALTIME
    builtin emulate -L zsh
    __spr_finish "$__spr_exit" "$__spr_now"
    return 0
}

# Prepend rather than replace hooks installed by the user's plugins.
builtin typeset -ga preexec_functions precmd_functions zshexit_functions
preexec_functions=(__spr_preexec ${preexec_functions:#__spr_preexec})
precmd_functions=(__spr_precmd ${precmd_functions:#__spr_precmd})
zshexit_functions=(__spr_zshexit ${zshexit_functions:#__spr_zshexit})

# Semantic prompt boundaries let Ghostty resize multiline prompts correctly.
# Only prompt/CWD integration: no PATH, sudo, SSH, title or cursor overrides.
builtin typeset -g GHOSTTY_SHELL_FEATURES=''
builtin source "$__spr_root/ghostty-integration.zsh"
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    unsafe extern "C" {
        fn setsid() -> std::ffi::c_int;
    }
    use std::thread;
    use std::time::{Duration, Instant};

    #[test]
    fn quoting_round_trips_without_execution() {
        let value = "a'b\n$(touch should-not-exist); \\";
        let output = Command::new("/bin/sh")
            .args(["-c", &format!("printf %s {}", quote(value))])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, value.as_bytes());
        assert_eq!(quote(""), "''");
    }

    #[test]
    fn parser_waits_for_partial_writes_and_bounds_bad_records() {
        let mut parser = EventParser::default();
        assert!(parser.feed(b"S\x00echo a\nb\x00/tmp\x00").is_empty());
        let events = parser.feed(b"1.25\x00\x00\x00F\x00echo a\nb\x00/tmp\x001.25\x000.5\x007\x00");
        assert!(
            matches!(&events[0], ShellEvent::Started { command, .. } if command == "echo a\nb")
        );
        assert!(matches!(
            events[1],
            ShellEvent::Finished {
                exit_code: 7,
                duration: 0.5,
                ..
            }
        ));
        assert!(parser.feed(&vec![b'x'; RECORD_BYTES + 1]).is_empty());
        assert!(parser.pending.len() <= RECORD_BYTES);
        let events = parser.feed(b"\x00\x00\x00\x00\x00\x00R\x00\x00/tmp\x00\x00\x00\x00");
        assert!(matches!(&events[..], [ShellEvent::Ready { cwd }] if cwd == "/tmp"));
        assert!(parser.feed(b"F\x00x\x00/\x00NaN\x001\x000\x00").is_empty());
        let events = parser.feed(b"P\x00\x00/tmp\x001.25\x00\x00\x00");
        assert!(matches!(&events[..], [ShellEvent::Started { command, cwd }]
            if command == "[private]" && cwd == "/tmp"));
        for malformed in [
            &b"P\x00secret\x00/tmp\x001.25\x00\x00\x00"[..],
            &b"P\x00\x00/tmp\x00NaN\x00\x00\x00"[..],
            &b"P\x00\x00/tmp\x001.25\x000.5\x00\x00"[..],
        ] {
            assert!(parser.feed(malformed).is_empty());
        }
    }

    #[test]
    fn readonly_zdotdir_defers_until_startup_finishes_and_private_commands_stay_busy() {
        for readonly_at in [".zshenv", ".zprofile", ".zshrc"] {
            let home = tempfile::tempdir().unwrap();
            for (index, name) in [".zshenv", ".zprofile", ".zshrc", ".zlogin"]
                .iter()
                .enumerate()
            {
                let mut contents = format!(
                    "unsetopt global_rcs\nprint -r -- {name} >> \"$HOME/order\"\n\
                     [[ $ZDOTDIR == $HOME ]] || exit 91\n\
                     typeset fixture_stage_{index}=yes\n"
                );
                if *name == readonly_at {
                    contents.push_str("typeset -gr ZDOTDIR=$HOME\n");
                }
                if *name == ".zshrc" {
                    contents.push_str(
                        "PS1=''\nPS2=''\nsetopt nounset hist_ignore_space\n\
                        alias fixture_alias='printf fixture'\n\
                        fixture_prompt() { print -r -- plugin >> \"$HOME/plugins\"; }\n\
                        precmd_functions+=(fixture_prompt)\n\
                        print -r -- \"${XDG_CACHE_HOME-unset}\" > \"$HOME/startup-cache\"\n\
                        p10k() { print -r -- reloaded > \"$HOME/profile\"; }\n",
                    );
                }
                if *name == ".zlogin" {
                    contents.push_str("(( $+functions[__spr_preexec] == 0 )) || exit 92\n");
                }
                fs::write(home.path().join(name), contents).unwrap();
            }
            let mut bridge = SessionBridge::new(true, false).unwrap();
            let mut launch = Command::new("/bin/sh");
            unsafe {
                launch.pre_exec(|| {
                    if setsid() == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            let mut child = launch
                .args(["-c", &bridge.command()])
                .env_clear()
                .env("HOME", home.path())
                .env("ZDOTDIR", home.path())
                .env("PATH", "/usr/bin:/bin")
                .env("TERM", "dumb")
                .current_dir(home.path())
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(File::create(home.path().join("stderr")).unwrap())
                .spawn()
                .unwrap();
            let mut input = child.stdin.take().unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut events = Vec::new();
            loop {
                events.extend(bridge.poll().unwrap());
                if events
                    .iter()
                    .any(|event| matches!(event, ShellEvent::Ready { .. }))
                {
                    break;
                }
                if Instant::now() >= deadline || child.try_wait().unwrap().is_some() {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!(
                        "readonly at {readonly_at}: {}",
                        fs::read_to_string(home.path().join("stderr")).unwrap()
                    );
                }
                thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(
                fs::read_to_string(home.path().join("order")).unwrap(),
                ".zshenv\n.zprofile\n.zshrc\n.zlogin\n"
            );
            assert!(
                bridge
                    .aliases()
                    .unwrap()
                    .contains(&("fixture_alias".into(), "printf fixture".into()))
            );
            assert!(
                events
                    .iter()
                    .all(|event| matches!(event, ShellEvent::Ready { .. }))
            );
            if readonly_at == ".zshrc" {
                assert_eq!(
                    fs::read_to_string(home.path().join("profile")).unwrap(),
                    "reloaded\n"
                );
                assert_eq!(
                    fs::read_to_string(home.path().join("startup-cache"))
                        .unwrap()
                        .trim(),
                    bridge
                        .directory
                        .path()
                        .join("prompt-cache")
                        .to_str()
                        .unwrap()
                );
            } else {
                assert!(!home.path().join("profile").exists());
                assert_eq!(
                    fs::read_to_string(home.path().join("startup-cache")).unwrap(),
                    "unset\n"
                );
            }
            events.clear();
            // Keep the private foreground read blocked: observe Started before
            // releasing it, exactly when the app must refuse history insertion.
            writeln!(
                input,
                " read -r reply; print -r -- private-finished > \"$HOME/private-finished\""
            )
            .unwrap();
            loop {
                events.extend(bridge.poll().unwrap());
                if events.iter().any(|event| matches!(event, ShellEvent::Started { command, .. } if command == "[private]")) {
                    break;
                }
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("private foreground command did not report busy");
                }
                thread::sleep(Duration::from_millis(10));
            }
            assert!(!home.path().join("private-finished").exists());
            assert!(
                !events
                    .iter()
                    .any(|event| matches!(event, ShellEvent::Finished { .. }))
            );
            writeln!(input, "private-input-secret").unwrap();
            writeln!(input, "print -r -- \"${{fixture_stage_0}}|${{fixture_stage_1}}|${{fixture_stage_2}}|${{fixture_stage_3}}|${{options[nounset]}}|${{(t)ZDOTDIR}}|$ZDOTDIR\" > \"$HOME/runtime\"").unwrap();
            writeln!(input, "exit 0").unwrap();
            drop(input);
            loop {
                if let Some(exit) = child.try_wait().unwrap() {
                    assert!(exit.success());
                    break;
                }
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("isolated readonly zsh did not exit");
                }
                thread::sleep(Duration::from_millis(10));
            }
            events.extend(bridge.poll().unwrap());
            let private_start = events
                .iter()
                .position(|event| {
                    matches!(event,
                        ShellEvent::Started { command, .. } if command == "[private]"
                    )
                })
                .unwrap();
            assert!(matches!(
                events[private_start + 1],
                ShellEvent::Ready { .. }
            ));
            assert_eq!(
                events
                    .iter()
                    .filter(|event| matches!(event, ShellEvent::Finished { .. }))
                    .count(),
                2
            );
            let raw = fs::read(bridge.directory.path().join("events")).unwrap();
            let raw = String::from_utf8_lossy(&raw);
            assert!(!raw.contains("private-finished"));
            assert!(!raw.contains("private-input-secret"));
            let runtime = fs::read_to_string(home.path().join("runtime")).unwrap();
            assert!(runtime.starts_with("yes|yes|yes|yes|on|"), "{runtime}");
            assert!(runtime.contains("readonly"), "{runtime}");
            assert!(
                runtime.trim_end().ends_with(home.path().to_str().unwrap()),
                "{runtime}"
            );
            assert!(
                fs::read_to_string(home.path().join("plugins"))
                    .unwrap()
                    .lines()
                    .count()
                    >= 2
            );
            let stderr = fs::read_to_string(home.path().join("stderr")).unwrap();
            for error in [
                "read-only variable",
                "parameter not set",
                "command not found",
                "parse error",
            ] {
                assert!(
                    !stderr.contains(error),
                    "readonly at {readonly_at}: {stderr}"
                );
            }
        }
    }

    #[test]
    fn history_ignore_commands_stay_private() {
        let home = tempfile::tempdir().unwrap();
        fs::write(
            home.path().join(".zshrc"),
            "unsetopt global_rcs\nPS1=''\nHISTORY_IGNORE='(true ignored*)'\n",
        )
        .unwrap();
        let mut bridge = SessionBridge::new(false, false).unwrap();
        let mut launch = Command::new("/bin/sh");
        unsafe {
            launch.pre_exec(|| {
                if setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = launch
            .args(["-c", &bridge.command()])
            .env_clear()
            .env("HOME", home.path())
            .env("PATH", "/usr/bin:/bin")
            .env("TERM", "dumb")
            .current_dir(home.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        writeln!(input, "true ignored-secret").unwrap();
        writeln!(input, "true visible").unwrap();
        writeln!(input, "exit").unwrap();
        drop(input);
        let deadline = Instant::now() + Duration::from_secs(10);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("isolated zsh did not exit");
            }
            thread::sleep(Duration::from_millis(10));
        }
        let events = bridge.poll().unwrap();
        assert!(events.iter().any(|event| matches!(event,
            ShellEvent::Finished { command, .. } if command == "true visible")));
        assert!(!events.iter().any(|event| match event {
            ShellEvent::Started { command, .. } | ShellEvent::Finished { command, .. } =>
                command.contains("ignored-secret"),
            _ => false,
        }));
    }

    #[test]
    fn global_zshrc_default_history_stays_in_the_users_home() {
        // macOS /etc/zshrc defaults HISTFILE from ZDOTDIR, which is our session
        // dir at that moment. Other tests disable global rcs and can't see this.
        if !fs::read_to_string("/etc/zshrc").is_ok_and(|rc| rc.contains("HISTFILE=")) {
            return;
        }
        let home = tempfile::tempdir().unwrap();
        let seen = home.path().join("histfile");
        fs::write(
            home.path().join(".zshrc"),
            format!(
                "print -r -- \"$HISTFILE\" > {}\n",
                quote(seen.to_str().unwrap())
            ),
        )
        .unwrap();
        let bridge = SessionBridge::new(false, false).unwrap();
        let mut launch = Command::new("/bin/sh");
        // As above: a new session keeps zsh off the test runner's terminal.
        unsafe {
            launch.pre_exec(|| {
                if setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = launch
            .args(["-c", &bridge.command()])
            .env_clear()
            .env("HOME", home.path())
            .env("PATH", "/usr/bin:/bin")
            .env("TERM", "dumb")
            .current_dir(home.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        writeln!(child.stdin.take().unwrap(), "exit").unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("isolated zsh did not exit");
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            fs::read_to_string(&seen).unwrap().trim(),
            home.path().join(".zsh_history").to_str().unwrap()
        );
    }

    #[test]
    fn real_zsh_startup_live_alias_command_and_exit() {
        for enhanced in [false, true] {
            let home = tempfile::tempdir().unwrap();
            let initial = home.path().join("initial config");
            let redirected = home.path().join("redirected config");
            fs::create_dir(&initial).unwrap();
            fs::create_dir(&redirected).unwrap();
            // All startup files in this test are fake; never consult user dotfiles.
            fs::write(home.path().join(".zshenv"), "exit 99\n").unwrap();
            fs::write(
                initial.join(".zshenv"),
                format!(
                    "unsetopt global_rcs\nprint -r -- env >> \"$HOME/order\"\nexport ZDOTDIR={}\n",
                    quote(redirected.to_str().unwrap())
                ),
            )
            .unwrap();
            fs::write(
                redirected.join(".zprofile"),
                "print -r -- profile >> \"$HOME/order\"\n",
            )
            .unwrap();
            fs::write(
                redirected.join(".zshrc"),
                "print -r -- rc >> \"$HOME/order\"\nPS1=''\nPS2=''\n\
             setopt hist_ignore_space\nHISTFILE=$HOME/history\nHISTSIZE=100\n\
             alias startup_alias='printf startup'\n\
             fixture_prompt() { sleep 0.05; print -r -- plugin >> \"$HOME/plugins\"; }\n\
             precmd_functions=(fixture_prompt)\n\
             unset ZDOTDIR\nsetopt nounset\n",
            )
            .unwrap();
            fs::write(
                home.path().join(".zlogin"),
                format!(
                    "print -r -- login >> \"$HOME/order\"\nexport ZDOTDIR={}\n",
                    quote(redirected.to_str().unwrap())
                ),
            )
            .unwrap();
            fs::write(
                home.path().join("history"),
                "echo old-history-must-not-be-imported\n",
            )
            .unwrap();
            // The profile uses the real completion system; this fixture only stands
            // in for external fzf and p10k, which aren't build prerequisites.
            if enhanced {
                std::os::unix::fs::symlink("/usr/bin/true", home.path().join("fzf")).unwrap();
                let mut rc = OpenOptions::new()
                    .append(true)
                    .open(redirected.join(".zshrc"))
                    .unwrap();
                rc.write_all(br#"unsetopt nounset
autoload -Uz compinit; compinit -D
p10k() { print -r -- "$1|${(j:,:)POWERLEVEL9K_LEFT_PROMPT_ELEMENTS}|${POWERLEVEL9K_BACKGROUND-x}|${POWERLEVEL9K_MULTILINE_FIRST_PROMPT_PREFIX-x}" > "$HOME/profile"; }
print -r -- "$XDG_CACHE_HOME" > "$HOME/startup-cache"
setopt nounset
"#).unwrap();
            }
            let mut bridge = SessionBridge::new(enhanced, enhanced).unwrap();
            assert_eq!(
                fs::metadata(bridge.directory.path())
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
            for entry in fs::read_dir(bridge.directory.path()).unwrap() {
                let meta = entry.unwrap().metadata().unwrap();
                assert_eq!(
                    meta.permissions().mode() & 0o777,
                    if meta.is_dir() { 0o700 } else { 0o600 }
                );
            }
            let mut launch = Command::new("/bin/sh");
            // A new session prevents interactive zsh from reopening the test runner's
            // controlling terminal instead of reading its isolated stdin pipe.
            unsafe {
                launch.pre_exec(|| {
                    if setsid() == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            let mut child = launch
                .args(["-c", &bridge.command()])
                .env_clear()
                .env("HOME", home.path())
                .env("ZDOTDIR", &initial)
                .env("PATH", format!("{}:/usr/bin:/bin", home.path().display()))
                .env("TERM", "dumb")
                .current_dir(home.path())
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(File::create(home.path().join("stderr")).unwrap())
                .spawn()
                .unwrap();
            let mut input = child.stdin.take().unwrap();
            let mut events = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                events.extend(bridge.poll().unwrap());
                if events
                    .iter()
                    .any(|event| matches!(event, ShellEvent::Ready { .. }))
                {
                    break;
                }
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("isolated zsh did not become ready");
                }
                thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(
                events.len(),
                1,
                "startup/history must not become command events"
            );
            assert!(
                bridge
                    .aliases()
                    .unwrap()
                    .contains(&("startup_alias".into(), "printf startup".into()))
            );
            assert_eq!(
                fs::read_to_string(home.path().join("order")).unwrap(),
                "env\nprofile\nrc\nlogin\n"
            );
            writeln!(input, "alias live_alias='printf live'; print -r -- \"${{XDG_CACHE_HOME-unset}}|${{+functions[enable-fzf-tab]}}\" > \"$HOME/enhancements\"").unwrap();
            writeln!(input, "sleep 0.02; false").unwrap();
            writeln!(input, " print -r -- private-command >/dev/null").unwrap();
            writeln!(
                input,
                "print -r -- \"$ZDOTDIR\" > \"$HOME/runtime-zdotdir\""
            )
            .unwrap();
            writeln!(input, "exit 7").unwrap();
            drop(input);
            let exit = loop {
                if let Some(exit) = child.try_wait().unwrap() {
                    break exit;
                }
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!(
                        "isolated zsh did not exit: {}; events={:?}",
                        fs::read_to_string(home.path().join("stderr")).unwrap(),
                        bridge.poll().unwrap()
                    );
                }
                thread::sleep(Duration::from_millis(10));
            };
            assert_eq!(exit.code(), Some(7));
            assert_eq!(
                fs::read_to_string(home.path().join("enhancements"))
                    .unwrap()
                    .trim(),
                if enhanced { "unset|1" } else { "unset|0" }
            );
            if enhanced {
                assert_eq!(
                    fs::read_to_string(home.path().join("profile"))
                        .unwrap()
                        .trim(),
                    "reload|context,dir,vcs,newline,prompt_char||"
                );
                assert_eq!(
                    fs::read_to_string(home.path().join("startup-cache"))
                        .unwrap()
                        .trim(),
                    bridge
                        .directory
                        .path()
                        .join("prompt-cache")
                        .to_str()
                        .unwrap()
                );
            }
            let stderr = fs::read_to_string(home.path().join("stderr")).unwrap();
            for error in [
                "parameter not set",
                "command not found",
                "no such file",
                "parse error",
                "shellpresso:",
            ] {
                assert!(!stderr.contains(error), "enhanced={enhanced}: {stderr}");
            }
            events.extend(bridge.poll().unwrap());
            assert!(
                bridge
                    .aliases()
                    .unwrap()
                    .contains(&("live_alias".into(), "printf live".into()))
            );
            assert_eq!(
                fs::read_to_string(home.path().join("runtime-zdotdir"))
                    .unwrap()
                    .trim(),
                redirected.to_str().unwrap()
            );
            assert!(
                fs::read_to_string(home.path().join("plugins"))
                    .unwrap()
                    .lines()
                    .count()
                    >= 4
            );
            assert!(events.iter().any(|event| matches!(event,
                ShellEvent::Finished { command, exit_code: 1, duration, .. }
                if command == "sleep 0.02; false" && *duration >= 0.015 && *duration < 1.0
            )));
            assert!(events.iter().any(|event| matches!(event,
                ShellEvent::Finished { command, exit_code: 7, .. } if command == "exit 7"
            )));
            assert!(!events.iter().any(|event| match event {
                ShellEvent::Started { command, .. } | ShellEvent::Finished { command, .. } =>
                    command.contains("private-command") || command.contains("old-history"),
                _ => false,
            }));
            let starts = events
                .iter()
                .filter(|event| matches!(event, ShellEvent::Started { .. }))
                .count();
            let finishes = events
                .iter()
                .filter(|event| matches!(event, ShellEvent::Finished { .. }))
                .count();
            assert_eq!(starts, 5);
            assert_eq!(finishes, 4);
            assert_eq!(
                events
                    .iter()
                    .filter(|event| matches!(event,
                        ShellEvent::Started { command, .. } if command == "[private]"
                    ))
                    .count(),
                1
            );
            let raw = fs::read(bridge.directory.path().join("events")).unwrap();
            assert!(!String::from_utf8_lossy(&raw).contains("private-command"));
        }
    }
}
