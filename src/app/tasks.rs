//! View-only Org task sidebar, file menu, and dedicated Neovim launcher.
use super::*;
use std::path::Path;

#[derive(Clone, Copy)]
pub(super) enum TaskFileAction {
    New,
    Open,
    Reveal,
    Refresh,
}

impl TaskFileAction {
    pub(super) const ITEMS: [(Self, &'static str, Icon); 4] = [
        (Self::New, "New file…", Icon::Plus),
        (Self::Open, "Open existing file…", Icon::Folder),
        (Self::Reveal, "Show in Finder", Icon::Folder),
        (Self::Refresh, "Refresh tasks", Icon::Refresh),
    ];

    pub(super) fn enabled(self, has_file: bool) -> bool {
        has_file || matches!(self, Self::New | Self::Open)
    }
}

pub(super) struct TasksState {
    pub(super) doc: Option<org::OrgDocument>,
    pub(super) stamp: Option<SystemTime>,
    pub(super) error: Option<String>,
    pub(super) menu: Option<usize>,
    pub(super) menu_focus: FocusHandle,
    pub(super) collapsed: HashSet<usize>,
}

impl TasksState {
    pub(super) fn new(cx: &mut Context<Workspace>) -> Self {
        Self {
            doc: None,
            stamp: None,
            error: None,
            menu: None,
            menu_focus: cx.focus_handle(),
            collapsed: HashSet::new(),
        }
    }
}

impl Workspace {
    pub(super) fn reload_org(&mut self) {
        self.tasks.error = None;
        if let Some(path) = &self.settings.org_file {
            self.tasks.stamp = fs::metadata(path).and_then(|m| m.modified()).ok();
            match org::load(path) {
                Ok(doc) => {
                    if self.tasks.doc.as_ref().is_some_and(|old| {
                        !old.tasks
                            .iter()
                            .map(|t| (t.line, t.level, &t.title))
                            .eq(doc.tasks.iter().map(|t| (t.line, t.level, &t.title)))
                    }) {
                        // Collapse keys are line numbers. Don't apply old keys to
                        // unrelated headings after an external outline edit.
                        self.tasks.collapsed.clear();
                    }
                    self.tasks.doc = Some(doc);
                }
                Err(e) => {
                    self.tasks.doc = None;
                    self.tasks.error = Some(e.to_string());
                }
            }
        } else {
            self.tasks.doc = None;
            self.tasks.stamp = None;
            self.tasks.collapsed.clear();
        }
    }

    pub(super) fn open_editor_file(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let path = path
            .canonicalize()
            .context("Cannot find the selected file")?;
        anyhow::ensure!(path.is_file(), "The selected path is not a regular file.");
        if self.drawer.is_some() {
            self.close_drawer(window, cx);
        }
        if let Some(index) = self.sessions.iter().position(|session| {
            session.editor_file.as_ref() == Some(&path) && session.terminal.read(cx).is_alive()
        }) {
            self.select_session(index, window, cx);
        } else {
            self.add_session(Some(path), window, cx)?;
        }
        Ok(())
    }

    pub(super) fn edit_tasks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let result = (|| -> Result<()> {
            let path = self
                .settings
                .org_file
                .clone()
                .context("Choose an Org file first.")?;
            self.open_editor_file(&path, window, cx)
        })();
        match result {
            Ok(()) => {
                self.reload_org();
                self.status = "Edit tasks in Neovim. Save with :w to refresh the sidebar; :q exits the editor.".into();
            }
            Err(error) => {
                let message = format!("Cannot edit tasks: {error:#}");
                self.tasks.error = Some(message.clone());
                self.status = message;
            }
        }
        cx.notify();
    }

