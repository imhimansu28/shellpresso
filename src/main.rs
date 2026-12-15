mod app;
mod git;
mod icons;
mod org;
mod settings;
mod shell;
mod spotify;
mod store;
mod terminal;

fn main() {
    if std::env::args_os().any(|a| a == "--version") {
        println!("shellpresso {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if std::env::args_os().any(|a| a == "--smoke-test") {
        #[cfg(feature = "smoke-test")]
        if let Err(error) = prepare_smoke_sandbox() {
            eprintln!("Run scripts/smoke.sh for isolated smoke testing: {error:#}");
            std::process::exit(2);
        }
        #[cfg(not(feature = "smoke-test"))]
        {
            eprintln!("Smoke testing requires a build with --features smoke-test.");
            std::process::exit(2);
        }
    }

    // Do not inherit another terminal's Ghostty resources. This runs before
    // GPUI/Ghostty or any application worker threads have been started.
    let resources = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent()?.parent().map(|p| p.join("Resources/ghostty")));
    unsafe {
        std::env::remove_var("GHOSTTY_BIN_DIR");
        std::env::remove_var("GHOSTTY_SHELL_FEATURES");
        if let Some(path) = resources.filter(|p| p.is_dir()) {
            std::env::set_var("GHOSTTY_RESOURCES_DIR", path);
        } else {
            std::env::remove_var("GHOSTTY_RESOURCES_DIR");
        }
    }
    if let Err(error) = app::run() {
        fatal(&format!("{error:#}"));
    }
}

/// Accept only the script's empty, private temporary root. In particular, normal
/// data/ZDOTDIR overrides (or symlinks to them) are not smoke fixtures. Inspect no
/// settings or startup files until this contract has passed.
#[cfg(any(test, feature = "smoke-test"))]
fn validate_smoke_root(
    root: &std::path::Path,
    data: &std::path::Path,
    zsh: &std::path::Path,
) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let temporary = std::fs::canonicalize("/tmp")?;
    anyhow::ensure!(
        root.is_absolute()
            && root.parent() == Some(temporary.as_path())
            && root.file_name().is_some_and(|name| {
                name.to_str()
                    .is_some_and(|name| name.starts_with("shellpresso-smoke."))
            }),
        "smoke root must be a dedicated directory directly inside /tmp"
    );
    let metadata = std::fs::symlink_metadata(root)?;
    anyhow::ensure!(
        metadata.is_dir() && metadata.permissions().mode() & 0o777 == 0o700,
        "smoke root must be a private directory, not a symlink"
    );
    anyhow::ensure!(
        std::fs::canonicalize(root)? == root
            && data == root.join("data")
            && zsh == root.join("zsh"),
        "smoke paths do not match the dedicated sandbox"
    );
    anyhow::ensure!(
        std::fs::read_dir(root)?.next().is_none(),
        "smoke root must be empty; refusing existing settings or shell files"
    );
    Ok(())
}

