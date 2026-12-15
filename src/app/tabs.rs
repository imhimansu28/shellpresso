//! Tab reordering (drag-and-drop & keyboard) and collapsible multi-tab groups.
use super::*;
use std::collections::HashSet;

pub(super) const GROUP_COLOR_SLOTS: [usize; 6] = [4, 2, 3, 5, 6, 1];

pub(super) fn group_color(theme: settings::Theme, slot: usize) -> u32 {
    // Gruvbox Light places its darker, higher-contrast tones in palette[8..].
    let bank = if theme.name == "Gruvbox Light Hard" {
        &theme.palette[8..]
    } else {
        &theme.palette[..8]
    };
    bank[GROUP_COLOR_SLOTS[slot % GROUP_COLOR_SLOTS.len()]]
}

#[derive(Clone, Debug)]
pub(super) struct TabGroup {
    pub(super) id: u64,
    pub(super) name: String,
    pub(super) color: usize,
    pub(super) collapsed: bool,
}

#[derive(Default)]
pub(super) struct TabGroupsState {
    pub(super) groups: Vec<TabGroup>,
    pub(super) next_id: u64,
    pub(super) selected_tabs: HashSet<String>,
    pub(super) draft_color: usize,
}

#[derive(Clone)]
pub(super) struct DraggedTab {
    pub(super) id: String,
    pub(super) label: String,
}

pub(super) struct DragTabChip {
    pub(super) label: String,
    pub(super) bg: u32,
    pub(super) fg: u32,
    pub(super) accent: u32,
}

impl Render for DragTabChip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.))
            .py(px(5.))
            .rounded(px(6.))
            .bg(rgb(self.bg))
            .border_1()
            .border_color(rgb(self.accent))
            .shadow_md()
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(self.fg))
            .child(self.label.clone())
    }
}

trait GroupedTab {
    fn tab_id(&self) -> &str;
    fn group_id(&self) -> Option<u64>;
    fn set_group_id(&mut self, group_id: Option<u64>);
}

impl GroupedTab for Session {
    fn tab_id(&self) -> &str {
        &self.id
    }

    fn group_id(&self) -> Option<u64> {
        self.group_id
    }

    fn set_group_id(&mut self, group_id: Option<u64>) {
        self.group_id = group_id;
    }
}

fn move_tab_in_vec<T: GroupedTab>(
    tabs: &mut Vec<T>,
    index: usize,
    delta: isize,
    collapsed_groups: &HashSet<u64>,
) -> Option<(usize, &'static str)> {
    if tabs.len() < 2 || delta == 0 || index >= tabs.len() {
        return None;
    }
    let target = index as isize + delta;
    if target < 0 || target >= tabs.len() as isize {
        return None;
    }
    let next = target as usize;
    let cur_g = tabs[index].group_id();
    let adj_g = tabs[next].group_id();

    if cur_g == adj_g {
        tabs.swap(index, next);
        return Some((next, "Reordered tab."));
    }

    if let Some(g) = cur_g {
        let count = tabs.iter().filter(|t| t.group_id() == Some(g)).count();
        // A single-member group can slide cleanly past an ungrouped neighbor without dissolving.
        if count == 1 && adj_g.is_none() {
            tabs.swap(index, next);
            return Some((next, "Reordered tab."));
        }
        // Detach at the boundary rather than dragging another group's members apart.
        tabs[index].set_group_id(None);
        return Some((index, "Moved tab out of group."));
    }

    if let Some(g) = adj_g {
        // Step over collapsed groups cleanly instead of dropping into hidden tabs.
        if collapsed_groups.contains(&g) {
            let item = tabs.remove(index);
            let insert_at = if delta < 0 {
                tabs.iter()
                    .position(|t| t.group_id() == Some(g))
                    .unwrap_or(0)
            } else {
                tabs.iter()
                    .rposition(|t| t.group_id() == Some(g))
                    .map_or(tabs.len(), |i| i + 1)
            };
            tabs.insert(insert_at, item);
            return Some((insert_at, "Moved tab past collapsed group."));
        }
        tabs[index].set_group_id(Some(g));
        return Some((index, "Added tab to group."));
    }

    None
}

fn drop_tab_on_tab_in_vec<T: GroupedTab>(
    tabs: &mut Vec<T>,
    dragged_id: &str,
    target_id: &str,
) -> bool {
    let Some(from) = tabs.iter().position(|t| t.tab_id() == dragged_id) else {
        return false;
    };
    let Some(to) = tabs.iter().position(|t| t.tab_id() == target_id) else {
        return false;
    };
    if from == to {
        return false;
    }
    let target_group = tabs[to].group_id();
    let mut item = tabs.remove(from);
    // Match the destination group so all group members stay contiguous after a drop.
    item.set_group_id(target_group);
    tabs.insert(to, item);
    true
}

