//! Unified Search (aliases, history, output, pinned runbooks) and Command Palette.
use super::*;
use crate::store::PinnedCommand;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SearchFilter {
    All,
    Aliases,
    History,
    Output,
}

impl SearchFilter {
    pub(super) fn includes_output(self) -> bool {
        matches!(self, Self::All | Self::Output)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum HistoryScope {
    #[default]
    AllFolders,
    ThisFolder,
    Pinned,
}

impl HistoryScope {
    pub(super) fn next(self) -> Self {
        match self {
            Self::AllFolders => Self::ThisFolder,
            Self::ThisFolder => Self::Pinned,
            Self::Pinned => Self::AllFolders,
        }
    }
}

pub(super) struct SearchEntry {
    pub(super) label: String,
    pub(super) detail: String,
    pub(super) source: SearchFilter,
    pub(super) insert: String,
    pub(super) exit_code: Option<i32>,
    /// `(command, cwd, is_pinned)` for History and Pinned rows.
    pub(super) pin_target: Option<(String, String, bool)>,
}

#[derive(Clone)]
pub(super) enum PaletteAction {
    Open(Drawer),
    Search(SearchFilter),
    NewTab,
    CloseTab,
    Split,
    Tasks,
    Notify,
    LongNotify,
    MoveTab(isize),
    Zoom(Option<f32>),
    Switch(String),
    Insert(String),
}

#[derive(Clone)]
pub(super) struct PaletteEntry {
    pub(super) label: String,
    pub(super) detail: String,
    pub(super) icon: Icon,
    pub(super) shortcut: Option<&'static str>,
    pub(super) action: PaletteAction,
}

pub(super) struct SearchState {
    pub(super) query: String,
    pub(super) filter: SearchFilter,
    pub(super) scope: HistoryScope,
    /// Why the last Search insertion was refused; shown in the open panel.
    pub(super) notice: Option<String>,
    pub(super) history_rows: Vec<HistoryEntry>,
    pub(super) pinned_rows: Vec<PinnedCommand>,
    pub(super) index: usize,
    pub(super) scroll: ScrollHandle,
}

impl Default for SearchState {
    fn default() -> Self {
        Self {
            query: String::new(),
            filter: SearchFilter::All,
            scope: HistoryScope::AllFolders,
            notice: None,
            history_rows: vec![],
            pinned_rows: vec![],
            index: 0,
            scroll: ScrollHandle::new(),
        }
    }
}

impl Workspace {
    pub(super) fn open_search(
        &mut self,
        filter: SearchFilter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.drawer != Some(Drawer::Search) {
            self.open_drawer(Drawer::Search, window, cx);
        }
        // Changing source never discards the query or toggles the panel closed.
        self.search.filter = filter;
        self.update_search(cx);
        self.drawer_focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn update_search(&mut self, cx: &mut Context<Self>) {
        self.search.notice = None;
        self.search.index = 0;
        self.search.scroll.scroll_to_item(0);
        self.refresh_history();
        let action = if self.search.filter.includes_output() && !self.search.query.is_empty() {
            format!("search:{}", self.search.query)
        } else {
            "end_search".into()
        };
        self.sessions[self.target]
            .terminal
            .update(cx, |t, _| t.action(&action));
    }

    pub(super) fn search_entries(&self) -> Vec<SearchEntry> {
        let session = &self.sessions[self.target];
        search_entries(
            self.search.filter,
            self.search.scope,
            &self.search.query,
            &session.cwd,
            &session.aliases,
            &self.search.history_rows,
            &self.search.pinned_rows,
        )
    }

    pub(super) fn refresh_history(&mut self) {
        match (
            self.history.recent(&self.search.query),
            self.history.pinned(&self.search.query),
        ) {
            (Ok(rows), Ok(pinned)) => {
                self.search.history_rows = rows;
                self.search.pinned_rows = pinned;
            }
            (Err(e), _) | (_, Err(e)) => {
                self.search.history_rows.clear();
                self.search.pinned_rows.clear();
                self.status = format!("History: {e}");
                if self.drawer == Some(Drawer::Search) {
                    self.search.notice = Some(self.status.clone());
                }
            }
        }
    }

    pub(super) fn toggle_pin(&mut self, command: &str, cwd: &str, cx: &mut Context<Self>) {
        match self.history.toggle_pin(command, cwd) {
            Ok(pinned) => {
                self.refresh_history();
                self.status = if pinned {
                    "Pinned command for quick access.".into()
                } else {
                    "Unpinned command.".into()
                };
            }
            Err(e) => {
                self.status = format!("Pin: {e}");
                if self.drawer == Some(Drawer::Search) {
                    self.search.notice = Some(self.status.clone());
                }
            }
        }
        cx.notify();
    }

    pub(super) fn palette_entries(&self) -> Vec<PaletteEntry> {
        let active_session = &self.sessions[self.target];
        let mut entries = vec![
            (
                "New terminal tab",
                "Open interactive zsh session",
                Icon::Plus,
                Some("Cmd+T"),
                PaletteAction::NewTab,
            ),
            (
                "Git & Projects",
                "Changed files, worktrees & recent folders",
                Icon::Git,
                Some("Cmd+P"),
                PaletteAction::Open(Drawer::Git),
            ),
            (
                "Port Doctor",
                "Local TCP listeners · inspect, find tab, stop",
                Icon::Terminal,
                None,
                PaletteAction::Open(Drawer::Ports),
            ),
            (
                "Close current tab",
                "Asks confirmation before closing live shells",
                Icon::Close,
                Some("Cmd+W"),
                PaletteAction::CloseTab,
            ),
            (
                "Rename current tab",
                "Session label override",
                Icon::Edit,
                Some("Cmd+Shift+R"),
                PaletteAction::Open(Drawer::Rename),
            ),
            (
                "Tab groups & reorder",
                "Group multiple tabs · collapse or rearrange order",
                Icon::Layers,
                Some("Cmd+Shift+G"),
                PaletteAction::Open(Drawer::TabGroups),
            ),
            (
                "Move tab left",
                "Rearrange active tab toward the left",
                Icon::ChevronUp,
                Some("Ctrl+Cmd+←"),
                PaletteAction::MoveTab(-1),
            ),
            (
                "Move tab right",
                "Rearrange active tab toward the right",
                Icon::ChevronDown,
                Some("Ctrl+Cmd+→"),
                PaletteAction::MoveTab(1),
            ),
            (
                "Toggle split",
                "Keep the focused pane",
                Icon::Split,
                Some("Cmd+D"),
                PaletteAction::Split,
            ),
            (
                "Toggle task sidebar",
                "View-only Org tasks",
                Icon::Sidebar,
                Some("Cmd+B"),
                PaletteAction::Tasks,
            ),
            (
                "Find in terminal",
                "Search current scrollback",
                Icon::Search,
                Some("Cmd+F"),
                PaletteAction::Search(SearchFilter::Output),
            ),
            (
                "Command history",
                "Insert without running",
                Icon::History,
                Some("Cmd+Shift+H"),
                PaletteAction::Search(SearchFilter::History),
            ),
            (
                "Session aliases",
                "From the current zsh session",
                Icon::Terminal,
                Some("Cmd+Shift+A"),
                PaletteAction::Search(SearchFilter::Aliases),
            ),
            (
                "Settings",
                "Theme, font and privacy",
                Icon::Settings,
                Some("Cmd+,"),
                PaletteAction::Open(Drawer::Settings),
            ),
            (
                "Zoom in",
                "Increase terminal & task font size",
                Icon::Plus,
                Some("Cmd+="),
                PaletteAction::Zoom(Some(1.0)),
            ),
            (
                "Zoom out",
                "Decrease terminal & task font size",
                Icon::Minus,
                Some("Cmd+-"),
                PaletteAction::Zoom(Some(-1.0)),
            ),
            (
                "Reset zoom",
                "Restore default 12 pt font size",
                Icon::Refresh,
                Some("Cmd+0"),
                PaletteAction::Zoom(None),
            ),
            (
                "Spotify",
                "Connect or control playback",
                Icon::Play,
                Some("Cmd+Shift+M"),
                PaletteAction::Open(Drawer::Music),
            ),
            (
                if active_session.notify_on_finish {
                    "Cancel completion notification"
                } else {
                    "Notify when command finishes"
                },
                "Current or next command · one notification",
                Icon::Bell,
                None,
                PaletteAction::Notify,
            ),
            (
                if self.settings.notify_long_commands {
                    "Turn off long-command notifications"
                } else {
                    "Turn on long-command notifications"
                },
                "Every tab · commands taking 10s or more · saved",
                Icon::Bell,
                None,
                PaletteAction::LongNotify,
            ),
        ]
        .into_iter()
        .map(|(label, detail, icon, shortcut, action)| PaletteEntry {
            label: label.into(),
            detail: detail.into(),
            icon,
            shortcut,
            action,
        })
        .collect::<Vec<_>>();
        for session in &self.sessions {
            entries.push(PaletteEntry {
                label: format!(
                    "Switch to {}",
                    session_name(&session.cwd, &session.label, session.running.as_deref())
                ),
                detail: compact_path(&session.cwd),
                icon: Icon::Folder,
                shortcut: None,
                action: PaletteAction::Switch(session.id.clone()),
            });
        }
        let query = self.search.query.to_lowercase();
        // Keep the empty palette focused on actions. Typed queries can also
        // find active-folder pinned runbooks, live aliases, and history (always
        // as insertion rather than Run).
        if !query.is_empty() {
            for pin in self
                .search
                .pinned_rows
                .iter()
                .filter(|pin| in_folder(&pin.cwd, &active_session.cwd))
                .take(6)
            {
                entries.push(PaletteEntry {
                    label: pin.command.clone(),
                    detail: format!("Pinned · {} · insert only", compact_path(&pin.cwd)),
                    icon: Icon::Pin,
                    shortcut: None,
                    action: PaletteAction::Insert(pin.command.clone()),
                });
            }
            for (name, value) in active_session
                .aliases
                .iter()
                .filter(|(name, value)| palette_matches(&format!("{name} {value}"), &query))
                .take(8)
            {
                entries.push(PaletteEntry {
                    label: format!("Alias: {name}"),
                    detail: value.clone(),
                    icon: Icon::Terminal,
                    shortcut: None,
                    action: PaletteAction::Insert(name.clone()),
                });
            }
            for entry in self.search.history_rows.iter().take(8) {
                entries.push(PaletteEntry {
                    label: entry.command.clone(),
                    detail: format!("History · {} · insert only", compact_path(&entry.cwd)),
                    icon: Icon::History,
                    shortcut: None,
                    action: PaletteAction::Insert(entry.command.clone()),
                });
            }
        }
        entries
            .into_iter()
            .filter(|e| palette_matches(&format!("{} {}", e.label, e.detail), &query))
            .take(30)
            .collect()
    }

    pub(super) fn run_palette(
        &mut self,
        action: PaletteAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Insert closes the palette itself only on success, so a refusal stays visible.
        if let PaletteAction::Insert(text) = &action {
            self.insert(text, window, cx);
            return;
        }
        self.close_drawer(window, cx);
        match action {
            PaletteAction::Open(drawer) => self.open_drawer(drawer, window, cx),
            PaletteAction::Search(filter) => self.open_search(filter, window, cx),
            PaletteAction::NewTab => window.dispatch_action(Box::new(NewSession), cx),
            PaletteAction::CloseTab => window.dispatch_action(Box::new(CloseSession), cx),
            PaletteAction::Split => window.dispatch_action(Box::new(Split), cx),
            PaletteAction::Tasks => window.dispatch_action(Box::new(ToggleSidebar), cx),
            PaletteAction::Notify => self.toggle_completion(cx),
            PaletteAction::LongNotify => self.toggle_long_command_notifications(cx),
            PaletteAction::MoveTab(delta) => self.move_current_tab(delta, window, cx),
            PaletteAction::Zoom(Some(delta)) => self.adjust_font(delta, cx),
            PaletteAction::Zoom(None) => self.reset_font(cx),
            PaletteAction::Switch(id) => {
                if let Some(index) = self.sessions.iter().position(|s| s.id == id) {
                    self.select_session(index, window, cx);
                }
            }
            PaletteAction::Insert(_) => unreachable!("handled above"),
        }
    }

    pub(super) fn search_filters_bar(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = self.settings.colors();
        let mut filters = div().id("search-filters").mx_4().mb_3().flex().gap_1();
        for (index, (filter, label)) in [
            (SearchFilter::All, "All"),
            (SearchFilter::Aliases, "Aliases"),
            (SearchFilter::History, "History"),
            (SearchFilter::Output, "Output"),
        ]
        .into_iter()
        .enumerate()
        {
            filters = filters.child(
                self.button(("search-filter", index), label)
                    .text_size(px(11.))
                    .aria_label(format!("Search {label}"))
                    .when(self.search.filter == filter, |d| {
                        d.bg(rgb(c.selection)).text_color(rgb(c.accent))
                    })
                    .on_click(cx.listener(move |this, _, w, cx| this.open_search(filter, w, cx))),
            );
        }
        filters
    }

    pub(super) fn palette_panel(
        &self,
        mut body: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = self.settings.colors();
        body = body.track_scroll(&self.search.scroll);
        let entries = self.palette_entries();
        if entries.is_empty() {
            body = body.child("No matching commands, tabs, aliases or history.");
        }
        for (index, entry) in entries.into_iter().enumerate() {
            body = body.child(
                div()
                    .id(("palette-entry", index))
                    .p_2()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .when(index == self.search.index, |d| d.bg(rgb(c.selection)))
                    .hover(move |s| s.bg(rgb(c.selection)))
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
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        entry.icon.view().size(px(14.)).text_color(rgb(c.accent)),
                                    )
                                    .child(div().flex_1().min_w_0().truncate().child(entry.label)),
                            )
                            .when_some(entry.shortcut, |row, shortcut| {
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
                                        .child(shortcut),
                                )
                            }),
                    )
                    .child(
                        div()
                            .mt(px(2.))
                            .pl(px(20.))
                            .text_size(px(10.))
                            .text_color(rgb(c.muted))
                            .truncate()
                            .child(entry.detail),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.run_palette(entry.action.clone(), window, cx)
                    })),
            );
        }
        body
    }

    pub(super) fn search_panel(
        &self,
        mut body: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = self.settings.colors();
        body = body.overflow_hidden();
        if let Some(notice) = &self.search.notice {
            body = body.child(
                div()
                    .flex_shrink_0()
                    .text_size(px(11.))
                    .text_color(rgb(c.accent))
                    .child(notice.clone()),
            );
        }
        if self.search.filter == SearchFilter::History {
            let mut scopes = div()
                .id("history-scopes")
                .flex()
                .flex_shrink_0()
                .gap_1()
                .items_center();
            for (index, (scope, label)) in [
                (HistoryScope::AllFolders, "All folders"),
                (HistoryScope::ThisFolder, "This folder"),
                (HistoryScope::Pinned, "Pinned"),
            ]
            .into_iter()
            .enumerate()
            {
                scopes = scopes.child(
                    self.button(("history-scope", index), label)
                        .min_h(px(24.))
                        .py(px(2.))
                        .px(px(7.))
                        .text_size(px(10.))
                        .aria_label(format!("History scope {label}"))
                        .when(self.search.scope == scope, |d| {
                            d.bg(rgb(c.selection)).text_color(rgb(c.accent))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.search.scope = scope;
                            this.search.index = 0;
                            this.search.scroll.scroll_to_item(0);
                            cx.notify();
                        })),
                );
            }
            body = body.child(scopes);
        }
        if self.search.filter.includes_output() {
            let (total, selected) = self.sessions[self.target].terminal.read(cx).search_status();
            let summary = match (self.search.query.is_empty(), total, selected) {
                (true, _, _) => "Output · type to find in this tab".into(),
                (false, Some(0), _) => "Output · no matches in this tab".into(),
                (false, Some(total), Some(selected)) => {
                    format!("Output · {} of {total} matches", selected + 1)
                }
                (false, Some(total), None) => format!("Output · {total} matches"),
                (false, None, _) => "Output · searching…".into(),
            };
            body = body
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(11.))
                        .text_color(rgb(c.accent))
                        .child(summary),
                )
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .gap_2()
                        .child(self.button("search-prev", "Previous").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.sessions[this.target]
                                    .terminal
                                    .update(cx, |t, _| t.action("navigate_search:previous"));
                            },
                        )))
                        .child(self.button("search-next", "Next").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.sessions[this.target]
                                    .terminal
                                    .update(cx, |t, _| t.action("navigate_search:next"));
                            },
                        ))),
                );
        }
        if self.search.filter == SearchFilter::Output {
            return body.child(div().text_size(px(11.)).text_color(rgb(c.muted)).child(
                "This tab’s scrollback only. Enter: next · Shift+Enter: previous · Escape: close.",
            ));
        }

        let entries = self.search_entries();
        let selected = self.search.index.min(entries.len().saturating_sub(1));
        let help = match (self.search.filter, self.search.scope) {
            (SearchFilter::Aliases, _) => "Live aliases from this tab · refreshed at each prompt",
            (SearchFilter::History, HistoryScope::ThisFolder) => {
                "Saved history in this folder · Tab switches scope"
            }
            (SearchFilter::History, HistoryScope::Pinned) => {
                "Pinned runbook commands · Tab switches scope"
            }
            (SearchFilter::History, HistoryScope::AllFolders) => {
                "Saved command history · Tab switches scope"
            }
            _ => "Live aliases + saved history · up to 200 of each",
        };
        body = body
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(10.))
                    .text_color(rgb(c.muted))
                    .child(help),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(10.))
                    .text_color(rgb(c.muted))
                    .child(
                        if entries.is_empty() && self.search.filter.includes_output() {
                            "No alias/history results · Enter: next output match · Shift+Enter: previous"
                                .into()
                        } else {
                            format!(
                                "{} results · ↑ ↓ select · Enter inserts, never runs",
                                entries.len()
                            )
                        },
                    ),
            );
        let mut results = div()
            .id("search-results")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.search.scroll);
        if entries.is_empty() {
            results = results.child(div().mt_4().text_color(rgb(c.muted)).child(
                match (self.search.filter, self.search.scope) {
                    (SearchFilter::Aliases, _) => {
                        "No matching aliases. Wait for the shell prompt or try another search."
                    }
                    (SearchFilter::History, HistoryScope::Pinned) => {
                        "No pinned commands yet. Click the pin icon on any history entry."
                    }
                    (SearchFilter::History, HistoryScope::ThisFolder) => {
                        "No saved history for this folder yet."
                    }
                    (SearchFilter::History, _) => {
                        "No matching history. Completed commands appear here when history is enabled."
                    }
                    _ => "No matching aliases or history. Try another query or check Output.",
                },
            ));
        }
        for (index, entry) in entries.into_iter().enumerate() {
            let copied = entry.insert.clone();
            let pin_target = entry.pin_target.clone();
            let is_pinned = pin_target.as_ref().is_some_and(|(_, _, pinned)| *pinned);
            let detail = detail_text(&entry.detail, entry.exit_code, c.palette[1]);
            results = results.child(
                div()
                    .id(("search-entry", index))
                    .cursor_pointer()
                    .role(Role::Button)
                    .aria_label(format!("Insert {} without running", entry.label))
                    .on_click(cx.listener(move |this, _, w, cx| this.insert(&entry.insert, w, cx)))
                    .p_2()
                    .rounded(px(5.))
                    .when(index == selected, |d| d.bg(rgb(c.selection)))
                    .hover(move |d| d.bg(rgb(c.selection)))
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
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .text_size(px(10.))
                                            .text_color(rgb(c.accent))
                                            .child(
                                                (if entry.source == SearchFilter::Aliases {
                                                    Icon::Terminal
                                                } else if is_pinned {
                                                    Icon::Pin
                                                } else {
                                                    Icon::History
                                                })
                                                .view()
                                                .size(px(13.))
                                                .text_color(rgb(c.accent)),
                                            )
                                            .child(if entry.source == SearchFilter::Aliases {
                                                "Alias · this tab"
                                            } else if is_pinned {
                                                "History · pinned"
                                            } else {
                                                "History"
                                            }),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .font_family("Menlo")
                                            .text_size(px(11.))
                                            .child(entry.label),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .flex_shrink_0()
                                    .when_some(pin_target, |actions, (cmd, cwd, pinned)| {
                                        actions.child(
                                            self.icon_button(
                                                ("search-pin", index),
                                                Icon::Pin,
                                                "",
                                                pinned,
                                            )
                                            .aria_label(if pinned {
                                                "Unpin command"
                                            } else {
                                                "Pin command"
                                            })
                                            .on_click(
                                                cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.toggle_pin(&cmd, &cwd, cx);
                                                }),
                                            ),
                                        )
                                    })
                                    .child(
                                        self.icon_button(
                                            ("search-copy", index),
                                            Icon::Copy,
                                            "",
                                            false,
                                        )
                                        .aria_label("Copy result")
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    copied.clone(),
                                                ));
                                                this.status =
                                                    "Copied. Nothing was executed.".into();
                                                cx.notify();
                                            }),
                                        ),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .mt_1()
                            .text_size(px(10.))
                            .text_color(rgb(c.muted))
                            .child(detail),
                    ),
            );
        }
        body.child(results)
    }
}