#[cfg(feature = "smoke-test")]
fn prepare_smoke_sandbox() -> anyhow::Result<()> {
    use anyhow::Context;
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    use std::path::PathBuf;

    let path = |name| -> anyhow::Result<PathBuf> {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .with_context(|| format!("missing {name}"))
    };
    let root = path("SHELLPRESSO_SMOKE_ROOT")?;
    let data = path("SHELLPRESSO_DATA_DIR")?;
    let zsh = path("ZDOTDIR")?;
    validate_smoke_root(&root, &data, &zsh)?;
    for name in [
        "data", "zsh", "home", "tmp", "config", "cache", "share", "state",
    ] {
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(root.join(name))?;
    }
    let write = |name: &str, contents: &[u8]| -> anyhow::Result<()> {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(root.join(name))?
            .write_all(contents)?;
        Ok(())
    };
    // Full-width two-line prompt: resizing must not accumulate fragments.
    write(
        "zsh/.zshrc",
        r#"setopt prompt_subst
HISTFILE=$ZDOTDIR/.zsh_history
PROMPT='%F{cyan}SPR-PROMPT${(pl:$((COLUMNS-10))::-:)}%f'$'\n''❯ '
alias spr_smoke_alias='printf alias-ok'
"#
        .as_bytes(),
    )?;
    write(
        "tasks.org",
        b"#+TITLE: Developer workspace
* shellpresso
** TODO Verify native terminal :rust:
   - [X] Render with Ghostty
   - [ ] Complete smoke run
** DONE Preserve Org source
",
    )?;
    write(
        "data/settings.json",
        &serde_json::to_vec(&serde_json::json!({ "org_file": root.join("tasks.org") }))?,
    )?;
    // Optional Neovim TUI fixture, with no user plugins, swap or AI requests.
    write(
        "data/keyboard.lua",
        br#"local dir = vim.env.SHELLPRESSO_DATA_DIR
vim.keymap.set('n', '<CR>', function()
  vim.fn.writefile({'enter'}, dir .. '/keyboard-result', 'a')
end)
vim.keymap.set('n', '<S-CR>', function()
  vim.fn.writefile({'shift-enter'}, dir .. '/keyboard-result', 'a')
  vim.cmd('qa!')
end)
vim.api.nvim_create_autocmd('VimEnter', { callback = function()
  vim.defer_fn(function() vim.fn.writefile({'ready'}, dir .. '/keyboard-ready') end, 500)
end })
vim.defer_fn(function() vim.cmd('qa!') end, 15000)
"#,
    )?;
    // No application workers or shells exist yet. Isolate fallback home/cache
    // paths as well as the explicitly selected settings and startup directories.
    unsafe {
        for (name, directory) in [
            ("HOME", "home"),
            ("TMPDIR", "tmp"),
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_CACHE_HOME", "cache"),
            ("XDG_DATA_HOME", "share"),
            ("XDG_STATE_HOME", "state"),
        ] {
            std::env::set_var(name, root.join(directory));
        }
        std::env::set_var("HISTFILE", zsh.join(".zsh_history"));
    }
    std::env::set_current_dir(root.join("home"))?;
    Ok(())
}

/// Report a startup failure and exit. Apps launched from Finder have no visible
/// stderr, so also show a native alert (skipped for headless smoke runs). The
/// message is passed as an argument, never interpolated into AppleScript.
pub fn fatal(message: &str) -> ! {
    eprintln!("shellpresso: {message}");
    if !std::env::args_os().any(|a| a == "--smoke-test") {
        let _ = std::process::Command::new("/usr/bin/osascript")
            .args([
                "-e",
                "on run argv",
                "-e",
                "display alert \"shellpresso could not start\" message (item 1 of argv) as critical",
                "-e",
                "end run",
                "--",
                message,
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::validate_smoke_root;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::Path;

    fn smoke_root() -> tempfile::TempDir {
        let root = tempfile::Builder::new()
            .prefix("shellpresso-smoke.")
            .tempdir_in(std::fs::canonicalize("/tmp").unwrap())
            .unwrap();
        std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        root
    }

    #[test]
    fn smoke_accepts_only_empty_private_root_and_matching_paths() {
        let root = smoke_root();
        let path = root.path();
        let data = path.join("data");
        let zsh = path.join("zsh");
        validate_smoke_root(path, &data, &zsh).unwrap();
        assert!(validate_smoke_root(path, Path::new(""), &zsh).is_err());
        assert!(validate_smoke_root(path, &data, Path::new("/tmp")).is_err());
        assert!(validate_smoke_root(Path::new(""), &data, &zsh).is_err());
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(validate_smoke_root(path, &data, &zsh).is_err());
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(path.join("settings.json"), "existing fixture").unwrap();
        assert!(validate_smoke_root(path, &data, &zsh).is_err());
    }

    #[test]
    fn smoke_rejects_symlinked_root_and_preexisting_data() {
        let root = smoke_root();
        let other = smoke_root();
        let path = root.path();
        symlink(other.path(), path.join("data")).unwrap();
        assert!(validate_smoke_root(path, &path.join("data"), &path.join("zsh")).is_err());
        std::fs::remove_file(path.join("data")).unwrap();
        // Replace this test-owned directory only; TempDir removes the symlink.
        std::fs::remove_dir(path).unwrap();
        symlink(other.path(), path).unwrap();
        assert!(validate_smoke_root(path, &path.join("data"), &path.join("zsh")).is_err());
    }
}