fn drop_tab_on_group_in_vec<T: GroupedTab>(
    tabs: &mut Vec<T>,
    dragged_id: &str,
    group_id: u64,
) -> bool {
    let Some(from) = tabs.iter().position(|t| t.tab_id() == dragged_id) else {
        return false;
    };
    if tabs[from].group_id() == Some(group_id) {
        return false;
    }
    let mut item = tabs.remove(from);
    item.set_group_id(Some(group_id));
    let insert_at = tabs
        .iter()
        .rposition(|t| t.group_id() == Some(group_id))
        .map_or(tabs.len(), |i| i + 1);
    tabs.insert(insert_at, item);
    true
}

fn group_tabs_in_vec<T: GroupedTab>(
    tabs: &mut Vec<T>,
    selected_ids: &HashSet<String>,
    group_id: u64,
) -> usize {
    let Some(first_pos) = tabs.iter().position(|t| selected_ids.contains(t.tab_id())) else {
        return 0;
    };
    let mut selected = Vec::new();
    let mut remaining = Vec::with_capacity(tabs.len());
    for mut tab in tabs.drain(..) {
        if selected_ids.contains(tab.tab_id()) {
            tab.set_group_id(Some(group_id));
            selected.push(tab);
        } else {
            remaining.push(tab);
        }
    }
    let count = selected.len();
    let mut insert_at = first_pos.min(remaining.len());
    // Never splice the new group into the middle of an existing group's run.
    if insert_at > 0
        && let Some(existing_g) = remaining[insert_at - 1].group_id()
        && remaining.get(insert_at).and_then(GroupedTab::group_id) == Some(existing_g)
    {
        while remaining.get(insert_at).and_then(GroupedTab::group_id) == Some(existing_g) {
            insert_at += 1;
        }
    }
    remaining.splice(insert_at..insert_at, selected);
    *tabs = remaining;
    count
}

fn ungroup_tab_in_vec<T: GroupedTab>(tabs: &mut Vec<T>, session_id: &str) -> bool {
    let Some(pos) = tabs.iter().position(|t| t.tab_id() == session_id) else {
        return false;
    };
    let Some(gid) = tabs[pos].group_id() else {
        return false;
    };
    let mut item = tabs.remove(pos);
    item.set_group_id(None);
    // Keep remaining group members contiguous by placing the ungrouped tab after the group.
    let insert_at = match tabs.iter().rposition(|t| t.group_id() == Some(gid)) {
        Some(last_idx) if pos <= last_idx => last_idx + 1,
        _ => pos,
    };
    tabs.insert(insert_at, item);
    true
}

fn tab_strip_item_index(
    groups: &[TabGroup],
    session_groups: &[Option<u64>],
    target: usize,
) -> Option<usize> {
    if target >= session_groups.len() {
        return None;
    }
    if groups.is_empty() {
        return Some(target);
    }
    let mut visual = 0usize;
    let mut last_group = None;
    for (i, &gid) in session_groups.iter().enumerate() {
        if let Some(g) = gid
            && last_group != Some(g)
        {
            visual += 1;
        }
        last_group = gid;
        let collapsed =
            gid.is_some_and(|g| groups.iter().any(|group| group.id == g && group.collapsed));
        if collapsed {
            if i == target {
                return Some(visual.saturating_sub(1));
            }
            continue;
        }
        if i == target {
            return Some(visual);
        }
        visual += 1;
    }
    None
}

impl Workspace {
    pub(super) fn tab_group(&self, id: u64) -> Option<&TabGroup> {
        self.tab_groups.groups.iter().find(|group| group.id == id)
    }

    pub(super) fn tab_strip_index(&self, session_index: usize) -> Option<usize> {
        let session_groups: Vec<_> = self.sessions.iter().map(|s| s.group_id).collect();
        tab_strip_item_index(&self.tab_groups.groups, &session_groups, session_index)
    }

    pub(super) fn expand_group_for_session(&mut self, index: usize) {
        if let Some(gid) = self.sessions.get(index).and_then(|s| s.group_id)
            && let Some(group) = self.tab_groups.groups.iter_mut().find(|g| g.id == gid)
        {
            group.collapsed = false;
        }
    }

    pub(super) fn prune_empty_groups(&mut self) {
        let live_groups: HashSet<u64> = self.sessions.iter().filter_map(|s| s.group_id).collect();
        self.tab_groups
            .groups
            .retain(|group| live_groups.contains(&group.id));
        let live_ids: HashSet<&str> = self.sessions.iter().map(|s| s.id.as_str()).collect();
        self.tab_groups
            .selected_tabs
            .retain(|id| live_ids.contains(id.as_str()));
    }