    pub(super) fn choose_org(&mut self, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose an Org task file".into()),
        });
        cx.spawn(async move |this, cx| match picker.await {
            Ok(Ok(Some(paths))) => {
                if let Some(path) = paths.into_iter().next() {
                    let _ = this.update(cx, |this, cx| {
                        this.select_org(path, cx);
                    });
                }
            }
            Ok(Err(e)) => {
                let _ = this.update(cx, |this, cx| {
                    this.status = format!("File picker: {e}");
                    this.tasks.error = Some(this.status.clone());
                    cx.notify();
                });
            }
            _ => {}
        })
        .detach();
    }

    pub(super) fn select_org(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.settings.org_file = Some(path);
        self.tasks.collapsed.clear();
        self.reload_org();
        self.save_settings();
        cx.notify();
    }

    pub(super) fn new_org(&mut self, cx: &mut Context<Self>) {
        let directory = self
            .settings
            .org_file
            .as_ref()
            .and_then(|path| path.parent())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(&self.sessions[self.target].cwd));
        let picker = cx.prompt_for_new_path(&directory, Some("tasks.org"));
        cx.spawn(async move |this, cx| {
            let result = match picker.await {
                Ok(Ok(Some(path))) => org::create(&path),
                Ok(Err(error)) => Err(error),
                _ => return,
            };
            let _ = this.update(cx, |this, cx| match result {
                Ok(path) => {
                    this.status = "Task file created. Use the pencil to edit it in Neovim.".into();
                    this.select_org(path, cx);
                }
                Err(error) => {
                    this.status = format!("New task file: {error:#}");
                    this.tasks.error = Some(this.status.clone());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn close_task_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tasks.menu = None;
        if self.drawer.is_some() {
            self.drawer_focus.focus(window, cx);
        } else {
            self.focus_terminal(window, cx);
        }
        cx.notify();
    }

    pub(super) fn task_file_action(
        &mut self,
        action: TaskFileAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !action.enabled(self.settings.org_file.is_some()) {
            return;
        }
        self.close_task_menu(window, cx);
        match action {
            TaskFileAction::New => self.new_org(cx),
            TaskFileAction::Open => self.choose_org(cx),
            TaskFileAction::Reveal => {
                if let Some(path) = &self.settings.org_file {
                    if path.exists() {
                        cx.reveal_path(path);
                    } else {
                        self.tasks.error =
                            Some("The task file no longer exists at its selected path.".into());
                    }
                }
            }
            TaskFileAction::Refresh => self.reload_org(),
        }
        cx.notify();
    }

    fn task_menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.tasks.menu else {
            return;
        };
        match event.keystroke.key.as_str() {
            "escape" | "tab" => self.close_task_menu(window, cx),
            "enter" | "space" => self.task_file_action(TaskFileAction::ITEMS[index].0, window, cx),
            key @ ("up" | "down") => {
                let len = TaskFileAction::ITEMS.len();
                let step = if key == "down" { 1 } else { len - 1 };
                let mut next = (index + step) % len;
                while !TaskFileAction::ITEMS[next]
                    .0
                    .enabled(self.settings.org_file.is_some())
                {
                    next = (next + step) % len;
                }
                self.tasks.menu = Some(next);
                cx.notify();
            }
            _ => {}
        }
        // Typing while the menu owns focus must never reach the shell underneath.
        cx.stop_propagation();
    }

    fn task_file_menu(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = self.settings.colors();
        let mut menu = div()
            .id("task-file-menu")
            .w(px(221.))
            .p(px(4.))
            .flex()
            .flex_col()
            .bg(rgb(c.panel))
            .border_1()
            .border_color(rgb(c.line))
            .rounded(px(6.))
            .shadow_md()
            .occlude()
            .role(Role::Menu)
            .aria_label("Task file actions")
            .track_focus(&self.tasks.menu_focus)
            .on_key_down(cx.listener(Self::task_menu_key))
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                this.close_task_menu(window, cx);
                cx.stop_propagation();
            }));
        for (index, (action, label, icon)) in TaskFileAction::ITEMS.into_iter().enumerate() {
            let enabled = action.enabled(self.settings.org_file.is_some());
            let selected = self.tasks.menu == Some(index) && enabled;
            menu = menu.child(
                div()
                    .id(("task-file-action", index))
                    .h(px(32.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(4.))
                    .text_size(px(12.))
                    .text_color(rgb(if enabled { c.fg } else { c.muted }))
                    .role(Role::MenuItem)
                    .aria_label(label)
                    .when(selected, |row| {
                        row.bg(rgb(c.selection)).aria_active_descendant()
                    })
                    .when(!enabled, |row| {
                        row.opacity(0.5)
                            .aria_description("Unavailable until a task file is selected")
                    })
                    .when(enabled, |row| {
                        row.cursor_pointer()
                            .hover(move |s| s.bg(rgb(c.selection)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.task_file_action(action, window, cx)
                            }))
                    })
                    .child(
                        icon.view()
                            .text_color(rgb(if enabled { c.fg } else { c.muted })),
                    )
                    .child(label),
            );
        }
        menu
    }

    pub(super) fn sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = self.settings.colors();
        // Gruvbox Light's bright ANSI bank contains its deeper syntax colours.
        let palette = if c.name == "Gruvbox Light Hard" {
            &c.palette[8..]
        } else {
            &c.palette[..8]
        };
        let font_size = self.settings.font_size;
        let detail_size = (font_size - 1.).max(9.);
        let line_height = (font_size * 1.4 + self.settings.line_adjust as f32).max(font_size * 1.2);
        let mut content = div()
            .id("org-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(12.))
            .py(px(6.))
            .font(task_font(&self.settings))
            .text_size(px(font_size))
            .line_height(px(line_height))
            .flex()
            .flex_col()
            .gap(px(2.));
        let mut counts = None;
        if let Some(doc) = &self.tasks.doc {
            let total = doc.tasks.iter().filter(|t| t.state.is_some()).count();
            let done = doc
                .tasks
                .iter()
                .filter(|t| t.state.is_some() && t.done)
                .count();
            if total > 0 {
                counts = Some((done, total));
            }
            content = content.child(
                div()
                    .text_color(rgb(c.accent))
                    .font_weight(FontWeight::SEMIBOLD)
                    .mb(px(6.))
                    .child(doc.title.clone()),
            );
            let mut hidden_level = None;
            for task in &doc.tasks {
                if let Some(level) = hidden_level {
                    if task.level > level {
                        continue;
                    }
                    hidden_level = None;
                }
                let line = task.line;
                let collapsed = self.tasks.collapsed.contains(&line);
                if collapsed {
                    hidden_level = Some(task.level);
                }
                let state_color = if task.done { palette[2] } else { palette[3] };
                let marker = if task.done {
                    Icon::Check
                } else if task.state.is_some() {
                    Icon::Circle
                } else if collapsed {
                    Icon::ChevronRight
                } else {
                    Icon::ChevronDown
                };
                let mut heading = String::new();
                let mut highlights = Vec::new();
                for (token, color) in [
                    (task.state.clone(), state_color),
                    (
                        task.priority.as_ref().map(|p| format!("[#{p}]")),
                        if task.priority.as_deref() == Some("A") {
                            palette[1]
                        } else {
                            palette[3]
                        },
                    ),
                ] {
                    if let Some(token) = token {
                        let start = heading.len();
                        heading.push_str(&token);
                        highlights.push((
                            start..heading.len(),
                            HighlightStyle {
                                color: Some(rgb(color).into()),
                                ..Default::default()
                            },
                        ));
                        heading.push(' ');
                    }
                }
                heading.push_str(&task.title);
                let mut body = div()
                    .flex_1()
                    .min_w_0()
                    .text_color(rgb(if task.done { c.muted } else { c.fg }))
                    .child(
                        div()
                            .when(task.state.is_none(), |heading| {
                                heading
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(c.accent))
                            })
                            .child(StyledText::new(heading).with_highlights(highlights)),
                    );
                if !task.tags.is_empty() {
                    body = body.child(
                        div()
                            .text_size(px(detail_size))
                            .text_color(rgb(palette[5]))
                            .child(format!(":{}:", task.tags.join(":"))),
                    );
                }
                for (label, timestamp, color) in [
                    ("Sched ", &task.scheduled, palette[4]),
                    ("Due ", &task.deadline, palette[1]),
                ] {
                    if let Some(timestamp) = timestamp {
                        let text = format!("{label}{timestamp}");
                        let end = text.len();
                        body = body.child(
                            div()
                                .text_size(px(detail_size))
                                .text_color(rgb(c.muted))
                                .child(StyledText::new(text).with_highlights([(
                                    label.len()..end,
                                    HighlightStyle {
                                        color: Some(rgb(color).into()),
                                        ..Default::default()
                                    },
                                )])),
                        );
                    }
                }
                if !collapsed {
                    for (done, text) in &task.checkboxes {
                        body = body.child(
                            div()
                                .flex()
                                .items_start()
                                .gap(px(5.))
                                .text_size(px(detail_size))
                                .text_color(rgb(if *done { c.muted } else { c.fg }))
                                .child(
                                    (if *done { Icon::Check } else { Icon::Square })
                                        .view()
                                        .size(px(12.))
                                        .mt(px((line_height - 12.).max(0.) / 2.))
                                        .text_color(rgb(if *done { palette[2] } else { c.muted })),
                                )
                                .child(div().flex_1().min_w_0().child(text.clone())),
                        );
                    }
                }
                let indent = (task.level.saturating_sub(1).min(5) * 8) as f32;
                let row = div()
                    .id(("org", line))
                    .pl(px(indent))
                    .py(px(3.))
                    .flex()
                    .items_start()
                    .gap(px(5.))
                    .rounded(px(3.))
                    .when(task.level > 1, |row| {
                        row.border_l_1()
                            .border_color(rgb(c.line))
                            .pl(px(indent + 4.))
                    })
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(c.selection)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.tasks.collapsed.insert(line) {
                            this.tasks.collapsed.remove(&line);
                        }
                        cx.notify();
                    }))
                    .child(
                        marker
                            .view()
                            .size(px(12.))
                            .mt(px((line_height - 12.).max(0.) / 2.))
                            .text_color(rgb(if task.state.is_some() {
                                state_color
                            } else {
                                c.accent
                            })),
                    )
                    .child(body);
                content = content.child(row);
            }
            if doc.tasks.is_empty() {
                content = content.child("No headings in this file yet.");
            }
        } else {
            content = content
                .child(div().mt_6().text_size(px(15.)).child("Your tasks, in plain text."))
                .child(div().mt_2().text_color(rgb(c.muted)).child(
                    "Connect an Org file. Headings, TODO states and checklists stay in your own file.",
                ))
                .child(
                    self.button("choose-first-org", "Choose .org file →")
                        .mt_4()
                        .text_color(rgb(c.accent))
                        .on_click(cx.listener(|this, _, _, cx| this.choose_org(cx))),
                );
        }
        if let Some(e) = &self.tasks.error {
            content = content.child(div().mt_3().text_color(rgb(0xc75b52)).child(e.clone()));
        }
        div()
            .relative()
            .w(px(245.))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(c.panel))
            .border_r_1()
            .border_color(rgb(c.line))
            .child(
                div()
                    .px(px(12.))
                    .py(px(6.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(12.))
                                    .text_color(rgb(c.fg))
                                    .child("Tasks"),
                            )
                            .when_some(counts, |d, (done, total)| {
                                d.child(
                                    div()
                                        .px(px(5.))
                                        .py(px(1.))
                                        .rounded(px(4.))
                                        .bg(rgb(c.selection))
                                        .text_size(px(10.))
                                        .text_color(rgb(c.muted))
                                        .child(format!("{done}/{total}")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .child(
                                self.icon_button("edit-tasks", Icon::Edit, "", false)
                                    .aria_label("Edit task file in Neovim")
                                    .when(self.settings.org_file.is_none(), |button| {
                                        button.opacity(0.4).cursor_default().aria_description(
                                            "Unavailable until a task file is selected",
                                        )
                                    })
                                    .when(self.settings.org_file.is_some(), |button| {
                                        button.on_click(cx.listener(|this, _, window, cx| {
                                            this.edit_tasks(window, cx)
                                        }))
                                    }),
                            )
                            .child(
                                self.icon_button(
                                    "task-file-options",
                                    Icon::More,
                                    "",
                                    self.tasks.menu.is_some(),
                                )
                                .aria_label("Task file actions")
                                .aria_expanded(self.tasks.menu.is_some())
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        if this.tasks.menu.is_some() {
                                            this.close_task_menu(window, cx);
                                        } else {
                                            this.tasks.menu = Some(0);
                                            this.tasks.menu_focus.focus(window, cx);
                                            cx.notify();
                                        }
                                    },
                                )),
                            ),
                    ),
            )
            .child(content)
            .child(
                div()
                    .px(px(12.))
                    .py(px(6.))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(c.muted))
                            .child("View only · Updates on save"),
                    ),
            )
            .when(self.tasks.menu.is_some(), |sidebar| {
                sidebar.child(
                    deferred(
                        div()
                            .absolute()
                            .left(px(12.))
                            .top(px(44.))
                            .child(self.task_file_menu(cx)),
                    )
                    .priority(1),
                )
            })
            .into_any_element()
    }
}