pub(super) fn in_folder(entry_cwd: &str, active_cwd: &str) -> bool {
    !active_cwd.is_empty() && Path::new(entry_cwd).starts_with(Path::new(active_cwd))
}

fn detail_text(detail: &str, exit_code: Option<i32>, error_color: u32) -> StyledText {
    let mut highlights = Vec::new();
    // Highlight non-zero exits in the detail line without altering line height.
    if let Some(code) = exit_code.filter(|code| *code != 0) {
        let token = format!("exit {code}");
        if let Some(start) = detail.find(&token) {
            highlights.push((
                start..start + token.len(),
                HighlightStyle {
                    color: Some(rgb(error_color).into()),
                    font_weight: Some(FontWeight::SEMIBOLD),
                    ..Default::default()
                },
            ));
        }
    }
    StyledText::new(detail.to_string()).with_highlights(highlights)
}

pub(super) fn search_entries(
    filter: SearchFilter,
    scope: HistoryScope,
    query: &str,
    active_cwd: &str,
    aliases: &[(String, String)],
    history: &[HistoryEntry],
    pinned: &[PinnedCommand],
) -> Vec<SearchEntry> {
    let mut entries = Vec::new();
    if matches!(filter, SearchFilter::All | SearchFilter::Aliases) {
        let query = query.to_lowercase();
        for (name, value) in aliases
            .iter()
            .filter(|(name, value)| {
                query.is_empty() || format!("{name} {value}").to_lowercase().contains(&query)
            })
            .take(200)
        {
            entries.push(SearchEntry {
                label: name.clone(),
                detail: value.clone(),
                source: SearchFilter::Aliases,
                insert: format!("{name} "),
                exit_code: None,
                pin_target: None,
            });
        }
    }
    if matches!(filter, SearchFilter::All | SearchFilter::History) {
        if filter == SearchFilter::History && scope == HistoryScope::Pinned {
            for pin in pinned.iter().take(200) {
                entries.push(SearchEntry {
                    label: pin.command.clone(),
                    detail: format!("Pinned runbook · {}", compact_path(&pin.cwd)),
                    source: SearchFilter::History,
                    insert: pin.command.clone(),
                    exit_code: None,
                    pin_target: Some((pin.command.clone(), pin.cwd.clone(), true)),
                });
            }
            return entries;
        }
        let rows = history.iter().filter(|entry| {
            filter != SearchFilter::History
                || scope != HistoryScope::ThisFolder
                || in_folder(&entry.cwd, active_cwd)
        });
        let pinned_set: HashSet<(&str, &str)> = pinned
            .iter()
            .map(|pin| (pin.command.as_str(), pin.cwd.as_str()))
            .collect();
        for entry in rows.take(200) {
            let date = chrono::DateTime::from_timestamp(entry.started_at as i64, 0)
                .map(|date| {
                    date.with_timezone(&chrono::Local)
                        .format("%d %b %Y · %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            let is_pinned = pinned_set.contains(&(entry.command.as_str(), entry.cwd.as_str()));
            entries.push(SearchEntry {
                label: entry.command.clone(),
                source: SearchFilter::History,
                detail: format!(
                    "{date} · {} · exit {}\n{}",
                    store::duration(entry.duration),
                    entry.exit_code,
                    compact_path(&entry.cwd)
                ),
                insert: entry.command.clone(),
                exit_code: Some(entry.exit_code),
                pin_target: Some((entry.command.clone(), entry.cwd.clone(), is_pinned)),
            });
        }
    }
    entries
}

pub(super) fn palette_matches(text: &str, query: &str) -> bool {
    if query.trim().is_empty() {
        return true;
    }
    let text = text.to_lowercase();
    query.split_whitespace().all(|word| text.contains(word))
}

#[cfg(test)]
mod tests {
    use super::{
        HistoryEntry, HistoryScope, PinnedCommand, SearchFilter, in_folder, palette_matches,
        search_entries,
    };

    #[test]
    fn palette_matching_and_folder_scoping() {
        assert!(palette_matches("Rename Current Tab", "tab rename"));
        assert!(!palette_matches("Rename Current Tab", "spotify"));
        assert!(palette_matches("anything", ""));
        assert!(in_folder("/work/repo/src", "/work/repo"));
        assert!(!in_folder("/work/other", "/work/repo"));
        assert!(!in_folder("/work/repo", ""));
    }

    #[test]
    fn unified_search_sources_preserve_safe_insertion_and_copy_payloads() {
        let aliases = vec![
            ("gs".into(), "git status".into()),
            ("ll".into(), "ls -la".into()),
        ];
        // History is already filtered by the store, including directory matches.
        let history = vec![
            HistoryEntry {
                command: "printf 'first\nsecond' ".into(),
                cwd: "/tmp/git".into(),
                started_at: 1_700_000_000.,
                duration: 1.25,
                exit_code: 1,
            },
            HistoryEntry {
                command: "cargo test".into(),
                cwd: "/tmp/other".into(),
                started_at: 1_700_000_010.,
                duration: 0.4,
                exit_code: 0,
            },
        ];
        let pinned = vec![PinnedCommand {
            command: "cargo test".into(),
            cwd: "/tmp/other".into(),
        }];
        let all = search_entries(
            SearchFilter::All,
            HistoryScope::AllFolders,
            "GIT",
            "/tmp/git",
            &aliases,
            &history,
            &pinned,
        );
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].source, SearchFilter::Aliases);
        assert_eq!(all[0].label, "gs");
        assert_eq!(all[0].insert, "gs "); // Insert alias name, never its expansion.
        assert_eq!(all[1].source, SearchFilter::History);
        assert_eq!(all[1].insert, history[0].command); // Do not strip unsafe controls; insertion rejects them, copy preserves them.
        assert_eq!(all[1].exit_code, Some(1));
        assert!(all[1].detail.contains("exit 1") && all[1].detail.contains("/tmp/git"));
        assert_eq!(all[2].pin_target.as_ref().map(|p| p.2), Some(true));

        let scoped = search_entries(
            SearchFilter::History,
            HistoryScope::ThisFolder,
            "",
            "/tmp/git",
            &aliases,
            &history,
            &pinned,
        );
        assert_eq!(scoped.len(), 1);
        assert_eq!(scoped[0].insert, history[0].command);

        let only_pinned = search_entries(
            SearchFilter::History,
            HistoryScope::Pinned,
            "",
            "/tmp/git",
            &aliases,
            &history,
            &pinned,
        );
        assert_eq!(only_pinned.len(), 1);
        assert_eq!(only_pinned[0].label, "cargo test");

        assert!(
            search_entries(
                SearchFilter::Aliases,
                HistoryScope::AllFolders,
                "missing",
                "/tmp/git",
                &aliases,
                &history,
                &pinned,
            )
            .is_empty()
        );
        assert!(
            search_entries(
                SearchFilter::Output,
                HistoryScope::AllFolders,
                "",
                "/tmp/git",
                &aliases,
                &history,
                &pinned,
            )
            .is_empty()
        );
        assert!(SearchFilter::All.includes_output() && SearchFilter::Output.includes_output());
        assert!(
            !SearchFilter::History.includes_output() && !SearchFilter::Aliases.includes_output()
        );
        assert_eq!(
            search_entries(
                SearchFilter::All,
                HistoryScope::AllFolders,
                "",
                "/tmp/git",
                &vec![aliases[0].clone(); 201],
                &vec![history[0].clone(); 201],
                &pinned,
            )
            .len(),
            400
        );
    }
}
