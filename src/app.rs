use crate::{
    icons::Icon,
    org,
    settings::{self, Settings, THEMES},
    shell::{SessionBridge, ShellEvent},
    spotify::{self, MusicCommand, MusicEvent},
    store::{self, QuoteCache},
    terminal::Terminal,
};
mod git;
mod music;
mod search;
mod settings_ui;
#[cfg(feature = "smoke-test")]
mod smoke;
mod tabs;
mod tasks;

use anyhow::{Context as _, Result};
use git::GitDoctor;
use gpui::{prelude::*, *};
use gpui_libghostty::TerminalOptions;
use music::MusicState;
use settings_ui::SettingsGroup;
use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};
use tabs::TabGroupsState;
use tasks::{TasksState, task_editor_command};

pub(super) const MAX_SESSIONS: usize = 16;
const MAX_RECENT_CWDS: usize = 24;

actions!(
    shellpresso,
    [
        ToggleSidebar,
        ShowSettings,
        FindOutput,
        NewSession,
        CloseSession,
        Split,
        Quit,
        NextSession,
        PreviousSession,
        LargerFont,
        SmallerFont,
        ResetFont,
        ShowPalette,
        RenameSession,
        NotifyCompletion,
        ShowMusic,
        ShowGit,
        ShowTabGroups,
        MoveTabLeft,
        MoveTabRight,
        SelectTab1,
        SelectTab2,
        SelectTab3,
        SelectTab4,
        SelectTab5,
        SelectTab6,
        SelectTab7,
        SelectTab8,
        SelectTab9
    ]
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Drawer {
    Find,
    Settings,
    Palette,
    Rename,
    Music,
    Git,
    TabGroups,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct LastCommand {
    pub(super) duration: f64,
    pub(super) exit_code: i32,
}

struct Session {
    id: String,
    terminal: Entity<Terminal>,
    bridge: SessionBridge,
    cwd: String,
    /// Foreground command line while it runs; titles the tab.
    running: Option<String>,
    last: Option<LastCommand>,
    exited: bool,
    label: String,
    editor_file: Option<PathBuf>,
    notify_on_finish: bool,
    /// Non-zero exit code recorded while this tab was unfocused; cleared on focus.
    unseen_failure: Option<i32>,
    group_id: Option<u64>,
}

pub struct Workspace {
    settings: Settings,
    quotes: QuoteCache,
    daily_quote: Option<(chrono::NaiveDate, String)>,
    quote_checked: Instant,
    sessions: Vec<Session>,
    recent_cwds: Vec<String>,
    active: usize,
    target: usize,
    split: bool,
    tabs_scroll: ScrollHandle,
    drawer: Option<Drawer>,
    drawer_focus: FocusHandle,
    find_query: String,
    drawer_input: String,
    drawer_index: usize,
    drawer_scroll: ScrollHandle,
    settings_group: Option<SettingsGroup>,
    status: String,
    config: tempfile::NamedTempFile,
    watermark: tempfile::NamedTempFile,
    serial: u64,
    tick: Option<Task<()>>,
    allow_close: bool,
    confirming: bool,
    isolated: bool,
    tasks: TasksState,
    music: MusicState,
    git_doctor: GitDoctor,
    tab_groups: TabGroupsState,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Result<Self> {
        let settings = Settings::load()?;
        let quotes = QuoteCache::open(&settings::data_dir()?.join("daily-quote.json"));
        let config = tempfile::NamedTempFile::new()?;
        let mut watermark = tempfile::Builder::new()
            .prefix("shellpresso-watermark-")
            .suffix(".png")
            .tempfile()?;
        watermark.write_all(include_bytes!("../assets/terminal-watermark.png"))?;
        watermark.flush()?;
        let isolated =
            cfg!(feature = "smoke-test") && std::env::args_os().any(|a| a == "--smoke-test");
        let tasks = TasksState::new(cx);
        let mut this = Self {
            settings,
            quotes,
            daily_quote: None,
            quote_checked: Instant::now(),
            sessions: vec![],
            recent_cwds: vec![],
            active: 0,
            target: 0,
            split: false,
            tabs_scroll: ScrollHandle::new(),
            drawer: None,
            drawer_focus: cx.focus_handle(),
            find_query: String::new(),
            drawer_input: String::new(),
            drawer_index: 0,
            drawer_scroll: ScrollHandle::new(),
            settings_group: None,
            status: String::new(),
            config,
            watermark,
            serial: 0,
            tick: None,
            allow_close: false,
            confirming: false,
            isolated,
            tasks,
            music: MusicState::new(isolated),
            git_doctor: GitDoctor::default(),
            tab_groups: TabGroupsState::default(),
        };
        cx.on_blur(&this.tasks.menu_focus, window, |this, _, cx| {
            if this.tasks.menu.take().is_some() {
                cx.notify();
            }
        })
        .detach();
        this.refresh_daily_quote(chrono::Local::now().naive_local());
        this.write_config()?;
        this.reload_org();
        this.add_session(None, window, cx)?;
        Ok(this)
    }

    fn record_cwd(&mut self, cwd: &str) {
        if cwd.is_empty() {
            return;
        }
        self.recent_cwds.retain(|existing| existing != cwd);
        self.recent_cwds.insert(0, cwd.to_owned());
        self.recent_cwds.truncate(MAX_RECENT_CWDS);
    }

    pub(super) fn recent_directories(&self) -> Vec<String> {
        let mut dirs = Vec::new();
        for session in self.sessions.iter().filter(|s| !s.exited) {
            if !dirs.contains(&session.cwd) {
                dirs.push(session.cwd.clone());
            }
        }
        for cwd in &self.recent_cwds {
            if !dirs.contains(cwd) {
                dirs.push(cwd.clone());
            }
        }
        dirs
    }

    fn write_config(&mut self) -> Result<()> {
        self.config.as_file_mut().set_len(0)?;
        use std::io::Seek;
        self.config.as_file_mut().rewind()?;
        let watermark_path = self
            .watermark
            .path()
            .to_str()
            .context("Watermark path is not UTF-8")?;
        anyhow::ensure!(
            !watermark_path.chars().any(char::is_control),
            "Watermark path contains control characters"
        );
        self.config
            .write_all(self.settings.terminal_config(watermark_path).as_bytes())?;
        self.config.flush()?;
        Ok(())
    }

    fn save_settings(&mut self) {
        if let Err(e) = self.settings.save() {
            self.status = format!("Could not save settings: {e}");
        }
    }

    fn apply_settings(&mut self, cx: &mut Context<Self>) {
        if let Err(e) = self.write_config() {
            self.status = e.to_string();
            cx.notify();
            return;
        }
        for s in &self.sessions {
            if let Err(e) = s
                .terminal
                .update(cx, |t, _| t.apply_config(self.config.path()))
            {
                self.status = e;
            }
        }
        self.save_settings();
        cx.notify();
    }

    fn add_session(
        &mut self,
        editor_file: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.add_session_in(None, editor_file, window, cx)
    }

    fn add_session_in(
        &mut self,
        initial_cwd: Option<PathBuf>,
        editor_file: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if self.sessions.len() >= MAX_SESSIONS {
            anyhow::bail!(
                "Maximum of {MAX_SESSIONS} sessions are already open. Close an unused session first."
            );
        }
        let bridge =
            SessionBridge::new(self.settings.coffee_prompt, self.settings.fuzzy_completion)?;
        let fallback_cwd = self
            .sessions
            .get(self.target)
            .map(|s| PathBuf::from(&s.cwd))
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()));
        let cwd = editor_file
            .as_ref()
            .and_then(|path| path.parent())
            .map(PathBuf::from)
            .or_else(|| initial_cwd.filter(|p| p.is_dir()))
            .unwrap_or(fallback_cwd);
        let command = match &editor_file {
            Some(path) => task_editor_command(&bridge.command(), path, self.isolated)?,
            None => bridge.command(),
        };
        let mut opts = TerminalOptions::new(command, &cwd);
        opts.quiet_login = true;
        opts.clipboard_approval = Some(std::sync::Arc::new(|request| {
            request.operation == gpui_libghostty::ClipboardOperation::Paste
                && crate::terminal::approve_paste(request.text)
        }));
        let terminal = Terminal::spawn(opts, window, cx).map_err(anyhow::Error::msg)?;
        terminal
            .update(cx, |t, _| t.apply_config(self.config.path()))
            .map_err(anyhow::Error::msg)?;
        self.serial += 1;
        let label = editor_file
            .as_ref()
            .map(|path| {
                let is_org = self.settings.org_file.as_ref().is_some_and(|org| {
                    org == path || org.canonicalize().ok().as_ref() == Some(path)
                });
                let prefix = if is_org { "Tasks" } else { "Edit" };
                format!(
                    "{prefix} · {}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                )
            })
            .unwrap_or_default();
        let cwd_str = cwd.display().to_string();
        self.record_cwd(&cwd_str);
        self.sessions.push(Session {
            id: format!(
                "{}-{}-{}",
                std::process::id(),
                chrono::Utc::now().timestamp_millis(),
                self.serial
            ),
            terminal,
            bridge,
            cwd: cwd_str,
            running: None,
            last: None,
            exited: false,
            label,
            editor_file,
            notify_on_finish: false,
            unseen_failure: None,
            group_id: None,
        });
        self.select_session(self.sessions.len() - 1, window, cx);
        Ok(())
    }

    fn select_session(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.sessions.len() {
            return;
        }
        if self.drawer == Some(Drawer::Rename) {
            self.close_drawer(window, cx);
        }
        self.active = index;
        self.set_target(index, cx);
        self.expand_group_for_session(index);
        self.sessions[index].unseen_failure = None;
        self.sync_visibility(window, cx);
        cx.notify();
    }

    fn session_visible(&self, index: usize) -> bool {
        index == self.active || self.split_partner() == Some(index)
    }

    fn sync_visibility(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tasks.menu = None;
        // If every non-active tab was inside a collapsed group when Split View
        // activated, expand the chosen fallback partner so its tab chip stays visible.
        if let Some(partner) = self.split_partner() {
            self.expand_group_for_session(partner);
        }
        if !self.session_visible(self.target) {
            self.set_target(self.active, cx);
        }
        if let Some(item) = self.tab_strip_index(self.target) {
            self.tabs_scroll.scroll_to_item(item);
        }
        for (i, s) in self.sessions.iter().enumerate() {
            let visible = self.session_visible(i);
            s.terminal.update(cx, |t, _| t.set_visible(visible));
        }
        if self.drawer.is_none() {
            self.focus_terminal(window, cx);
        } else {
            // A tab change must not leave GPUI focus on the hidden old pane.
            self.drawer_focus.focus(window, cx);
        }
    }

    fn set_target(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(session) = self.sessions.get_mut(index) {
            session.unseen_failure = None;
        }
        if self.target == index {
            return;
        }
        if self.drawer == Some(Drawer::Find) {
            if let Some(session) = self.sessions.get(self.target) {
                session.terminal.update(cx, |t, _| t.action("end_search"));
            }
            if !self.find_query.is_empty() {
                self.sessions[index]
                    .terminal
                    .update(cx, |t, _| t.action(&format!("search:{}", self.find_query)));
            }
        }
        self.target = index;
        if let Some(item) = self.tab_strip_index(index) {
            self.tabs_scroll.scroll_to_item(item);
        }
    }

    fn close_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.drawer == Some(Drawer::Find)
            && let Some(session) = self.sessions.get(self.target)
        {
            session.terminal.update(cx, |t, _| t.action("end_search"));
        }
        self.drawer = None;
        self.drawer_input.clear();
        self.focus_terminal(window, cx);
        cx.notify();
    }

    fn focus_terminal(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = self.sessions.get(self.target) {
            s.terminal.update(cx, |t, cx| t.focus(window, cx));
        }
    }

    fn open_drawer(&mut self, drawer: Drawer, window: &mut Window, cx: &mut Context<Self>) {
        self.tasks.menu = None;
        if self.drawer == Some(drawer) {
            self.close_drawer(window, cx);
            return;
        }
        if self.drawer == Some(Drawer::Find)
            && let Some(session) = self.sessions.get(self.target)
        {
            session.terminal.update(cx, |t, _| t.action("end_search"));
        }
        if let Some(index) = self
            .sessions
            .iter()
            .position(|s| s.terminal.read(cx).is_focused(window))
        {
            self.set_target(index, cx);
        }
        self.drawer = Some(drawer);
        self.drawer_input = match drawer {
            Drawer::Rename => self.sessions[self.target].label.clone(),
            _ => String::new(),
        };
        self.drawer_index = 0;
        self.drawer_scroll.scroll_to_item(0);
        self.drawer_focus.focus(window, cx);
        if drawer == Drawer::Find {
            self.update_find(cx);
        }
        if drawer == Drawer::Git {
            self.refresh_git(cx);
        }
        if drawer == Drawer::Music && self.settings.spotify_enabled {
            self.sync_music(cx);
        }
        if drawer == Drawer::TabGroups {
            self.prune_empty_groups();
            if self.tab_groups.selected_tabs.is_empty()
                && let Some(active) = self.sessions.get(self.target)
            {
                self.tab_groups.selected_tabs.insert(active.id.clone());
            }
        }
        cx.notify();
    }

    fn refresh_daily_quote(&mut self, now: chrono::NaiveDateTime) {
        let today = store::quote_day(now);
        self.quote_checked = Instant::now();
        if !self.settings.daily_quote_visible
            || self
                .daily_quote
                .as_ref()
                .is_some_and(|(day, _)| *day == today)
        {
            return;
        }
        match self.quotes.daily_quote(today) {
            Ok(quote) => self.daily_quote = Some((today, quote)),
            Err(error) => {
                self.daily_quote = None;
                self.status = format!("Could not cache daily quote: {error}");
            }
        }
    }

    fn check_org_modified(&mut self) -> bool {
        let Some(path) = &self.settings.org_file else {
            return false;
        };
        let stamp = fs::metadata(path).and_then(|m| m.modified()).ok();
        if stamp != self.tasks.stamp {
            self.reload_org();
            return true;
        }
        false
    }

    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut changed = self.poll_music();
        changed |= self.git_doctor.poll();
        let now = chrono::Local::now().naive_local();
        // The existing 250 ms UI tick notices the 10 AM boundary (or wake from
        // sleep) without a minute-long delay or an extra background scheduler.
        if self.settings.daily_quote_visible
            && (self
                .daily_quote
                .as_ref()
                .is_some_and(|(day, _)| *day != store::quote_day(now))
                || self.quote_checked.elapsed() >= Duration::from_secs(60))
        {
            let before = self.daily_quote.as_ref().map(|(day, _)| *day);
            self.refresh_daily_quote(now);
            changed |= before != self.daily_quote.as_ref().map(|(day, _)| *day);
        }
        let target_id = self.sessions.get(self.target).map(|s| s.id.clone());
        let mut visited_cwds = Vec::new();
        for s in &mut self.sessions {
            match s.bridge.poll() {
                Ok(events) => {
                    changed |= !events.is_empty();
                    for event in events {
                        match event {
                            ShellEvent::Started { command, cwd } => {
                                visited_cwds.push(cwd.clone());
                                s.cwd = cwd;
                                s.running = Some(command);
                            }
                            ShellEvent::Finished {
                                cwd,
                                duration,
                                exit_code,
                                ..
                            } => {
                                s.running = None;
                                visited_cwds.push(cwd.clone());
                                s.cwd = cwd;
                                // Flag background failures until the user returns to that tab.
                                if exit_code == 0 {
                                    s.unseen_failure = None;
                                } else if Some(&s.id) != target_id.as_ref() {
                                    s.unseen_failure = Some(exit_code);
                                }
                                let armed = std::mem::take(&mut s.notify_on_finish);
                                if should_notify(
                                    armed,
                                    self.settings.notify_long_commands,
                                    duration,
                                ) {
                                    let notice = completion_notice(&s.id, duration, exit_code);
                                    self.status = notice.body.to_string();
                                    if !self.isolated {
                                        cx.show_system_notification(notice);
                                    }
                                }
                                s.last = Some(LastCommand {
                                    duration,
                                    exit_code,
                                });
                            }
                            ShellEvent::Ready { cwd } => {
                                visited_cwds.push(cwd.clone());
                                s.cwd = cwd;
                                // Private commands end with Ready, not a Finished event.
                                if s.running.take().is_some()
                                    && std::mem::take(&mut s.notify_on_finish)
                                {
                                    self.status = "Command returned to the prompt; completion status was not recorded.".into();
                                }
                            }
                        }
                    }
                }
                Err(e) => {
                    self.status = format!("Shell integration: {e}");
                    changed = true;
                }
            }
            if !s.exited && !s.terminal.read(cx).is_alive() {
                s.exited = true;
                s.running = None;
                changed = true;
            }
        }
        for cwd in visited_cwds {
            self.record_cwd(&cwd);
        }

        // Remove only after draining shell events; preserve surviving tabs and focus.
        let exited: Vec<_> = self
            .sessions
            .iter()
            .filter(|s| s.exited)
            .map(|s| s.id.clone())
            .collect();
        for id in exited {
            let last = self.sessions.len() == 1;
            self.remove_session(&id, window, cx);
            if last {
                return;
            }
        }

        // Skip filesystem stat syscalls while the Org task sidebar is hidden.
        if self.settings.sidebar {
            changed |= self.check_org_modified();
        }

        // Re-render while terminal scrollback search counts may be updating asynchronously.
        let live = self.drawer == Some(Drawer::Find) && !self.find_query.is_empty();
        if changed || live {
            cx.notify();
        }
    }

    fn start_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tick.is_some() {
            return;
        }
        self.tick = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                if this
                    .update_in(cx, |this, window, cx| this.poll(window, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    pub fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.allow_close
            || self
                .sessions
                .iter()
                .all(|s| !s.terminal.read(cx).is_alive())
        {
            return true;
        }
        if self.confirming {
            return false;
        }
        self.confirming = true;
        let response = window.prompt(
            PromptLevel::Warning,
            "Close shellpresso?",
            Some("Open terminal sessions and their running processes will be closed. Your Org tasks and zsh files stay untouched on disk."),
            &["Cancel", "Close sessions"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let accepted = response.await == Ok(1);
            let _ = this.update_in(cx, |this, window, cx| {
                this.confirming = false;
                if accepted {
                    this.allow_close = true;
                    window.remove_window();
                    cx.quit();
                }
            });
        })
        .detach();
        false
    }

    fn close_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.sessions[self.target].id.clone();
        self.request_close_session(id, window, cx);
    }

    fn request_close_session(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirming || !self.sessions.iter().any(|s| s.id == id) {
            return;
        }
        if self.sessions.len() == 1 {
            if self.request_close(window, cx) {
                window.remove_window();
                cx.quit();
            }
            return;
        }
        // An exited tab (e.g. Neovim after :q) has nothing left to lose.
        if self
            .sessions
            .iter()
            .any(|s| s.id == id && !s.terminal.read(cx).is_alive())
        {
            self.remove_session(&id, window, cx);
            return;
        }
        self.confirming = true;
        let response = window.prompt(
            PromptLevel::Warning,
            "Close this terminal tab?",
            Some("This tab and any processes inside it will be closed. Other tabs stay open."),
            &["Cancel", "Close tab"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let accepted = response.await == Ok(1);
            let _ = this.update_in(cx, |this, window, cx| {
                this.confirming = false;
                if accepted {
                    this.remove_session(&id, window, cx);
                }
            });
        })
        .detach();
    }

    fn remove_session(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.sessions.iter().position(|s| s.id == id) else {
            return;
        };
        if self.sessions.len() == 1 {
            self.allow_close = true;
            window.remove_window();
            cx.quit();
            return;
        }
        let active_id = self.sessions[self.active].id.clone();
        let target_id = self.sessions[self.target].id.clone();
        if target_id == id && matches!(self.drawer, Some(Drawer::Find | Drawer::Rename)) {
            self.close_drawer(window, cx);
        }
        self.sessions.remove(index);
        self.tab_groups.selected_tabs.remove(id);
        self.prune_empty_groups();
        // Vector indices shift on removal; session identity must not.
        let target = self.sessions.iter().position(|s| s.id == target_id);
        self.active = self
            .sessions
            .iter()
            .position(|s| s.id == active_id)
            .or(target)
            .unwrap_or(index.min(self.sessions.len() - 1));
        self.target = target.unwrap_or(self.active);
        self.expand_group_for_session(self.target);
        self.split &= self.sessions.len() > 1;
        self.sync_visibility(window, cx);
        cx.notify();
    }

    fn drawer_has_input(drawer: Drawer) -> bool {
        matches!(
            drawer,
            Drawer::Find | Drawer::Palette | Drawer::Rename | Drawer::Git | Drawer::TabGroups
        )
    }

    fn active_input_mut(&mut self) -> Option<&mut String> {
        match self.drawer? {
            Drawer::Find => Some(&mut self.find_query),
            Drawer::Palette | Drawer::Rename | Drawer::Git | Drawer::TabGroups => {
                Some(&mut self.drawer_input)
            }
            Drawer::Settings | Drawer::Music => None,
        }
    }

    fn drawer_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.key == "escape" {
            self.close_drawer(window, cx);
            cx.stop_propagation();
            return;
        }

        let list_len = match self.drawer {
            Some(Drawer::Palette) => Some(self.palette_entries().len()),
            Some(Drawer::Git) => Some(self.git_items().len()),
            _ => None,
        };
        if let Some(len) = list_len {
            match e.keystroke.key.as_str() {
                key @ ("up" | "down") => {
                    if len > 0 {
                        let current = self.drawer_index.min(len - 1);
                        self.drawer_index = if key == "up" {
                            current.saturating_sub(1)
                        } else {
                            (current + 1).min(len - 1)
                        };
                        self.drawer_scroll.scroll_to_item(self.drawer_index);
                    }
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "enter" => {
                    let index = self.drawer_index.min(len.saturating_sub(1));
                    if self.drawer == Some(Drawer::Palette) {
                        if let Some(entry) = self.palette_entries().into_iter().nth(index) {
                            self.run_palette(entry.action, window, cx);
                        }
                    } else if self.drawer == Some(Drawer::Git) {
                        self.activate_git_item(index, window, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }

        if self.drawer == Some(Drawer::Rename) && e.keystroke.key == "enter" {
            self.rename_current(window, cx);
            cx.stop_propagation();
            return;
        }
        if self.drawer == Some(Drawer::TabGroups) && e.keystroke.key == "enter" {
            self.create_tab_group(window, cx);
            cx.stop_propagation();
            return;
        }
        if self.drawer == Some(Drawer::Find) && e.keystroke.key == "enter" {
            self.navigate_find(e.keystroke.modifiers.shift, cx);
            cx.stop_propagation();
            return;
        }

        let clipboard_text = (e.keystroke.modifiers.platform && e.keystroke.key == "v")
            .then(|| cx.read_from_clipboard().and_then(|c| c.text()))
            .flatten();
        let Some(query) = self.active_input_mut() else {
            return;
        };
        let previous = query.clone();
        if e.keystroke.modifiers.platform && e.keystroke.key == "v" {
            if let Some(text) = &clipboard_text {
                append_query(query, text);
            }
        } else if e.keystroke.modifiers.platform && e.keystroke.key == "a" {
            query.clear();
        } else if e.keystroke.key == "backspace" {
            query.pop();
        } else if !e.keystroke.modifiers.control
            && !e.keystroke.modifiers.platform
            && let Some(text) = &e.keystroke.key_char
        {
            append_query(query, text);
        }
        if *query == previous {
            return;
        }
        cx.stop_propagation();
        if self.drawer == Some(Drawer::Find) {
            self.update_find(cx);
        } else if matches!(self.drawer, Some(Drawer::Palette | Drawer::Git)) {
            self.drawer_index = 0;
            self.drawer_scroll.scroll_to_item(0);
        }
        cx.notify();
    }

    fn control(&self, id: impl Into<ElementId>) -> Stateful<Div> {
        let c = self.settings.colors();
        div()
            .id(id)
            .min_h(px(32.))
            .min_w(px(32.))
            .px(px(9.))
            .py(px(5.))
            .flex()
            .items_center()
            .gap(px(7.))
            .rounded(px(6.))
            .cursor_pointer()
            .text_size(px(12.))
            .text_color(rgb(c.fg))
            .hover(move |s| s.bg(rgb(c.selection)))
            .active(move |s| s.bg(rgb(c.line)))
            .role(Role::Button)
    }

    fn button(&self, id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
        let label = label.into();
        self.control(id).aria_label(label.clone()).child(label)
    }

    fn icon_button(
        &self,
        id: impl Into<ElementId>,
        icon: Icon,
        label: &'static str,
        selected: bool,
    ) -> Stateful<Div> {
        let c = self.settings.colors();
        self.control(id)
            .aria_label(label)
            .flex_shrink_0()
            .when(selected, |d| {
                d.bg(rgb(c.selection)).text_color(rgb(c.accent))
            })
            .child(
                icon.view()
                    .text_color(rgb(if selected { c.accent } else { c.fg })),
            )
            .when(!label.is_empty(), |d| d.child(label))
    }

    fn toolbar_icon_button(
        &self,
        id: impl Into<ElementId>,
        icon: Icon,
        label: &'static str,
        selected: bool,
    ) -> Stateful<Div> {
        self.icon_button(id, icon, label, selected)
            .min_h(px(28.))
            .py(px(3.))
            .px(px(7.))
    }

    fn drawer(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = self.settings.colors();
        let drawer = self.drawer.expect("drawer rendered only when open");
        let title = match drawer {
            Drawer::Find => "Find in terminal",
            Drawer::Settings => "Settings",
            Drawer::Palette => "Commands · ↑ ↓ Enter",
            Drawer::Rename => "Rename this tab",
            Drawer::Music => "Spotify",
            Drawer::Git => "Git & Projects",
            Drawer::TabGroups => "Tab groups & reorder",
        };
        let mut body = div()
            .id("drawer-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_4()
            .pb_4()
            .flex()
            .flex_col()
            .gap_2();
        body = match drawer {
            Drawer::Palette => self.palette_panel(body, cx),
            Drawer::Rename => body
                .child("Type a short tab name, then press Enter. Leave it empty to use the folder name.")
                .child(div().text_color(rgb(c.muted)).text_size(px(11.)).child("Cmd+A clears the field. Escape cancels. Names last for this session."))
                .child(self.button("rename-save", "Save name").on_click(cx.listener(|this, _, w, cx| this.rename_current(w, cx)))),
            Drawer::Music => body.child(self.music_panel(cx)),
            Drawer::Git => body.track_scroll(&self.drawer_scroll).child(self.git_panel(cx)),
            Drawer::TabGroups => body.child(self.tab_groups_panel(cx)),
            Drawer::Find => self.find_panel(body, cx),
            Drawer::Settings => self.settings_panel(body, cx),
        };
        let mut panel = div()
            .w(px(330.))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(rgb(c.panel))
            .border_l_1()
            .border_color(rgb(c.line))
            .track_focus(&self.drawer_focus)
            .on_key_down(cx.listener(Self::drawer_key))
            .child(
                div()
                    .px_4()
                    .py_3()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(title)
                    .child(
                        self.icon_button("close-drawer", Icon::Close, "", false)
                            .aria_label("Close panel (Escape)")
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.close_drawer(w, cx);
                            })),
                    ),
            );
        if Self::drawer_has_input(drawer) {
            let query = if drawer == Drawer::Find {
                &self.find_query
            } else {
                &self.drawer_input
            };
            panel = panel.child(
                div()
                    .id("search")
                    .mx_4()
                    .mb_3()
                    .px_2()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(c.accent))
                    .text_color(rgb(if query.is_empty() { c.muted } else { c.fg }))
                    .child(if query.is_empty() {
                        match drawer {
                            Drawer::Find => "Find in terminal output…",
                            Drawer::Rename => "Tab name…",
                            Drawer::Palette => "Filter commands or open tabs…",
                            Drawer::Git => "Filter changed files or projects…",
                            Drawer::TabGroups => "New group name (e.g. Backend)…",
                            Drawer::Settings | Drawer::Music => "",
                        }
                        .to_string()
                    } else {
                        query.clone()
                    })
                    .on_click(cx.listener(|this, _, w, cx| this.drawer_focus.focus(w, cx))),
            );
        }
        if drawer == Drawer::Palette && !self.status.is_empty() {
            panel = panel.child(
                div()
                    .mx_4()
                    .mb_3()
                    .text_size(px(11.))
                    .text_color(rgb(c.muted))
                    .child(self.status.clone()),
            );
        }
        panel.child(body).into_any_element()
    }

    fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tasks.menu.is_some() {
            self.close_task_menu(window, cx);
        }
        self.settings.sidebar = !self.settings.sidebar;
        if self.settings.sidebar {
            self.check_org_modified();
        }
        self.save_settings();
        cx.notify();
    }

    fn adjust_font(&mut self, delta: f32, cx: &mut Context<Self>) {
        self.settings.font_size = (self.settings.font_size + delta).clamp(
            *settings::FONT_SIZE_RANGE.start(),
            *settings::FONT_SIZE_RANGE.end(),
        );
        self.status = format!("Zoom: {} pt", self.settings.font_size);
        self.apply_settings(cx);
    }

    fn reset_font(&mut self, cx: &mut Context<Self>) {
        self.settings.font_size = settings::DEFAULT_FONT_SIZE;
        self.status = format!("Zoom reset to {} pt.", self.settings.font_size);
        self.apply_settings(cx);
    }

    fn new_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(e) = self.add_session(None, window, cx) {
            self.status = e.to_string();
            cx.notify();
        }
    }

    fn rename_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sessions[self.target].label = self.drawer_input.trim().chars().take(64).collect();
        self.close_drawer(window, cx);
        self.status = "Tab name updated.".into();
        cx.notify();
    }

    fn toggle_long_command_notifications(&mut self, cx: &mut Context<Self>) {
        self.settings.notify_long_commands = !self.settings.notify_long_commands;
        self.status = if self.settings.notify_long_commands {
            "Notifications on for commands that take 10s or more, in every tab. macOS notification permission may be required."
        } else {
            "Long-command notifications off."
        }
        .into();
        self.save_settings();
        cx.notify();
    }

    fn toggle_completion(&mut self, cx: &mut Context<Self>) {
        let session = &mut self.sessions[self.target];
        session.notify_on_finish = !session.notify_on_finish;
        self.status = if session.notify_on_finish {
            "Will notify once when this tab's current or next command finishes. macOS notification permission may be required."
        } else {
            "Completion notification cancelled."
        }
        .into();
        cx.notify();
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.start_tick(window, cx);
        if let Some(index) = self
            .sessions
            .iter()
            .position(|s| s.terminal.read(cx).is_focused(window))
        {
            self.set_target(index, cx);
        }
        let c = self.settings.colors();
        let (tabs, visible_tabs) = self.render_tab_strip(cx);

        let compact = f32::from(window.viewport_size().width) < 1100.;
        let music_width = if compact { 224. } else { 256. };
        let icon_only = compact || self.settings.music_visible;
        // Equal-width wings keep the quote at the WINDOW center, not merely
        // centered in whatever space happens to remain after the tabs.
        let right_reserve = if self.settings.music_visible {
            music_width + 4.
        } else {
            0.
        } + if icon_only { 40. } else { 104. }
            + if self.sessions[self.target].notify_on_finish {
                36.
            } else {
                0.
            }
            + 20.;
        let wing_reserve =
            (160. + visible_tabs as f32 * 234. + self.tab_groups.groups.len() as f32 * 110.)
                .max(right_reserve);
        let quote_width = (f32::from(window.viewport_size().width) - 2. * wing_reserve).min(460.);
        let show_quote =
            self.settings.daily_quote_visible && self.daily_quote.is_some() && quote_width >= 260.;

        let left_controls = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                self.toolbar_icon_button("sidebar", Icon::Sidebar, "Tasks", self.settings.sidebar)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_sidebar(window, cx))),
            )
            .child(div().w(px(1.)).h(px(20.)).mx(px(4.)).bg(rgb(c.line)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(tabs)
                    .child(
                        self.toolbar_icon_button("new", Icon::Plus, "", false)
                            .aria_label("New terminal session (Command T)")
                            .on_click(cx.listener(|this, _, w, cx| this.new_session(w, cx))),
                    ),
            );

        let right_controls = div()
            .when(show_quote, |wing| wing.flex_1().min_w_0())
            .when(!show_quote, |wing| wing.flex_shrink_0())
            .flex()
            .items_center()
            .justify_end()
            .gap(px(4.))
            .when(self.sessions[self.target].notify_on_finish, |d| {
                d.child(
                    self.toolbar_icon_button("completion-armed", Icon::Bell, "", true)
                        .aria_label("Cancel completion notification")
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_completion(cx))),
                )
            })
            .when(self.settings.music_visible, |d| {
                d.child(self.music_bar(music_width, cx))
            })
            .child(
                self.toolbar_icon_button(
                    "settings",
                    Icon::Settings,
                    if icon_only { "" } else { "Settings" },
                    self.drawer == Some(Drawer::Settings),
                )
                .aria_label("Settings and command palette (Command comma)")
                .aria_description(self.status.clone())
                .relative()
                .when(!self.status.is_empty(), |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(3.))
                            .right(px(3.))
                            .size(px(4.))
                            .rounded_full()
                            .bg(rgb(c.accent)),
                    )
                })
                .on_click(cx.listener(|this, _, w, cx| this.open_drawer(Drawer::Settings, w, cx))),
            );

        let toolbar = div()
            .id("workspace-toolbar")
            .h(px(40.))
            .flex_shrink_0()
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(4.))
            .border_b_1()
            .border_color(rgb(c.line))
            .child(left_controls)
            .when(show_quote, |bar| {
                let quote = &self.daily_quote.as_ref().unwrap().1;
                bar.child(
                    div()
                        .id("daily-quote")
                        .w(px(quote_width))
                        .flex_shrink_0()
                        .px(px(10.))
                        .py(px(4.))
                        .rounded(px(5.))
                        .bg(rgba((c.accent << 8) | 0x10))
                        .truncate()
                        .text_center()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(c.accent))
                        .aria_label(format!("Daily quote: {quote}"))
                        .child(format!("“{quote}”")),
                )
            })
            .child(right_controls);

        let mut terminals = div().flex_1().min_w_0().h_full().flex();
        if let Some(s) = self.sessions.get(self.active) {
            terminals =
                terminals.child(div().flex_1().min_w_0().h_full().child(s.terminal.clone()));
            if let Some(partner) = self.split_partner() {
                terminals = terminals
                    .child(div().w(px(1.)).h_full().bg(rgb(c.accent)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(self.sessions[partner].terminal.clone()),
                    );
            }
        }

        let mut center = div().flex_1().min_h_0().flex();
        if self.settings.sidebar {
            center = center.child(self.sidebar(cx));
        }
        center = center.child(terminals);
        if self.drawer.is_some() {
            center = center.child(self.drawer(cx));
        }

        div()
            .size_full()
            .flex()
            .flex_col()
            .font_family(".AppleSystemUIFont")
            .text_size(px(12.))
            .text_color(rgb(c.fg))
            .bg(rgb(c.bg))
            .on_action(
                cx.listener(|this, _: &ShowPalette, w, cx| {
                    this.open_drawer(Drawer::Palette, w, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &ShowGit, w, cx| this.open_drawer(Drawer::Git, w, cx)))
            .on_action(
                cx.listener(|this, _: &ShowTabGroups, w, cx| this.open_tab_groups_for(None, w, cx)),
            )
            .on_action(cx.listener(|this, _: &MoveTabLeft, w, cx| this.move_current_tab(-1, w, cx)))
            .on_action(cx.listener(|this, _: &MoveTabRight, w, cx| this.move_current_tab(1, w, cx)))
            .on_action(
                cx.listener(|this, _: &RenameSession, w, cx| {
                    this.open_drawer(Drawer::Rename, w, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &ShowMusic, w, cx| this.open_drawer(Drawer::Music, w, cx)),
            )
            .on_action(cx.listener(|this, _: &NotifyCompletion, _, cx| this.toggle_completion(cx)))
            .on_action(
                cx.listener(|this, _: &ToggleSidebar, window, cx| this.toggle_sidebar(window, cx)),
            )
            .on_action(cx.listener(|this, _: &FindOutput, w, cx| this.open_find(w, cx)))
            .on_action(cx.listener(|this, _: &ShowSettings, w, cx| {
                this.open_drawer(Drawer::Settings, w, cx)
            }))
            .on_action(cx.listener(|this, _: &NewSession, w, cx| this.new_session(w, cx)))
            .on_action(cx.listener(|this, _: &CloseSession, w, cx| this.close_session(w, cx)))
            .on_action(cx.listener(|this, _: &Split, w, cx| {
                let focused = this.target;
                this.active = focused;
                this.split = !this.split;
                if this.split
                    && this.sessions.len() < 2
                    && let Err(e) = this.add_session(None, w, cx)
                {
                    this.status = e.to_string();
                    this.split = false;
                }
                // A newly-created split belongs to the right of the old pane;
                // collapsing a split keeps whichever pane the user was editing.
                this.active = focused;
                this.sync_visibility(w, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &NextSession, w, cx| {
                this.select_session((this.target + 1) % this.sessions.len(), w, cx);
            }))
            .on_action(cx.listener(|this, _: &PreviousSession, w, cx| {
                this.select_session(
                    (this.target + this.sessions.len() - 1) % this.sessions.len(),
                    w,
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &SelectTab1, w, cx| this.select_session(0, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab2, w, cx| this.select_session(1, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab3, w, cx| this.select_session(2, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab4, w, cx| this.select_session(3, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab5, w, cx| this.select_session(4, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab6, w, cx| this.select_session(5, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab7, w, cx| this.select_session(6, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab8, w, cx| this.select_session(7, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab9, w, cx| {
                this.select_session(this.sessions.len().saturating_sub(1), w, cx)
            }))
            .on_action(cx.listener(|this, _: &LargerFont, _, cx| this.adjust_font(1., cx)))
            .on_action(cx.listener(|this, _: &SmallerFont, _, cx| this.adjust_font(-1., cx)))
            .on_action(cx.listener(|this, _: &ResetFont, _, cx| this.reset_font(cx)))
            .on_action(cx.listener(|this, _: &Quit, w, cx| {
                if this.request_close(w, cx) {
                    w.remove_window();
                    cx.quit();
                }
            }))
            .child(toolbar)
            .child(center)
    }
}

pub(super) fn section_label(text: &'static str, color: u32) -> Div {
    div()
        .mt_1()
        .text_size(px(10.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(color))
        .child(text)
}

pub(super) fn session_name(cwd: &str, label: &str, command: Option<&str>) -> String {
    if let Some(command) = command {
        let program = command
            .split_whitespace()
            .next()
            .unwrap_or("Command")
            .trim_matches(['\'', '"']);
        // Assignment values may be secrets, not an executable name.
        if program.contains('=') {
            return "Command".into();
        }
        return std::path::Path::new(program)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| program.to_string());
    }
    if !label.is_empty() {
        return label.to_string();
    }
    std::path::Path::new(cwd)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| if cwd == "/" { "/".into() } else { "zsh".into() })
}

/// Commands at least this long notify when the global option is on.
const LONG_COMMAND_SECS: f64 = 10.0;

/// A one-shot request always notifies; the global option only for long commands.
fn should_notify(armed: bool, long_commands: bool, duration: f64) -> bool {
    armed || (long_commands && duration >= LONG_COMMAND_SECS)
}

fn completion_notice(id: &str, duration: f64, exit_code: i32) -> SystemNotification {
    SystemNotification {
        tag: format!("command-{id}").into(),
        title: if exit_code == 0 {
            "Command finished"
        } else {
            "Command failed"
        }
        .into(),
        body: format!(
            "Completed in {} · exit {exit_code}. Return to shellpresso to inspect the result.",
            store::duration(duration)
        )
        .into(),
        actions: vec![],
    }
}

fn append_query(query: &mut String, text: &str) {
    for ch in text.chars().filter(|ch| !ch.is_control()) {
        if query.len() + ch.len_utf8() > 1024 {
            break;
        }
        query.push(ch);
    }
}

pub(super) fn compact_path(path: &str) -> String {
    if let Ok(home) = std::env::var("HOME") {
        if path == home {
            return "~".into();
        }
        if let Some(rest) = path.strip_prefix(&format!("{home}/")) {
            return format!("~/{rest}");
        }
    }
    path.into()
}

pub fn run() -> Result<()> {
    // Validate storage before entering the event loop: report errors rather than silently reset data.
    Settings::load().context("Loading shellpresso settings")?;
    gpui_platform::application().run(|cx: &mut App| {
        cx.bind_keys([
            KeyBinding::new("cmd-k", ShowPalette, None),
            KeyBinding::new("cmd-p", ShowGit, None),
            KeyBinding::new("cmd-shift-g", ShowTabGroups, None),
            KeyBinding::new("ctrl-cmd-left", MoveTabLeft, None),
            KeyBinding::new("ctrl-cmd-right", MoveTabRight, None),
            KeyBinding::new("cmd-shift-r", RenameSession, None),
            KeyBinding::new("cmd-shift-m", ShowMusic, None),
            KeyBinding::new("cmd-b", ToggleSidebar, None),
            KeyBinding::new("cmd-f", FindOutput, None),
            KeyBinding::new("cmd-,", ShowSettings, None),
            KeyBinding::new("cmd-t", NewSession, None),
            KeyBinding::new("cmd-w", CloseSession, None),
            KeyBinding::new("cmd-d", Split, None),
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-shift-]", NextSession, None),
            KeyBinding::new("cmd-shift-[", PreviousSession, None),
            KeyBinding::new("cmd-1", SelectTab1, None),
            KeyBinding::new("cmd-2", SelectTab2, None),
            KeyBinding::new("cmd-3", SelectTab3, None),
            KeyBinding::new("cmd-4", SelectTab4, None),
            KeyBinding::new("cmd-5", SelectTab5, None),
            KeyBinding::new("cmd-6", SelectTab6, None),
            KeyBinding::new("cmd-7", SelectTab7, None),
            KeyBinding::new("cmd-8", SelectTab8, None),
            KeyBinding::new("cmd-9", SelectTab9, None),
            KeyBinding::new("cmd-=", LargerFont, None),
            KeyBinding::new("cmd-+", LargerFont, None),
            KeyBinding::new("cmd-shift-=", LargerFont, None),
            KeyBinding::new("cmd--", SmallerFont, None),
            KeyBinding::new("cmd-_", SmallerFont, None),
            KeyBinding::new("cmd-0", ResetFont, None),
        ]);
        cx.set_menus(vec![
            Menu {
                disabled: false,
                name: "shellpresso".into(),
                items: vec![
                    MenuItem::action("Settings…", ShowSettings),
                    MenuItem::separator(),
                    MenuItem::action("Quit shellpresso", Quit),
                ],
            },
            Menu {
                disabled: false,
                name: "Session".into(),
                items: vec![
                    MenuItem::action("New session", NewSession),
                    MenuItem::action("Rename tab…", RenameSession),
                    MenuItem::action("Tab groups & reorder…", ShowTabGroups),
                    MenuItem::action("Move tab left", MoveTabLeft),
                    MenuItem::action("Move tab right", MoveTabRight),
                    MenuItem::action("Notify when command finishes", NotifyCompletion),
                    MenuItem::action("Split terminal", Split),
                    MenuItem::action("Next session", NextSession),
                    MenuItem::action("Previous session", PreviousSession),
                    MenuItem::action("Close session", CloseSession),
                ],
            },
            Menu {
                disabled: false,
                name: "View".into(),
                items: vec![
                    MenuItem::action("Command palette…", ShowPalette),
                    MenuItem::action("Git & Projects…", ShowGit),
                    MenuItem::action("Find in terminal", FindOutput),
                    MenuItem::action("Spotify…", ShowMusic),
                    MenuItem::action("Toggle tasks", ToggleSidebar),
                    MenuItem::action("Zoom in", LargerFont),
                    MenuItem::action("Zoom out", SmallerFont),
                    MenuItem::action("Actual size", ResetFont),
                ],
            },
        ]);
        let is_smoke =
            cfg!(feature = "smoke-test") && std::env::args_os().any(|a| a == "--smoke-test");
        let bounds = Bounds::centered(None, size(px(1240.), px(780.)), cx);
        let result = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                focus: !is_smoke,
                titlebar: Some(TitlebarOptions {
                    title: Some("shellpresso".into()),
                    ..Default::default()
                }),
                window_min_size: Some(size(px(900.), px(500.))),
                ..Default::default()
            },
            |window, cx| {
                cx.new(|cx| match Workspace::new(window, cx) {
                    Ok(view) => view,
                    Err(e) => crate::fatal(&format!("{e:#}")),
                })
            },
        );
        match result {
            Ok(handle) => {
                let _ = handle.update(cx, |view, window, cx| {
                    let entity = cx.entity().downgrade();
                    window.on_window_should_close(cx, move |window, cx| {
                        entity
                            .update(cx, |view, cx| view.request_close(window, cx))
                            .unwrap_or(true)
                    });
                    view.focus_terminal(window, cx);
                    #[cfg(feature = "smoke-test")]
                    if is_smoke {
                        let entity = cx.entity();
                        smoke::start_smoke(&entity, window, cx);
                    }
                });
                if !is_smoke {
                    cx.activate(true);
                }
            }
            Err(e) => crate::fatal(&format!("Cannot open window: {e:#}")),
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{append_query, completion_notice, session_name, should_notify};

    #[test]
    fn long_command_notifications_are_global_but_skip_short_commands() {
        // One-shot requests notify regardless of duration or the global option.
        assert!(should_notify(true, false, 0.2));
        // The persistent option covers every tab, but only long commands.
        assert!(should_notify(false, true, 10.0));
        assert!(should_notify(false, true, 15.3));
        assert!(!should_notify(false, true, 9.99));
        assert!(!should_notify(false, false, 60.0));
    }

    #[test]
    fn private_completion_feedback_excludes_session_id() {
        let notice = completion_notice("session-id", 2.5, 1);
        assert_eq!(notice.title.as_ref(), "Command failed");
        assert!(notice.body.contains("exit 1"));
        assert!(!notice.body.contains("session-id"));
    }

    #[test]
    fn tab_titles_follow_directory_and_foreground_command() {
        assert_eq!(
            session_name("/Users/example/codewithshell", "", None),
            "codewithshell"
        );
        assert_eq!(session_name("/Users/example/office", "", None), "office");
        assert_eq!(session_name("/", "", None), "/");
        assert_eq!(
            session_name("/tmp", "", Some("faltoochat --private-argument")),
            "faltoochat"
        );
        assert_eq!(
            session_name("/tmp", "", Some("/opt/homebrew/bin/nvim file.rs")),
            "nvim"
        );
        assert_eq!(
            session_name("/tmp", "", Some("API_TOKEN=private-value cargo run")),
            "Command"
        );
        assert_eq!(session_name("/tmp", "Custom", Some("cargo test")), "cargo");
        assert_eq!(session_name("/tmp", "Custom", None), "Custom");
    }

    #[test]
    fn query_paste_is_single_line_bounded_and_utf8_safe() {
        let mut query = "a".repeat(1021);
        append_query(&mut query, "\n\técafé");
        assert_eq!(query.len(), 1024);
        assert!(query.ends_with("éc"));
        append_query(&mut query, &"x".repeat(4096));
        assert_eq!(query.len(), 1024);
    }
}