pub(super) fn task_font(settings: &Settings) -> Font {
    let mut font = font(settings.font_family.clone());
    if settings.italic {
        font.style = FontStyle::Italic;
    }
    font.weight = match settings.font_weight.as_str() {
        "Medium" => FontWeight::MEDIUM,
        "SemiBold" => FontWeight::SEMIBOLD,
        "Bold" => FontWeight::BOLD,
        _ => FontWeight::NORMAL,
    };
    if settings.font_family == "Cascadia Code" {
        // Keep Cascadia's SemiBold default when the weight selector is still at Regular.
        if settings.font_weight == "Regular" {
            font.weight = FontWeight::SEMIBOLD;
        }
        font.features = FontFeatures(vec![("calt".into(), 1), ("ss01".into(), 1)].into());
    } else if crate::settings::is_kopi_font(&settings.font_family) {
        // Enable Kopi programming ligatures in the Tasks pane as well.
        font.features = FontFeatures(vec![("calt".into(), 1)].into());
    }
    font
}

/// Launch in a new PTY, never type a command into an existing shell or TUI.
pub(super) fn task_editor_command(shell: &str, path: &Path, isolated: bool) -> Result<String> {
    let path = path.to_str().context("Task file path is not UTF-8")?;
    anyhow::ensure!(
        !path.chars().any(char::is_control),
        "Task file path contains control characters"
    );
    // Normal use keeps the user's Neovim configuration. Smoke runs load no user
    // plugins, modelines, session history or swap files, even on this real TUI path.
    let flags = if isolated {
        "-u NONE --noplugin -i NONE -n --cmd 'set nomodeline noexrc' "
    } else {
        ""
    };
    let command = format!("exec -- nvim {flags}-- {}", crate::shell::quote(path));
    Ok(format!("{shell} -c {}", crate::shell::quote(&command)))
}