    fn collapsed_group_ids(&self) -> HashSet<u64> {
        self.tab_groups
            .groups
            .iter()
            .filter(|g| g.collapsed)
            .map(|g| g.id)
            .collect()
    }

    pub(super) fn split_partner(&self) -> Option<usize> {
        if !self.split || self.sessions.len() <= 1 {
            return None;
        }
        let collapsed = self.collapsed_group_ids();
        pick_split_partner(self.active, self.sessions.len(), |idx| {
            self.sessions[idx]
                .group_id
                .is_some_and(|gid| collapsed.contains(&gid))
        })
    }

    pub(super) fn render_tab_strip(&self, cx: &mut Context<Self>) -> (Stateful<Div>, usize) {
        let c = self.settings.colors();
        let split_partner = self.split_partner();
        let mut tabs = div()
            .id("session-tabs")
            .flex()
            .items_center()
            .gap(px(4.))
            .min_w_0()
            .overflow_x_scroll()
            .track_scroll(&self.tabs_scroll);
        let mut last_group_id = None;
        let mut visible_tabs = 0usize;

        for (i, session) in self.sessions.iter().enumerate() {
            if let Some(gid) = session.group_id
                && last_group_id != Some(gid)
                && let Some(group) = self.tab_group(gid)
            {
                let gcol = group_color(c, group.color);
                let gname = group.name.clone();
                let collapsed = group.collapsed;
                let members = self
                    .sessions
                    .iter()
                    .filter(|s| s.group_id == Some(gid))
                    .count();
                let contains_active =
                    self.sessions.get(self.target).and_then(|s| s.group_id) == Some(gid);
                tabs = tabs.child(
                    div()
                        .id(("tab-group", gid as usize))
                        .flex_shrink_0()
                        .min_h(px(28.))
                        .px(px(8.))
                        .py(px(3.))
                        .rounded(px(5.))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .bg(rgba((gcol << 8) | 0x22))
                        .border_b_2()
                        .border_color(if collapsed && contains_active {
                            rgb(gcol)
                        } else {
                            rgba((gcol << 8) | 0x88)
                        })
                        .drag_over::<DraggedTab>(move |style, _, _, _| {
                            style.border_2().border_color(rgb(gcol))
                        })
                        .on_drop(cx.listener(move |this, dragged: &DraggedTab, w, cx| {
                            this.drop_tab_on_group(&dragged.id, gid, w, cx);
                        }))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.toggle_group_collapsed(gid, w, cx);
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, _, w, cx| {
                                cx.stop_propagation();
                                this.open_tab_groups_for(None, w, cx);
                            }),
                        )
                        .aria_label(format!(
                            "Tab group {gname}, {members} tabs, {}",
                            if collapsed { "collapsed" } else { "expanded" }
                        ))
                        .child(div().size(px(7.)).rounded_full().bg(rgb(gcol)))
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(c.fg))
                                .max_w(px(90.))
                                .truncate()
                                .child(gname),
                        )
                        .when(collapsed, |d| {
                            d.child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(c.muted))
                                    .child(format!("{members}")),
                            )
                        }),
                );
            }
            last_group_id = session.group_id;
            let group_tint = session
                .group_id
                .and_then(|gid| self.tab_group(gid))
                .map(|g| (group_color(c, g.color), g.collapsed));
            if group_tint.is_some_and(|(_, collapsed)| collapsed) {
                continue;
            }
            visible_tabs += 1;

            let name = session_name(&session.cwd, &session.label, session.running.as_deref());
            let selected = i == self.target;
            let is_split_pair = split_partner == Some(i) && !selected;
            let close_id = session.id.clone();
            let drag_id = session.id.clone();
            let drop_id = session.id.clone();
            let menu_id = session.id.clone();
            let drag_label = name.clone();
            let panel_bg = c.panel;
            let panel_fg = c.fg;
            let accent = c.accent;
            tabs = tabs.child(
                div()
                    .id(("tab-slot", i))
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .min_w(px(150.))
                    .max_w(px(230.))
                    .border_b_2()
                    .when_some(group_tint, |d, (gcol, _)| {
                        d.border_t_2().border_color(rgb(gcol))
                    })
                    .border_color(if selected {
                        rgb(c.accent)
                    } else if is_split_pair {
                        rgba((c.accent << 8) | 0x66)
                    } else {
                        rgb(c.bg)
                    })
                    .when(selected, |d| d.bg(rgba((c.accent << 8) | 0x12)))
                    .drag_over::<DraggedTab>(move |style, _, _, _| {
                        style.border_l_2().border_color(rgb(accent))
                    })
                    .on_drop(cx.listener(move |this, dragged: &DraggedTab, w, cx| {
                        this.drop_tab_on_tab(&dragged.id, &drop_id, w, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _, w, cx| {
                            cx.stop_propagation();
                            this.open_tab_groups_for(Some(menu_id.clone()), w, cx);
                        }),
                    )
                    .child(
                        self.control(("session", i))
                            .min_h(px(28.))
                            .py(px(3.))
                            .px(px(7.))
                            .min_w_0()
                            .flex_1()
                            .overflow_hidden()
                            .rounded_none()
                            .text_color(rgb(if selected { c.fg } else { c.muted }))
                            .aria_label(format!(
                                "Terminal tab {}: {} · {}",
                                i + 1,
                                name,
                                session.cwd
                            ))
                            .on_drag(
                                DraggedTab {
                                    id: drag_id,
                                    label: drag_label,
                                },
                                move |dragged, _, _, cx| {
                                    cx.new(|_| DragTabChip {
                                        label: dragged.label.clone(),
                                        bg: panel_bg,
                                        fg: panel_fg,
                                        accent,
                                    })
                                },
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(10.))
                                    .text_color(rgb(c.muted))
                                    .child(format!("{}", i + 1)),
                            )
                            .child(
                                (if session.editor_file.is_some() {
                                    Icon::Edit
                                } else if session.running.is_some() {
                                    Icon::Terminal
                                } else {
                                    Icon::Folder
                                })
                                .view()
                                .flex_shrink_0()
                                .text_color(rgb(
                                    if session.running.is_some() {
                                        c.accent
                                    } else {
                                        c.muted
                                    },
                                )),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(name),
                            )
                            .when(session.unseen_failure.is_some(), |d| {
                                d.child(
                                    div()
                                        .flex_shrink_0()
                                        .size(px(6.))
                                        .rounded_full()
                                        .bg(rgb(c.palette[1])),
                                )
                            })
                            .when(session.exited, |d| {
                                d.child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(10.))
                                        .text_color(rgb(c.muted))
                                        .child("exited"),
                                )
                            })
                            .on_click(
                                cx.listener(move |this, _, w, cx| this.select_session(i, w, cx)),
                            ),
                    )
                    .child(
                        self.toolbar_icon_button(("close-session", i), Icon::Close, "", false)
                            .aria_label(format!("Close terminal tab {}", i + 1))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                cx.stop_propagation();
                                this.request_close_session(close_id.clone(), w, cx);
                            })),
                    ),
            );
        }
        (tabs, visible_tabs)
    }

    fn rebind_active_target(&mut self, active_id: &str, target_id: &str) {
        self.active = self
            .sessions
            .iter()
            .position(|s| s.id == active_id)
            .unwrap_or(0);
        self.target = self
            .sessions
            .iter()
            .position(|s| s.id == target_id)
            .unwrap_or(self.active);
    }

    fn finish_tab_mutation(
        &mut self,
        active_id: &str,
        target_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prune_empty_groups();
        self.rebind_active_target(active_id, target_id);
        self.expand_group_for_session(self.target);
        self.sync_visibility(window, cx);
        cx.notify();
    }

    pub(super) fn move_current_tab(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.sessions.get(self.target).map(|s| s.id.clone()) else {
            return;
        };
        self.move_tab_by_id(&id, delta, window, cx);
    }

    pub(super) fn move_tab_by_id(
        &mut self,
        id: &str,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.sessions.iter().position(|s| s.id == id) else {
            return;
        };
        let active_id = self.sessions[self.active].id.clone();
        let target_id = self.sessions[self.target].id.clone();
        let collapsed = self.collapsed_group_ids();
        if let Some((_, message)) = move_tab_in_vec(&mut self.sessions, index, delta, &collapsed) {
            self.status = message.into();
            self.finish_tab_mutation(&active_id, &target_id, window, cx);
        }
    }

    pub(super) fn drop_tab_on_tab(
        &mut self,
        dragged_id: &str,
        target_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active_id = self.sessions[self.active].id.clone();
        let focused_id = self.sessions[self.target].id.clone();
        if drop_tab_on_tab_in_vec(&mut self.sessions, dragged_id, target_id) {
            self.status = "Moved tab.".into();
            self.finish_tab_mutation(&active_id, &focused_id, window, cx);
        }
    }

    pub(super) fn drop_tab_on_group(
        &mut self,
        dragged_id: &str,
        group_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tab_group(group_id).is_none() {
            return;
        }
        let active_id = self.sessions[self.active].id.clone();
        let target_id = self.sessions[self.target].id.clone();
        if drop_tab_on_group_in_vec(&mut self.sessions, dragged_id, group_id) {
            self.status = "Added tab to group.".into();
            self.finish_tab_mutation(&active_id, &target_id, window, cx);
        }
    }

    pub(super) fn create_tab_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prune_empty_groups();
        let mut chosen = self.tab_groups.selected_tabs.clone();
        if chosen.is_empty()
            && let Some(active) = self.sessions.get(self.target)
        {
            chosen.insert(active.id.clone());
        }
        if chosen.is_empty() {
            return;
        }
        self.tab_groups.next_id += 1;
        let id = self.tab_groups.next_id;
        let trimmed: String = self.drawer_input.trim().chars().take(24).collect();
        let name = if trimmed.is_empty() {
            format!("Group {id}")
        } else {
            trimmed
        };
        let color = self.tab_groups.draft_color;
        self.tab_groups.draft_color = (color + 1) % GROUP_COLOR_SLOTS.len();

        let active_id = self.sessions[self.active].id.clone();
        let target_id = self.sessions[self.target].id.clone();
        let count = group_tabs_in_vec(&mut self.sessions, &chosen, id);
        self.tab_groups.groups.push(TabGroup {
            id,
            name: name.clone(),
            color,
            collapsed: false,
        });
        self.drawer_input.clear();
        self.tab_groups.selected_tabs.clear();
        self.status = format!("Created group “{name}” ({count} tabs).");
        self.finish_tab_mutation(&active_id, &target_id, window, cx);
    }

    pub(super) fn toggle_group_collapsed(
        &mut self,
        group_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pos) = self.tab_groups.groups.iter().position(|g| g.id == group_id) else {
            return;
        };
        let collapsed = !self.tab_groups.groups[pos].collapsed;
        self.tab_groups.groups[pos].collapsed = collapsed;
        let name = self.tab_groups.groups[pos].name.clone();
        self.status = if collapsed {
            format!("Collapsed group “{name}”.")
        } else {
            format!("Expanded group “{name}”.")
        };
        // Re-evaluate split partner when a group collapses so Split View never hides behind a pill.
        if self.split {
            self.sync_visibility(window, cx);
        }
        cx.notify();
    }

    pub(super) fn add_tab_to_group(
        &mut self,
        session_id: &str,
        group_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(group) = self.tab_groups.groups.iter_mut().find(|g| g.id == group_id) {
            group.collapsed = false;
        } else {
            return;
        }
        let active_id = self.sessions[self.active].id.clone();
        let target_id = self.sessions[self.target].id.clone();
        if drop_tab_on_group_in_vec(&mut self.sessions, session_id, group_id) {
            self.status = "Added tab to group.".into();
            self.finish_tab_mutation(&active_id, &target_id, window, cx);
        }
    }

    pub(super) fn new_tab_in_group(
        &mut self,
        group_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.add_session(None, window, cx) {
            self.status = error.to_string();
            cx.notify();
            return;
        }
        if let Some(new_id) = self.sessions.get(self.target).map(|s| s.id.clone()) {
            self.add_tab_to_group(&new_id, group_id, window, cx);
        }
    }

    pub(super) fn ungroup_tab(
        &mut self,
        session_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active_id = self.sessions[self.active].id.clone();
        let target_id = self.sessions[self.target].id.clone();
        if ungroup_tab_in_vec(&mut self.sessions, session_id) {
            self.status = "Removed tab from group.".into();
            self.finish_tab_mutation(&active_id, &target_id, window, cx);
        }
    }

    pub(super) fn dissolve_group(&mut self, group_id: u64, cx: &mut Context<Self>) {
        for session in &mut self.sessions {
            if session.group_id == Some(group_id) {
                session.group_id = None;
            }
        }
        self.prune_empty_groups();
        self.status = "Ungrouped tabs without closing shells.".into();
        cx.notify();
    }

    pub(super) fn open_tab_groups_for(
        &mut self,
        preselect_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.drawer != Some(Drawer::TabGroups) {
            self.open_drawer(Drawer::TabGroups, window, cx);
        } else {
            self.drawer_focus.focus(window, cx);
        }
        if let Some(id) = preselect_id {
            self.tab_groups.selected_tabs.insert(id);
        }
        cx.notify();
    }

    pub(super) fn tab_groups_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = self.settings.colors();
        let mut colors_row = div().flex().items_center().gap_2();
        for slot in 0..GROUP_COLOR_SLOTS.len() {
            let swatch = group_color(c, slot);
            let active = self.tab_groups.draft_color == slot;
            colors_row = colors_row.child(
                div()
                    .id(("tab-group-color", slot))
                    .size(px(20.))
                    .rounded_full()
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgb(swatch))
                    .when(active, |d| d.border_2().border_color(rgb(c.fg)))
                    .aria_label(format!("Group color {}", slot + 1))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.tab_groups.draft_color = slot;
                        cx.notify();
                    })),
            );
        }

        let selected_count = self
            .sessions
            .iter()
            .filter(|s| self.tab_groups.selected_tabs.contains(&s.id))
            .count()
            .max(usize::from(!self.sessions.is_empty()));

        let mut panel = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(c.muted))
                            .child("Group color"),
                    )
                    .child(colors_row),
            )
            .child({
                let create_label = format!(
                    "Create group ({selected_count} {})",
                    if selected_count == 1 { "tab" } else { "tabs" }
                );
                self.control("tab-group-create")
                    .aria_label(create_label.clone())
                    .bg(rgb(c.selection))
                    .text_color(rgb(c.accent))
                    .border_1()
                    .border_color(rgb(c.accent))
                    .child(Icon::Layers.view().text_color(rgb(c.accent)))
                    .child(create_label)
                    .on_click(cx.listener(|this, _, w, cx| this.create_tab_group(w, cx)))
            })
            .child(section_label(
                "Open tabs · drag in header or reorder here",
                c.muted,
            ));

        let last_idx = self.sessions.len().saturating_sub(1);
        for (i, session) in self.sessions.iter().enumerate() {
            let sid = session.id.clone();
            let check_id = sid.clone();
            let left_id = sid.clone();
            let right_id = sid.clone();
            let ungroup_id = sid.clone();
            let checked = self.tab_groups.selected_tabs.contains(&sid);
            let title = session_name(&session.cwd, &session.label, session.running.as_deref());
            let group_meta = session
                .group_id
                .and_then(|gid| self.tab_group(gid))
                .map(|g| (g.name.clone(), group_color(c, g.color)));

            let mut row = div()
                .id(("tab-order-row", i))
                .p(px(6.))
                .rounded(px(5.))
                .border_1()
                .border_color(rgb(if i == self.target { c.accent } else { c.line }))
                .when(checked, |d| d.bg(rgb(c.selection)))
                .flex()
                .items_center()
                .gap_1()
                .child(
                    self.icon_button(
                        ("tab-select", i),
                        if checked { Icon::Check } else { Icon::Square },
                        "",
                        checked,
                    )
                    .min_h(px(26.))
                    .min_w(px(26.))
                    .p(px(3.))
                    .aria_label(format!("Select tab {} for grouping", i + 1))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.tab_groups.selected_tabs.insert(check_id.clone()) {
                            this.tab_groups.selected_tabs.remove(&check_id);
                        }
                        cx.notify();
                    })),
                )
                .child(
                    div()
                        .id(("tab-focus-row", i))
                        .flex_1()
                        .min_w_0()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.select_session(i, w, cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(rgb(c.muted))
                                        .child(format!("{}.", i + 1)),
                                )
                                .child(div().flex_1().min_w_0().truncate().child(title)),
                        )
                        .when_some(group_meta, |col, (gname, gcol)| {
                            col.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(div().size(px(6.)).rounded_full().bg(rgb(gcol)))
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(rgb(c.muted))
                                            .truncate()
                                            .child(gname),
                                    ),
                            )
                        }),
                )
                .child(
                    self.icon_button(("tab-move-left", i), Icon::ChevronUp, "", false)
                        .min_h(px(26.))
                        .min_w(px(26.))
                        .p(px(3.))
                        .aria_label(format!("Move tab {} left", i + 1))
                        .when(i == 0, |b| b.opacity(0.35).cursor_default())
                        .when(i > 0, |b| {
                            b.on_click(cx.listener(move |this, _, w, cx| {
                                this.move_tab_by_id(&left_id, -1, w, cx);
                            }))
                        }),
                )
                .child(
                    self.icon_button(("tab-move-right", i), Icon::ChevronDown, "", false)
                        .min_h(px(26.))
                        .min_w(px(26.))
                        .p(px(3.))
                        .aria_label(format!("Move tab {} right", i + 1))
                        .when(i == last_idx, |b| b.opacity(0.35).cursor_default())
                        .when(i < last_idx, |b| {
                            b.on_click(cx.listener(move |this, _, w, cx| {
                                this.move_tab_by_id(&right_id, 1, w, cx);
                            }))
                        }),
                );

            if session.group_id.is_some() {
                row = row.child(
                    self.icon_button(("tab-ungroup", i), Icon::Close, "", false)
                        .min_h(px(26.))
                        .min_w(px(26.))
                        .p(px(3.))
                        .aria_label(format!("Remove tab {} from group", i + 1))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.ungroup_tab(&ungroup_id, w, cx);
                        })),
                );
            }
            panel = panel.child(row);
        }

        if !self.tab_groups.groups.is_empty() {
            panel = panel.child(section_label("Groups", c.muted));
            let active_session = &self.sessions[self.target];
            for (index, group) in self.tab_groups.groups.iter().enumerate() {
                let gid = group.id;
                let col = group_color(c, group.color);
                let members = self
                    .sessions
                    .iter()
                    .filter(|s| s.group_id == Some(gid))
                    .count();
                let active_id = active_session.id.clone();
                let can_add_active = active_session.group_id != Some(gid);
                let mut actions = div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(
                        self.button(
                            ("group-collapse", index),
                            if group.collapsed { "Show" } else { "Hide" },
                        )
                        .min_h(px(24.))
                        .py(px(2.))
                        .px(px(7.))
                        .text_size(px(11.))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.toggle_group_collapsed(gid, w, cx);
                        })),
                    )
                    .child(
                        self.button(("group-new-tab", index), "+ Tab")
                            .min_h(px(24.))
                            .py(px(2.))
                            .px(px(7.))
                            .text_size(px(11.))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.new_tab_in_group(gid, w, cx);
                            })),
                    );
                if can_add_active {
                    actions = actions.child(
                        self.button(("group-add-active", index), "+ Active")
                            .min_h(px(24.))
                            .py(px(2.))
                            .px(px(7.))
                            .text_size(px(11.))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.add_tab_to_group(&active_id, gid, w, cx);
                            })),
                    );
                }
                actions = actions.child(
                    self.button(("group-dissolve", index), "Ungroup")
                        .min_h(px(24.))
                        .py(px(2.))
                        .px(px(7.))
                        .text_size(px(11.))
                        .text_color(rgb(c.palette[1]))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dissolve_group(gid, cx);
                        })),
                );
                panel = panel.child(
                    div()
                        .id(("tab-group-row", index))
                        .p_2()
                        .rounded(px(5.))
                        .border_1()
                        .border_color(rgb(c.line))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().size(px(8.)).rounded_full().bg(rgb(col)))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(group.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(rgb(c.muted))
                                        .child(format!("{members}")),
                                ),
                        )
                        .child(actions),
                );
            }
        }

        panel
            .child(
                div()
                    .mt_1()
                    .text_size(px(10.))
                    .text_color(rgb(c.muted))
                    .child("Drag tabs in the header or use Ctrl+Cmd+←/→ to reorder. Ungrouping never closes terminal sessions."),
            )
            .into_any_element()
    }
}

