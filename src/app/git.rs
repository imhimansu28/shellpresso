//! Git & Projects UI (`Cmd+P`). Snapshots run off the UI thread; never polls in the background.
use super::*;
use crate::git::{self, ChangedFile, ProjectEntry, Snapshot};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
};

type Update = Result<(Snapshot, String)>;

pub(super) enum GitItem<'a> {
    File(&'a ChangedFile),
    Project(&'a ProjectEntry),
}

#[derive(Default)]
pub(super) struct GitDoctor {
    pub(super) snapshot: Option<Snapshot>,
    pub(super) message: String,
    receiver: Option<Receiver<Update>>,
    pub(super) has_snapshot: bool,
}

impl GitDoctor {
    pub(super) fn busy(&self) -> bool {
        self.receiver.is_some()
    }

    fn start(&mut self, operation: impl FnOnce() -> Update + Send + 'static) {
        if self.busy() {
            return;
        }
        let (tx, rx) = mpsc::sync_channel(1);
        match std::thread::Builder::new()
            .name("git-doctor".into())
            .spawn(move || {
                let _ = tx.send(operation());
            }) {
            Ok(_) => {
                self.receiver = Some(rx);
                self.has_snapshot = false;
                self.message = "Checking repository & recent folders…".into();
            }
            Err(_) => self.message = "Could not start Git & Projects scan. Try Refresh.".into(),
        }
    }

    pub(super) fn poll(&mut self) -> bool {
        let Some(rx) = &self.receiver else {
            return false;
        };
        match rx.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                self.message = "Git scan stopped unexpectedly. Try Refresh.".into();
            }
            Ok(Err(error)) => self.message = error.to_string(),
            Ok(Ok((snapshot, message))) => {
                self.has_snapshot = true;
                self.snapshot = Some(snapshot);
                self.message = message;
            }
        }
        self.receiver = None;
        true
    }
}

impl Workspace {
    pub(super) fn refresh_git(&mut self, cx: &mut Context<Self>) {
        if self.isolated {
            self.git_doctor.message = "Offline smoke fixture · live scanning disabled".into();
        } else if !self.git_doctor.busy() {
            let active_cwd = PathBuf::from(&self.sessions[self.target].cwd);
            let recent = self.recent_directories();
            self.git_doctor.start(move || {
                let snapshot = git::scan(&active_cwd, &recent)?;
                let message = match (&snapshot.branch, snapshot.files.len()) {
                    (Some(branch), 0) => format!("{branch} · clean working tree"),
                    (Some(branch), count) => format!("{branch} · {count} changed"),
                    (None, _) => format!("{} recent folders", snapshot.projects.len()),
                };
                Ok((snapshot, message))
            });
        }
        cx.notify();
    }

    fn open_tab_dirs(&self) -> HashSet<PathBuf> {
        let mut dirs = HashSet::with_capacity(self.sessions.len() * 2);
        for session in self.sessions.iter().filter(|s| !s.exited) {
            let raw = PathBuf::from(&session.cwd);
            // Store both raw and canonical paths so symlinked folders match in O(1)
            // during paint without running fs::canonicalize per project row.
            if let Ok(canon) = std::fs::canonicalize(&raw) {
                dirs.insert(canon);
            }
            dirs.insert(raw);
        }
        dirs
    }

    fn matching_tab_index(&self, dir: &Path) -> Option<usize> {
        let target = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        self.sessions.iter().position(|s| {
            !s.exited && {
                let session_dir =
                    std::fs::canonicalize(&s.cwd).unwrap_or_else(|_| PathBuf::from(&s.cwd));
                session_dir == target
            }
        })
    }

    pub(super) fn open_project_tab(
        &mut self,
        dir: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = self.matching_tab_index(dir) {
            self.close_drawer(window, cx);
            self.select_session(index, window, cx);
            return;
        }
        match self.add_session_in(Some(dir.to_path_buf()), None, window, cx) {
            Ok(()) => {
                self.close_drawer(window, cx);
                self.status = format!("Opened tab in {}.", compact_path(&dir.to_string_lossy()));
            }
            Err(error) => {
                self.git_doctor.message = error.to_string();
                self.status = error.to_string();
            }
        }
        cx.notify();
    }

    fn open_changed_file(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.open_editor_file(path, window, cx) {
            let message = format!("Cannot open file: {error:#}");
            self.git_doctor.message = message.clone();
            self.status = message;
            cx.notify();
        }
    }