#[cfg(test)]
mod tests {
    use super::{FontStyle, FontWeight, Settings, task_editor_command, task_font};

    #[test]
    fn task_font_tracks_terminal_family_style_and_features() {
        let mut settings = Settings::default();
        let font = task_font(&settings);
        assert_eq!(font.family.as_ref(), settings.font_family);
        assert_eq!(font.style, FontStyle::Italic);
        assert_eq!(font.weight, FontWeight::NORMAL);
        assert!(font.features.tag_value_list().is_empty());
        settings.font_family = "Cascadia Code".into();
        for italic in [true, false] {
            settings.italic = italic;
            let font = task_font(&settings);
            assert_eq!(font.family.as_ref(), "Cascadia Code");
            assert_eq!(font.weight, FontWeight::SEMIBOLD);
            assert_eq!(
                font.style,
                if italic {
                    FontStyle::Italic
                } else {
                    FontStyle::Normal
                }
            );
            assert_eq!(
                font.features.tag_value_list(),
                &[("calt".into(), 1), ("ss01".into(), 1)]
            );
        }
        settings.font_family = "Menlo".into();
        let font = task_font(&settings);
        assert_eq!(font.family.as_ref(), "Menlo");
        assert_eq!(font.style, FontStyle::Normal);
        assert_eq!(font.weight, FontWeight::NORMAL);
        assert!(font.features.tag_value_list().is_empty());
        settings.font_family = "KopiFlow Nerd Font".into();
        settings.font_weight = "Bold".into();
        let kopi_font = task_font(&settings);
        assert_eq!(kopi_font.family.as_ref(), "KopiFlow Nerd Font");
        assert_eq!(kopi_font.style, FontStyle::Normal);
        assert_eq!(kopi_font.weight, FontWeight::BOLD);
        assert_eq!(kopi_font.features.tag_value_list(), &[("calt".into(), 1)]);
    }