/// Picks the next uncollapsed tab after `active` for Split View, falling back to
/// `(active + 1) % len` only when every other tab is collapsed.
pub(super) fn pick_split_partner(
    active: usize,
    len: usize,
    is_collapsed: impl Fn(usize) -> bool,
) -> Option<usize> {
    if len <= 1 || active >= len {
        return None;
    }
    for offset in 1..len {
        let candidate = (active + offset) % len;
        if !is_collapsed(candidate) {
            return Some(candidate);
        }
    }
    Some((active + 1) % len)
}

#[cfg(test)]
mod tests {
    use super::{
        GroupedTab, TabGroup, drop_tab_on_group_in_vec, drop_tab_on_tab_in_vec, group_tabs_in_vec,
        move_tab_in_vec, pick_split_partner, tab_strip_item_index, ungroup_tab_in_vec,
    };
    use std::collections::HashSet;

    #[derive(Clone, Debug, PartialEq, Eq)]
    struct StubTab {
        id: String,
        group: Option<u64>,
    }

    impl GroupedTab for StubTab {
        fn tab_id(&self) -> &str {
            &self.id
        }

        fn group_id(&self) -> Option<u64> {
            self.group
        }

        fn set_group_id(&mut self, group_id: Option<u64>) {
            self.group = group_id;
        }
    }

