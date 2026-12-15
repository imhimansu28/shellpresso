//! Minimal terminal scrollback Find (`Cmd+F`) and Command Palette (`Cmd+K`).
use super::*;
use crate::git::matches_words;

#[derive(Clone)]
pub(super) enum PaletteAction {
    Open(Drawer),
    NewTab,
    CloseTab,
    Split,
    Tasks,
    Notify,
    LongNotify,
    MoveTab(isize),
    Zoom(Option<f32>),
    Switch(String),
}

#[derive(Clone)]
pub(super) struct PaletteEntry {
    pub(super) label: String,
    pub(super) detail: String,
    pub(super) icon: Icon,
    pub(super) shortcut: Option<&'static str>,
    pub(super) action: PaletteAction,
}

impl Workspace {
    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.drawer == Some(Drawer::Find) {
            self.close_drawer(window, cx);
            return;
        }
        self.open_drawer(Drawer::Find, window, cx);
        self.update_find(cx);
    }

    pub(super) fn update_find(&mut self, cx: &mut Context<Self>) {
        let action = if self.find_query.is_empty() {
            "end_search".to_owned()
        } else {
            format!("search:{}", self.find_query)
        };
        if let Some(session) = self.sessions.get(self.target) {
            session.terminal.update(cx, |t, _| t.action(&action));
        }
    }

    pub(super) fn navigate_find(&mut self, reverse: bool, cx: &mut Context<Self>) {
        let direction = if reverse { "previous" } else { "next" };
        if let Some(session) = self.sessions.get(self.target) {
            session
                .terminal
                .update(cx, |t, _| t.action(&format!("navigate_search:{direction}")));
        }
    }

    pub(super) fn find_panel(
        &self,
        mut body: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = self.settings.colors();
        let (total, selected) = self.sessions[self.target].terminal.read(cx).search_status();
        let summary = match (self.find_query.is_empty(), total, selected) {
            (true, _, _) => "Type above to find text in this tab’s scrollback.".into(),
            (false, Some(0), _) => "No matches in this tab.".into(),
            (false, Some(total), Some(selected)) => {
                format!("{} of {total} matches", selected + 1)
            }
            (false, Some(total), None) => format!("{total} matches"),
            (false, None, _) => "Searching…".into(),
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
                    .child(
                        self.button("search-prev", "Previous")
                            .on_click(cx.listener(|this, _, _, cx| this.navigate_find(true, cx))),
                    )
                    .child(
                        self.button("search-next", "Next")
                            .on_click(cx.listener(|this, _, _, cx| this.navigate_find(false, cx))),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(c.muted))
                    .child("Enter: next · Shift+Enter: previous · Escape: close."),
            );
        body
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
                "Changed files, worktrees & open folders",
                Icon::Git,
                Some("Cmd+P"),
                PaletteAction::Open(Drawer::Git),
            ),
            (
                "Find in terminal",
                "Search current tab scrollback",
                Icon::Search,
                Some("Cmd+F"),
                PaletteAction::Open(Drawer::Find),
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
                "Rename current tab",
                "Session label override",
                Icon::Edit,
                Some("Cmd+Shift+R"),
                PaletteAction::Open(Drawer::Rename),
            ),
            (
                "Close current tab",
                "Asks confirmation before closing live shells",
                Icon::Close,
                Some("Cmd+W"),
                PaletteAction::CloseTab,
            ),
            (
                "Toggle split",
                "Pair focused tab with next visible session",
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
                "Spotify",
                "Zero-config local Spotify.app controls",
                Icon::Play,
                Some("Cmd+Shift+M"),
                PaletteAction::Open(Drawer::Music),
            ),
            (
                "Settings",
                "Theme, font, shell and files",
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

        entries
            .into_iter()
            .filter(|e| matches_words(&format!("{} {}", e.label, e.detail), &self.drawer_input))
            .take(30)
            .collect()
    }

    pub(super) fn run_palette(
        &mut self,
        action: PaletteAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_drawer(window, cx);
        match action {
            PaletteAction::Open(Drawer::Find) => self.open_find(window, cx),
            PaletteAction::Open(drawer) => self.open_drawer(drawer, window, cx),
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
        }
    }

    pub(super) fn palette_panel(
        &self,
        mut body: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = self.settings.colors();
        body = body.track_scroll(&self.drawer_scroll);
        let entries = self.palette_entries();
        if entries.is_empty() {
            body = body.child("No matching commands or open tabs.");
        }
        for (index, entry) in entries.into_iter().enumerate() {
            body = body.child(
                div()
                    .id(("palette-entry", index))
                    .p_2()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .when(index == self.drawer_index, |d| d.bg(rgb(c.selection)))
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
}

#[cfg(test)]
mod tests {
    use crate::git::matches_words;

    #[test]
    fn word_matching_is_case_insensitive_and_multi_term() {
        assert!(matches_words("Rename Current Tab", "tab rename"));
        assert!(!matches_words("Rename Current Tab", "spotify"));
        assert!(matches_words("anything", ""));
    }
}