    #[test]
    fn task_editor_launch_preserves_literal_paths_and_isolates_smoke_config() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("tasks ' ; $(touch injected).org");
        let args = dir.path().join("args");
        let editor = dir.path().join("nvim");
        std::fs::write(&editor, "#!/bin/sh\nprintf '%s\\0' \"$@\" > \"$ARGS\"\n").unwrap();
        std::fs::set_permissions(&editor, std::fs::Permissions::from_mode(0o700)).unwrap();
        for isolated in [false, true] {
            let command = task_editor_command("/bin/zsh -df", &file, isolated).unwrap();
            let output = std::process::Command::new("/bin/sh")
                .args(["-c", &command])
                .env_clear()
                .env("HOME", dir.path())
                .env("ARGS", &args)
                .env("PATH", format!("{}:/usr/bin:/bin", dir.path().display()))
                .current_dir(dir.path())
                .output()
                .unwrap();
            assert!(output.status.success(), "{:?}", output.stderr);
            let bytes = std::fs::read(&args).unwrap();
            let arguments: Vec<_> = bytes
                .split(|byte| *byte == 0)
                .filter(|arg| !arg.is_empty())
                .collect();
            assert_eq!(
                arguments.last().unwrap(),
                &file.as_os_str().as_encoded_bytes()
            );
            assert_eq!(arguments[arguments.len() - 2], b"--");
            if isolated {
                assert_eq!(arguments[0..2], [b"-u".as_slice(), b"NONE".as_slice()]);
            } else {
                assert_eq!(arguments.len(), 2);
            }
            assert!(!dir.path().join("injected").exists());
        }
        assert!(
            task_editor_command("zsh", std::path::Path::new("/tmp/tasks\n.org"), false).is_err()
        );
    }
}