    fn tab(id: &str, group: Option<u64>) -> StubTab {
        StubTab {
            id: id.into(),
            group,
        }
    }

    #[test]
    fn move_tab_swaps_detaches_enters_and_skips_collapsed_groups() {
        let mut tabs = vec![
            tab("a", Some(1)),
            tab("b", Some(1)),
            tab("c", None),
            tab("d", None),
        ];
        let collapsed = HashSet::new();
        // Swap within same group.
        assert_eq!(move_tab_in_vec(&mut tabs, 0, 1, &collapsed).unwrap().0, 1);
        assert_eq!(tabs[0].id, "b");
        assert_eq!(tabs[1].id, "a");

        // Moving out at a group boundary detaches cleanly instead of splitting the group.
        assert_eq!(move_tab_in_vec(&mut tabs, 1, 1, &collapsed).unwrap().0, 1);
        assert_eq!(tabs[1].group, None);
        assert_eq!(tabs[0].group, Some(1));

        // 1-tab group swaps past an ungrouped tab without dissolving.
        assert_eq!(move_tab_in_vec(&mut tabs, 0, 1, &collapsed).unwrap().0, 1);
        assert_eq!(tabs[1].id, "b");
        assert_eq!(tabs[1].group, Some(1));

        // Ungrouped tab moving against collapsed group jumps completely past it.
        let collapsed_one = HashSet::from([1]);
        assert_eq!(
            move_tab_in_vec(&mut tabs, 0, 1, &collapsed_one).unwrap().0,
            1
        );
        assert_eq!(
            tabs.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            ["b", "a", "c", "d"]
        );
        assert_eq!(tabs[1].group, None);

        // Moving against expanded group enters at its edge.
        assert_eq!(move_tab_in_vec(&mut tabs, 1, -1, &collapsed).unwrap().0, 1);
        assert_eq!(tabs[1].group, Some(1));
    }

