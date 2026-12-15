//! Read-only local Git and project discovery. Runs off the UI thread with
//! `--no-optional-locks` so background refreshes never contend on `.git/index.lock`.
use anyhow::Result;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const MAX_FILES: usize = 200;
const MAX_PROJECTS: usize = 24;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    pub status: String,
    pub rel_path: String,
    pub abs_path: PathBuf,
}

impl ChangedFile {
    pub fn matches(&self, query: &str) -> bool {
        matches_words(&format!("{} {}", self.status, self.rel_path), query)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectEntry {
    pub name: String,
    pub path: PathBuf,
    pub branch: Option<String>,
    pub is_worktree: bool,
    pub org_candidate: Option<PathBuf>,
}

impl ProjectEntry {
    pub fn matches(&self, query: &str) -> bool {
        let branch = self.branch.as_deref().unwrap_or("");
        matches_words(
            &format!("{} {} {}", self.name, self.path.display(), branch),
            query,
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub repo_root: Option<PathBuf>,
    pub branch: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub files: Vec<ChangedFile>,
    pub projects: Vec<ProjectEntry>,
}

pub fn scan(active_cwd: &Path, recent_cwds: &[String]) -> Result<Snapshot> {
    let mut snapshot = Snapshot::default();
    let mut seen_projects = HashSet::new();

    if let Some(root) = detect_repo_root(active_cwd) {
        if let Some(status_bytes) = run_git(
            &root,
            &[
                "status",
                "--porcelain=v2",
                "-b",
                "-z",
                "--untracked-files=all",
            ],
        ) {
            let (branch, ahead, behind, files) = parse_status_z(&root, &status_bytes);
            snapshot.branch = branch;
            snapshot.ahead = ahead;
            snapshot.behind = behind;
            snapshot.files = files;
        }
        if let Some(wt_bytes) = run_git(&root, &["worktree", "list", "--porcelain"]) {
            let text = String::from_utf8_lossy(&wt_bytes);
            for entry in parse_worktrees(&text) {
                if seen_projects.insert(entry.path.clone())
                    && snapshot.projects.len() < MAX_PROJECTS
                {
                    snapshot.projects.push(entry);
                }
            }
        }
        snapshot.repo_root = Some(root);
    }

    let home = std::env::var_os("HOME").map(PathBuf::from);
    let active = active_cwd.to_string_lossy().into_owned();
    let candidates = std::iter::once(active.as_str()).chain(recent_cwds.iter().map(String::as_str));

    for raw in candidates {
        if snapshot.projects.len() >= MAX_PROJECTS {
            break;
        }
        let path = Path::new(raw);
        if !path.is_dir() {
            continue;
        }
        // Prefer the enclosing repo root within 4 ancestors so nested subdir
        // history entries group cleanly into their project root.
        let resolved = find_repo_ancestor(path, 4).unwrap_or_else(|| canonical_or(path));
        if resolved == Path::new("/") || home.as_ref().is_some_and(|h| *h == resolved) {
            continue;
        }
        if !seen_projects.insert(resolved.clone()) {
            continue;
        }
        snapshot.projects.push(ProjectEntry {
            name: project_name(&resolved),
            org_candidate: find_org_candidate(&resolved),
            path: resolved,
            branch: None,
            is_worktree: false,
        });
    }

    Ok(snapshot)
}

pub(crate) fn matches_words(text: &str, query: &str) -> bool {
    if query.trim().is_empty() {
        return true;
    }
    let text = text.to_lowercase();
    let query = query.to_lowercase();
    query.split_whitespace().all(|word| text.contains(word))
}

fn run_git(cwd: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let output = Command::new("git")
        .arg("--no-optional-locks")
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .output()
        .ok()?;
    output.status.success().then_some(output.stdout)
}

fn detect_repo_root(cwd: &Path) -> Option<PathBuf> {
    if !cwd.is_dir() {
        return None;
    }
    let out = run_git(cwd, &["rev-parse", "--show-toplevel"])?;
    let text = std::str::from_utf8(&out)
        .ok()?
        .trim_end_matches(['\n', '\r']);
    if text.is_empty() {
        return None;
    }
    Some(canonical_or(Path::new(text)))
}

fn find_repo_ancestor(start: &Path, max_depth: usize) -> Option<PathBuf> {
    let mut current = canonical_or(start);
    for _ in 0..=max_depth {
        if current.join(".git").exists() {
            return Some(current);
        }
        if !current.pop() {
            break;
        }
    }
    None
}

fn canonical_or(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn project_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| path.display().to_string())
}

fn find_org_candidate(dir: &Path) -> Option<PathBuf> {
    for name in ["TODO.org", "tasks.org"] {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub(crate) fn parse_status_z(
    root: &Path,
    bytes: &[u8],
) -> (Option<String>, usize, usize, Vec<ChangedFile>) {
    let mut branch = None;
    let mut ahead = 0;
    let mut behind = 0;
    let mut files = Vec::new();
    let mut tokens = bytes.split(|b| *b == 0);

    while let Some(raw) = tokens.next() {
        if raw.is_empty() {
            continue;
        }
        let line = String::from_utf8_lossy(raw);
        if let Some(head) = line.strip_prefix("# branch.head ") {
            if !head.is_empty() {
                branch = Some(head.to_string());
            }
            continue;
        }
        if let Some(ab) = line.strip_prefix("# branch.ab ") {
            for part in ab.split_whitespace() {
                if let Some(n) = part.strip_prefix('+') {
                    ahead = n.parse().unwrap_or(0);
                } else if let Some(n) = part.strip_prefix('-') {
                    behind = n.parse().unwrap_or(0);
                }
            }
            continue;
        }
        if line.starts_with('#') || files.len() >= MAX_FILES {
            // Still consume the extra NUL-terminated source path on renames if capped.
            if line.starts_with("2 ") {
                let _ = tokens.next();
            }
            continue;
        }

        let parsed = if let Some(rest) = line.strip_prefix("1 ") {
            parse_porcelain_entry(rest, 8)
        } else if let Some(rest) = line.strip_prefix("u ") {
            parse_porcelain_entry(rest, 10)
        } else if let Some(rest) = line.strip_prefix("2 ") {
            // Porcelain v2 emits `<path>\0<origPath>\0` for renames/copies.
            let _ = tokens.next();
            parse_porcelain_entry(rest, 9)
        } else {
            line.strip_prefix("? ")
                .map(|path| ("?".to_string(), path.to_string()))
        };

        if let Some((status, rel_path)) = parsed {
            // Reject control characters before paths can ever reach a terminal or editor command.
            if rel_path.is_empty() || rel_path.chars().any(char::is_control) {
                continue;
            }
            files.push(ChangedFile {
                status,
                abs_path: root.join(&rel_path),
                rel_path,
            });
        }
    }

    (branch, ahead, behind, files)
}

fn parse_porcelain_entry(rest: &str, path_field_index: usize) -> Option<(String, String)> {
    // `rest` starts at `<XY> ... <path>`, so the XY code is field 0 and `<path>`
    // is at `path_field_index - 1`.
    let mut parts = rest.splitn(path_field_index, ' ');
    let xy = parts.next()?;
    let rel_path = parts.nth(path_field_index - 2)?;
    let compact = xy.trim_matches('.');
    let status = if compact.is_empty() {
        xy.to_string()
    } else {
        compact.to_string()
    };
    Some((status, rel_path.to_string()))
}

pub(crate) fn parse_worktrees(text: &str) -> Vec<ProjectEntry> {
    let mut entries = Vec::new();
    let mut path: Option<PathBuf> = None;
    let mut branch: Option<String> = None;
    let mut bare = false;

    let flush = |entries: &mut Vec<ProjectEntry>,
                 path: &mut Option<PathBuf>,
                 branch: &mut Option<String>,
                 bare: &mut bool| {
        if let Some(dir) = path.take() {
            if !*bare && dir.is_dir() {
                let resolved = canonical_or(&dir);
                entries.push(ProjectEntry {
                    name: project_name(&resolved),
                    org_candidate: find_org_candidate(&resolved),
                    path: resolved,
                    branch: branch.take(),
                    is_worktree: true,
                });
            } else {
                *branch = None;
            }
        }
        *bare = false;
    };

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            flush(&mut entries, &mut path, &mut branch, &mut bare);
            continue;
        }
        if let Some(wt) = line.strip_prefix("worktree ") {
            flush(&mut entries, &mut path, &mut branch, &mut bare);
            path = Some(PathBuf::from(wt));
        } else if let Some(head) = line.strip_prefix("branch ") {
            branch = Some(head.strip_prefix("refs/heads/").unwrap_or(head).to_string());
        } else if line == "detached" {
            branch = Some("detached".into());
        } else if line == "bare" {
            bare = true;
        }
    }
    flush(&mut entries, &mut path, &mut branch, &mut bare);
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_z_parses_branch_spaces_renames_and_untracked() {
        let root = Path::new("/work/repo");
        let payload = b"# branch.oid abc123\0# branch.head feat/git-ui\0# branch.ab +2 -1\x001 .M N... 100644 100644 100644 a b src/main.rs\x002 R. N... 100644 100644 100644 a b R100 new dir/file name.rs\0old/file.rs\0? notes 'todo.org\x001 .M N... 100644 100644 100644 a b bad\npath\0";
        let (branch, ahead, behind, files) = parse_status_z(root, payload);
        assert_eq!(branch.as_deref(), Some("feat/git-ui"));
        assert_eq!((ahead, behind), (2, 1));
        assert_eq!(files.len(), 3);
        assert_eq!(files[0].status, "M");
        assert_eq!(files[0].rel_path, "src/main.rs");
        assert_eq!(files[1].status, "R");
        assert_eq!(files[1].rel_path, "new dir/file name.rs");
        assert_eq!(files[2].status, "?");
        assert_eq!(files[2].rel_path, "notes 'todo.org");
        assert!(files[1].matches("dir name"));
        assert!(!files[1].matches("missing"));
    }

    #[test]
    fn worktrees_porcelain_parses_branches_and_skips_bare() {
        let dir = tempfile::tempdir().unwrap();
        let main_wt = dir.path().join("main");
        let feat_wt = dir.path().join("feat");
        let bare_wt = dir.path().join("bare");
        std::fs::create_dir_all(&main_wt).unwrap();
        std::fs::create_dir_all(&feat_wt).unwrap();
        std::fs::create_dir_all(&bare_wt).unwrap();
        std::fs::write(feat_wt.join("TODO.org"), "* TODO Ship\n").unwrap();

        let text = format!(
            "worktree {}\nHEAD aaa\nbare\n\nworktree {}\nHEAD bbb\nbranch refs/heads/main\n\nworktree {}\nHEAD ccc\nbranch refs/heads/feat/tabs\n",
            bare_wt.display(),
            main_wt.display(),
            feat_wt.display()
        );
        let parsed = parse_worktrees(&text);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].name, "main");
        assert_eq!(parsed[0].branch.as_deref(), Some("main"));
        assert!(parsed[0].org_candidate.is_none());
        assert_eq!(parsed[1].name, "feat");
        assert_eq!(parsed[1].branch.as_deref(), Some("feat/tabs"));
        assert!(parsed[1].org_candidate.is_some());
    }

    #[test]
    fn scan_reads_real_temp_git_repo_when_git_is_available() {
        if Command::new("git").arg("--version").output().is_err() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("demo");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        let ok = Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(&repo)
            .output()
            .unwrap()
            .status
            .success();
        if !ok {
            return;
        }
        std::fs::write(repo.join("src/lib.rs"), "pub fn ok() {}\n").unwrap();
        std::fs::write(repo.join("TODO.org"), "* TODO Verify\n").unwrap();

        let snapshot = scan(&repo.join("src"), &[]).unwrap();
        assert_eq!(snapshot.repo_root, Some(canonical_or(&repo)));
        assert_eq!(snapshot.branch.as_deref(), Some("main"));
        assert!(
            snapshot
                .files
                .iter()
                .any(|f| f.rel_path == "src/lib.rs" && f.status == "?")
        );
        assert!(
            snapshot
                .projects
                .iter()
                .any(|p| p.path == canonical_or(&repo) && p.org_candidate.is_some())
        );
    }
}