    fn insert_git_path(&mut self, quoted: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.sessions.get(self.target) else {
            return;
        };
        let result = if s.editor_file.is_some() {
            Err("Active tab is a Neovim buffer; switch to a shell tab first.".into())
        } else if s.running.is_some() {
            Err("A command is running; wait for the shell prompt first.".into())
        } else {
            s.terminal.update(cx, |t, _| t.insert_text(quoted))
        };
        match result {
            Ok(()) => {
                self.close_drawer(window, cx);
                self.status = "Inserted path without executing.".into();
            }
            Err(message) => {
                self.git_doctor.message = message.clone();
                self.status = message;
            }
        }
        cx.notify();
    }

    pub(super) fn git_items(&self) -> Vec<GitItem<'_>> {
        let Some(snapshot) = &self.git_doctor.snapshot else {
            return vec![];
        };
        let query = &self.drawer_input;
        snapshot
            .files
            .iter()
            .filter(|f| f.matches(query))
            .map(GitItem::File)
            .chain(
                snapshot
                    .projects
                    .iter()
                    .filter(|p| p.matches(query))
                    .map(GitItem::Project),
            )
            .collect()
    }

    pub(super) fn activate_git_item(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let action = match self.git_items().get(index) {
            Some(GitItem::File(file)) => Ok(file.abs_path.clone()),
            Some(GitItem::Project(project)) => Err(project.path.clone()),
            None => return,
        };
        match action {
            Ok(path) => self.open_changed_file(&path, window, cx),
            Err(dir) => self.open_project_tab(&dir, window, cx),
        }
    }

    pub(super) fn git_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = self.settings.colors();
        let doctor = &self.git_doctor;
        let summary = if let Some(snapshot) = &doctor.snapshot {
            match (&snapshot.branch, snapshot.ahead, snapshot.behind) {
                (Some(branch), 0, 0) => format!("Branch · {branch}"),
                (Some(branch), ahead, behind) => {
                    format!("Branch · {branch} · ↑{ahead} ↓{behind}")
                }
                (None, _, _) => "Outside a Git repository".into(),
            }
        } else {
            "Local Git & recent folders".into()
        };

        let mut panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(rgb(c.accent))
                            .child(summary),
                    )
                    .child(
                        self.icon_button("git-refresh", Icon::Refresh, "Refresh", false)
                            .when(doctor.busy(), |b| b.opacity(0.4).cursor_default())
                            .on_click(cx.listener(|this, _, _, cx| this.refresh_git(cx))),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(c.muted))
                    .child(doctor.message.clone()),
            );

        let items = self.git_items();
        let selected = self.drawer_index.min(items.len().saturating_sub(1));
        if doctor.has_snapshot && items.is_empty() {
            panel = panel.child(div().py_3().text_color(rgb(c.muted)).child(
                if self.drawer_input.trim().is_empty() {
                    "No changed files or recent folders in this snapshot."
                } else {
                    "No changed files or projects match this filter."
                },
            ));
        }

        let open_tabs = self.open_tab_dirs();
        let mut shown_files_header = false;
        let mut shown_projects_header = false;
        for (index, item) in items.into_iter().enumerate() {
            let is_selected = index == selected;
            match item {
                GitItem::File(file) => {
                    if !shown_files_header {
                        shown_files_header = true;
                        panel = panel.child(section_label("Changed files", c.muted));
                    }
                    let status_color = match file.status.as_str() {
                        s if s.contains('D') => c.palette[1],
                        s if s.contains('A') => c.palette[2],
                        "?" => c.muted,
                        _ => c.palette[3],
                    };
                    let abs_path = file.abs_path.clone();
                    let quoted = crate::shell::quote(&file.rel_path);
                    panel = panel.child(
                        div()
                            .id(("git-file", index))
                            .p_2()
                            .rounded(px(5.))
                            .when(is_selected, |d| d.bg(rgb(c.selection)))
                            .hover(move |d| d.bg(rgb(c.selection)))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(px(4.))
                                            .bg(rgba((status_color << 8) | 0x22))
                                            .text_size(px(10.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(status_color))
                                            .child(file.status.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family("Menlo")
                                            .text_size(px(11.))
                                            .child(file.rel_path.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_1()
                                    .child(
                                        self.icon_button(
                                            ("git-file-edit", index),
                                            Icon::Edit,
                                            "Edit",
                                            false,
                                        )
                                        .min_h(px(26.))
                                        .py(px(2.))
                                        .on_click(
                                            cx.listener(move |this, _, w, cx| {
                                                this.open_changed_file(&abs_path, w, cx);
                                            }),
                                        ),
                                    )
                                    .child(
                                        self.button(("git-file-insert", index), "Insert path")
                                            .min_h(px(26.))
                                            .py(px(2.))
                                            .on_click(cx.listener(move |this, _, w, cx| {
                                                this.insert_git_path(&quoted, w, cx);
                                            })),
                                    ),
                            ),
                    );
                }
                GitItem::Project(project) => {
                    if !shown_projects_header {
                        shown_projects_header = true;
                        panel = panel.child(section_label("Worktrees & recent folders", c.muted));
                    }
                    let has_open_tab = open_tabs.contains(&project.path);
                    let dir = project.path.clone();
                    let org_path = project
                        .org_candidate
                        .clone()
                        .filter(|cand| self.settings.org_file.as_ref() != Some(cand));
                    let mut actions = div().flex().flex_wrap().gap_1().child(
                        self.button(
                            ("git-project-open", index),
                            if has_open_tab {
                                "Go to tab"
                            } else {
                                "Open tab"
                            },
                        )
                        .min_h(px(26.))
                        .py(px(2.))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.open_project_tab(&dir, w, cx);
                        })),
                    );
                    if let Some(org_file) = org_path {
                        actions = actions.child(
                            self.button(("git-project-org", index), "Load tasks")
                                .min_h(px(26.))
                                .py(px(2.))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select_org(org_file.clone(), cx);
                                })),
                        );
                    }
                    panel = panel.child(
                        div()
                            .id(("git-project", index))
                            .p_2()
                            .rounded(px(5.))
                            .when(is_selected, |d| d.bg(rgb(c.selection)))
                            .hover(move |d| d.bg(rgb(c.selection)))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(project.name.clone()),
                                    )
                                    .when_some(project.branch.clone(), |row, branch| {
                                        row.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(5.))
                                                .py(px(1.))
                                                .rounded(px(4.))
                                                .border_1()
                                                .border_color(rgb(c.line))
                                                .text_size(px(10.))
                                                .text_color(rgb(c.muted))
                                                .child(branch),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(c.muted))
                                    .truncate()
                                    .child(compact_path(&project.path.to_string_lossy())),
                            )
                            .child(actions),
                    );
                }
            }
        }

        panel
            .child(
                div()
                    .mt_2()
                    .text_size(px(10.))
                    .text_color(rgb(c.muted))
                    .child("Read-only local Git & open-folder snapshot. Enter opens selected file in Neovim or switches project tab."),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::GitDoctor;
    use crate::git::Snapshot;
    use std::{
        sync::mpsc,
        time::{Duration, Instant},
    };

    #[test]
    fn git_scan_is_single_flight_and_recovers_from_errors() {
        let mut doctor = GitDoctor::default();
        let (tx, rx) = mpsc::sync_channel(1);
        doctor.start(move || {
            rx.recv()?;
            Ok((
                Snapshot {
                    branch: Some("main".into()),
                    ..Snapshot::default()
                },
                "main · clean working tree".into(),
            ))
        });
        doctor.start(|| panic!("a second scan must not start"));
        assert!(doctor.busy());
        assert!(!doctor.poll());
        tx.send(()).unwrap();
        let wait = |doctor: &mut GitDoctor| {
            let deadline = Instant::now() + Duration::from_secs(3);
            while !doctor.poll() {
                assert!(Instant::now() < deadline, "worker failed to respond");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait(&mut doctor);
        assert!(doctor.has_snapshot && !doctor.busy());
        assert_eq!(doctor.message, "main · clean working tree");

        doctor.start(|| anyhow::bail!("Fixture git scan failed"));
        assert!(!doctor.has_snapshot);
        wait(&mut doctor);
        assert!(!doctor.busy() && !doctor.has_snapshot);
        assert_eq!(doctor.message, "Fixture git scan failed");

        let (tx, rx) = mpsc::sync_channel(1);
        doctor.receiver = Some(rx);
        drop(tx);
        assert!(doctor.poll() && !doctor.busy());
        assert!(doctor.message.contains("unexpectedly"));
    }
}