    #[test]
    fn drop_tab_on_tab_and_group_preserves_contiguity() {
        let mut tabs = vec![
            tab("a", Some(1)),
            tab("b", Some(1)),
            tab("c", None),
            tab("d", Some(2)),
        ];
        assert!(drop_tab_on_tab_in_vec(&mut tabs, "c", "a"));
        assert_eq!(tabs[0], tab("c", Some(1)));
        assert_eq!(pick_split_partner(0, 4, |i| i == 1 || i == 2), Some(3));
        assert_eq!(pick_split_partner(0, 3, |i| i != 0), Some(1));
        assert_eq!(pick_split_partner(0, 1, |_| false), None);
        assert!(drop_tab_on_group_in_vec(&mut tabs, "c", 2));
        assert_eq!(
            tabs.iter()
                .map(|t| (t.id.as_str(), t.group))
                .collect::<Vec<_>>(),
            [
                ("a", Some(1)),
                ("b", Some(1)),
                ("d", Some(2)),
                ("c", Some(2))
            ]
        );
    }

    #[test]
    fn group_tabs_never_splits_existing_group_and_ungroup_keeps_contiguity() {
        let mut ordered = vec![
            tab("a", None),
            tab("b", Some(1)),
            tab("f", Some(1)),
            tab("d", Some(1)),
            tab("c", None),
            tab("e", None),
        ];
        // Picking "f" from the middle of group 1 places the new group after group 1
        // instead of splitting [b, d] apart.
        let picked = HashSet::from(["f".into(), "e".into()]);
        assert_eq!(group_tabs_in_vec(&mut ordered, &picked, 2), 2);
        assert_eq!(
            ordered
                .iter()
                .map(|t| (t.id.as_str(), t.group))
                .collect::<Vec<_>>(),
            [
                ("a", None),
                ("b", Some(1)),
                ("d", Some(1)),
                ("f", Some(2)),
                ("e", Some(2)),
                ("c", None)
            ]
        );

        // Adding "a" into group 2 then ungrouping the first member "f" keeps remaining members contiguous.
        assert!(drop_tab_on_group_in_vec(&mut ordered, "a", 2));
        assert!(ungroup_tab_in_vec(&mut ordered, "f"));
        let g2_positions: Vec<_> = ordered
            .iter()
            .enumerate()
            .filter_map(|(i, t)| (t.group == Some(2)).then_some(i))
            .collect();
        assert!(g2_positions.windows(2).all(|w| w[1] == w[0] + 1));
    }

    #[test]
    fn tab_strip_index_tracks_pills_and_collapsed_groups() {
        let sessions = [Some(1), Some(1), None, Some(2)];
        let expanded = vec![
            TabGroup {
                id: 1,
                name: "API".into(),
                color: 0,
                collapsed: false,
            },
            TabGroup {
                id: 2,
                name: "UI".into(),
                color: 1,
                collapsed: true,
            },
        ];
        // Visual slots: [pill 1, tab 0, tab 1, tab 2, pill 2]
        assert_eq!(tab_strip_item_index(&expanded, &sessions, 0), Some(1));
        assert_eq!(tab_strip_item_index(&expanded, &sessions, 1), Some(2));
        assert_eq!(tab_strip_item_index(&expanded, &sessions, 2), Some(3));
        assert_eq!(tab_strip_item_index(&expanded, &sessions, 3), Some(4));
        assert_eq!(tab_strip_item_index(&[], &sessions, 3), Some(3));
    }
}
