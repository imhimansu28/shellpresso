use crate::{
    icons::Icon,
    org,
    settings::{self, Settings, THEMES},
    shell::{SessionBridge, ShellEvent},
    spotify::{self, Command as MusicCommand, Event as MusicEvent},
    store::{self, History, HistoryEntry},
    terminal::Terminal,
};
mod smoke;

use anyhow::{Context as _, Result};
use gpui::{prelude::*, *};
use gpui_libghostty::TerminalOptions;
use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

actions!(
    shellpresso,
    [
        ToggleSidebar,
        ShowHistory,
        ShowAliases,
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
        ShowPalette,
        RenameSession,
        NotifyCompletion,
        ShowMusic
    ]
);
#[derive(Clone, Copy, PartialEq)]
enum Drawer {
    Search,
    Settings,
    Palette,
    Rename,
    Music,
}
#[derive(Clone, Copy)]
enum TaskFileAction {
    New,
    Open,
    Reveal,
    Refresh,
}
impl TaskFileAction {
    const ITEMS: [(Self, &'static str, Icon); 4] = [
        (Self::New, "New file…", Icon::Plus),
        (Self::Open, "Open existing file…", Icon::Folder),
        (Self::Reveal, "Show in Finder", Icon::Folder),
        (Self::Refresh, "Refresh tasks", Icon::Refresh),
    ];

    fn enabled(self, has_file: bool) -> bool {
        has_file || matches!(self, Self::New | Self::Open)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsGroup {
    Appearance,
    Font,
    Shell,
    Workflow,
    Privacy,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SearchFilter {
    All,
    Aliases,
    History,
    Output,
}
impl SearchFilter {
    fn includes_output(self) -> bool {
        matches!(self, Self::All | Self::Output)
    }
}
struct SearchEntry {
    label: String,
    detail: String,
    source: SearchFilter,
    insert: String,
}
#[derive(Clone)]
enum PaletteAction {
    Open(Drawer),
    Search(SearchFilter),
    NewTab,
    CloseTab,
    Split,
    Tasks,
    Notify,
    Switch(String),
    Insert(String),
}
#[derive(Clone)]
struct PaletteEntry {
    label: String,
    detail: String,
    action: PaletteAction,
}
struct Session {
    id: String,
    terminal: Entity<Terminal>,
    bridge: SessionBridge,
    cwd: String,
    running: Option<(String, Instant)>,
    last: Option<HistoryEntry>,
    aliases: Vec<(String, String)>,
    /// Set when a prompt has republished the shell's alias snapshot.
    aliases_stale: bool,
    exited: bool,
    label: String,
    editor_file: Option<PathBuf>,
    notify_on_finish: bool,
}
pub struct Workspace {
    settings: Settings,
    history: History,
    daily_quote: Option<(chrono::NaiveDate, String)>,
    quote_checked: Instant,
    sessions: Vec<Session>,
    active: usize,
    target: usize,
    split: bool,
    tabs_scroll: ScrollHandle,
    drawer: Option<Drawer>,
    query: String,
    search_filter: SearchFilter,
    /// Why the last Search insertion was refused; shown in the open panel.
    search_notice: Option<String>,
    drawer_focus: FocusHandle,
    history_rows: Vec<HistoryEntry>,
    org: Option<org::OrgDocument>,
    org_stamp: Option<SystemTime>,
    org_error: Option<String>,
    task_menu: Option<usize>,
    task_menu_focus: FocusHandle,
    collapsed: HashSet<usize>,
    status: String,
    config: tempfile::NamedTempFile,
    watermark: tempfile::NamedTempFile,
    serial: u64,
    tick: Option<Task<()>>,
    allow_close: bool,
    confirming: bool,
    clear_armed: bool,
    settings_group: Option<SettingsGroup>,
    palette_index: usize,
    palette_scroll: ScrollHandle,
    spotify: spotify::Spotify,
    music_connected: bool,
    music_busy: bool,
    // Keep explicit opt-out authoritative while queued work finishes or cleanup fails.
    music_disconnect_pending: bool,
    music_status: String,
    music_error: bool,
    playback: Option<spotify::Playback>,
    music_polled: Instant,
    music_retry: Option<(Instant, Duration)>,
    isolated: bool,
}
impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Result<Self> {
        let settings = Settings::load()?;
        let history = History::open(&settings::data_dir()?.join("history.sqlite3"))?;
        let config = tempfile::NamedTempFile::new()?;
        let mut watermark = tempfile::Builder::new()
            .prefix("shellpresso-watermark-")
            .suffix(".png")
            .tempfile()?;
        watermark.write_all(include_bytes!("../assets/terminal-watermark.png"))?;
        watermark.flush()?;
        let isolated = std::env::args_os().any(|a| a == "--smoke-test");
        let mut this = Self {
            settings,
            history,
            daily_quote: None,
            quote_checked: Instant::now(),
            sessions: vec![],
            active: 0,
            target: 0,
            split: false,
            tabs_scroll: ScrollHandle::new(),
            drawer: None,
            query: String::new(),
            search_filter: SearchFilter::All,
            search_notice: None,
            drawer_focus: cx.focus_handle(),
            history_rows: vec![],
            org: None,
            org_stamp: None,
            org_error: None,
            task_menu: None,
            task_menu_focus: cx.focus_handle(),
            collapsed: HashSet::new(),
            status: String::new(),
            config,
            watermark,
            serial: 0,
            tick: None,
            allow_close: false,
            confirming: false,
            clear_armed: false,
            settings_group: None,
            palette_index: 0,
            palette_scroll: ScrollHandle::new(),
            spotify: spotify::Spotify::new(isolated),
            music_connected: false,
            music_busy: false,
            music_disconnect_pending: false,
            music_status: "Connect your Spotify Premium account.".into(),
            music_error: false,
            playback: None,
            music_polled: Instant::now(),
            music_retry: None,
            isolated,
        };
        cx.on_blur(&this.task_menu_focus, window, |this, _, cx| {
            if this.task_menu.take().is_some() {
                cx.notify();
            }
        })
        .detach();
        this.refresh_daily_quote(chrono::Local::now().naive_local());
        this.write_config()?;
        this.reload_org();
        this.add_session(None, window, cx)?;
        if this.settings.spotify_enabled && !isolated {
            this.music_request(
                MusicCommand::Restore {
                    client_id: this.settings.spotify_client_id.clone(),
                },
                cx,
            );
        }
        Ok(this)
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
        if self.sessions.len() >= 8 {
            anyhow::bail!("Eight sessions are already open. Close an unused session first.");
        }
        let bridge =
            SessionBridge::new(self.settings.coffee_prompt, self.settings.fuzzy_completion)?;
        let cwd = self
            .sessions
            .get(self.target)
            .map(|s| PathBuf::from(&s.cwd))
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()));
        let cwd = editor_file
            .as_ref()
            .and_then(|path| path.parent())
            .map(PathBuf::from)
            .unwrap_or(cwd);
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
        self.sessions.push(Session {
            id: format!(
                "{}-{}-{}",
                std::process::id(),
                chrono::Utc::now().timestamp_millis(),
                self.serial
            ),
            terminal,
            bridge,
            cwd: cwd.display().to_string(),
            running: None,
            last: None,
            aliases: vec![],
            aliases_stale: false,
            exited: false,
            label: editor_file
                .as_ref()
                .map(|path| {
                    format!(
                        "Tasks · {}",
                        path.file_name().unwrap_or_default().to_string_lossy()
                    )
                })
                .unwrap_or_default(),
            editor_file,
            notify_on_finish: false,
        });
        self.select_session(self.sessions.len() - 1, window, cx);
        Ok(())
    }
    fn select_session(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.drawer == Some(Drawer::Rename) {
            self.close_drawer(window, cx);
        }
        self.active = index;
        self.set_target(index, cx);
        self.sync_visibility(window, cx);
        cx.notify();
    }
    fn session_visible(&self, index: usize) -> bool {
        index == self.active
            || (self.split
                && self.sessions.len() > 1
                && index == (self.active + 1) % self.sessions.len())
    }
    fn sync_visibility(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.task_menu = None;
        if !self.session_visible(self.target) {
            self.set_target(self.active, cx);
        }
        self.tabs_scroll.scroll_to_item(self.target);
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
        if self.target == index {
            return;
        }
        if self.drawer == Some(Drawer::Search) {
            self.search_notice = None;
            if let Some(session) = self.sessions.get(self.target) {
                session.terminal.update(cx, |t, _| t.action("end_search"));
            }
            self.palette_index = 0;
            self.palette_scroll.scroll_to_item(0);
            if self.search_filter.includes_output() && !self.query.is_empty() {
                self.sessions[index]
                    .terminal
                    .update(cx, |t, _| t.action(&format!("search:{}", self.query)));
            }
        }
        self.target = index;
        self.tabs_scroll.scroll_to_item(index);
    }
    fn close_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.drawer == Some(Drawer::Search) {
            self.sessions[self.target]
                .terminal
                .update(cx, |t, _| t.action("end_search"));
        }
        self.drawer = None;
        self.query.clear();
        self.search_notice = None;
        self.clear_armed = false;
        self.focus_terminal(window, cx);
        cx.notify();
    }
    fn focus_terminal(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = self.sessions.get(self.target) {
            s.terminal.update(cx, |t, cx| t.focus(window, cx));
        }
    }
    fn open_drawer(&mut self, drawer: Drawer, window: &mut Window, cx: &mut Context<Self>) {
        self.task_menu = None;
        if self.drawer == Some(drawer) {
            self.close_drawer(window, cx);
            return;
        }
        if self.drawer == Some(Drawer::Search) {
            self.sessions[self.target]
                .terminal
                .update(cx, |t, _| t.action("end_search"));
        }
        if let Some(index) = self
            .sessions
            .iter()
            .position(|s| s.terminal.read(cx).is_focused(window))
        {
            self.target = index;
        }
        self.drawer = Some(drawer);
        self.query = match drawer {
            Drawer::Rename => self.sessions[self.target].label.clone(),
            Drawer::Music => self.settings.spotify_client_id.clone(),
            _ => String::new(),
        };
        self.palette_index = 0;
        self.palette_scroll.scroll_to_item(0);
        self.clear_armed = false;
        self.search_notice = None;
        self.drawer_focus.focus(window, cx);
        if drawer == Drawer::Palette {
            self.refresh_history();
        }
        cx.notify();
    }
    fn open_search(&mut self, filter: SearchFilter, window: &mut Window, cx: &mut Context<Self>) {
        if self.drawer != Some(Drawer::Search) {
            self.open_drawer(Drawer::Search, window, cx);
        }
        // Changing source never discards the query or toggles the panel closed.
        self.search_filter = filter;
        self.update_search(cx);
        self.drawer_focus.focus(window, cx);
        cx.notify();
    }
    fn update_search(&mut self, cx: &mut Context<Self>) {
        self.search_notice = None;
        self.palette_index = 0;
        self.palette_scroll.scroll_to_item(0);
        self.refresh_history();
        let action = if self.search_filter.includes_output() && !self.query.is_empty() {
            format!("search:{}", self.query)
        } else {
            "end_search".into()
        };
        self.sessions[self.target]
            .terminal
            .update(cx, |t, _| t.action(&action));
    }
    fn search_entries(&self) -> Vec<SearchEntry> {
        search_entries(
            self.search_filter,
            &self.query,
            &self.sessions[self.target].aliases,
            &self.history_rows,
        )
    }
    fn refresh_history(&mut self) {
        match self.history.recent(&self.query) {
            Ok(rows) => self.history_rows = rows,
            Err(e) => {
                self.history_rows.clear();
                self.status = format!("History: {e}");
                if self.drawer == Some(Drawer::Search) {
                    self.search_notice = Some(self.status.clone());
                }
            }
        }
    }
    /// Inserts without executing. On refusal the open panel stays open and
    /// explains why, instead of only flagging the Settings status dot.
    fn insert(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = self.sessions.get(self.target) {
            let result = if s.editor_file.is_some() {
                Err(
                    "This tab is a task editor. Copy the text and paste it in Neovim instead."
                        .into(),
                )
            } else if s.running.is_some() {
                Err("A command is running. Copy this text or wait for the shell prompt.".into())
            } else {
                s.terminal.update(cx, |t, _| t.insert_text(text))
            };
            match result {
                Ok(()) => {
                    self.close_drawer(window, cx);
                    self.status = "Inserted without executing. Review, then press Enter.".into();
                }
                Err(e) => {
                    self.search_notice = Some(e.clone());
                    self.status = e;
                }
            }
        }
        cx.notify();
    }
    fn reload_org(&mut self) {
        self.org_error = None;
        if let Some(path) = &self.settings.org_file {
            self.org_stamp = fs::metadata(path).and_then(|m| m.modified()).ok();
            match org::load(path) {
                Ok(doc) => {
                    if self.org.as_ref().is_some_and(|old| {
                        !old.tasks
                            .iter()
                            .map(|t| (t.line, t.level, &t.title))
                            .eq(doc.tasks.iter().map(|t| (t.line, t.level, &t.title)))
                    }) {
                        // Collapse keys are line numbers. Don't apply old keys to
                        // unrelated headings after an external outline edit.
                        self.collapsed.clear();
                    }
                    self.org = Some(doc);
                }
                Err(e) => {
                    self.org = None;
                    self.org_error = Some(e.to_string());
                }
            }
        } else {
            self.org = None;
            self.org_stamp = None;
            self.collapsed.clear();
        }
    }
    fn edit_tasks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let result = (|| -> Result<()> {
            let path = self
                .settings
                .org_file
                .as_ref()
                .context("Choose an Org file first.")?
                .canonicalize()
                .context("Cannot find the selected Org file")?;
            anyhow::ensure!(
                path.is_file(),
                "The selected task file is not a regular file."
            );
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
        })();
        match result {
            Ok(()) => {
                self.reload_org();
                self.status = "Edit tasks in Neovim. Save with :w to refresh the sidebar; :q exits the editor.".into();
            }
            Err(error) => {
                let message = format!("Cannot edit tasks: {error:#}");
                self.org_error = Some(message.clone());
                self.status = message;
            }
        }
        cx.notify();
    }

    fn choose_org(&mut self, cx: &mut Context<Self>) {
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
                    this.org_error = Some(this.status.clone());
                    cx.notify();
                });
            }
            _ => {}
        })
        .detach();
    }
    fn select_org(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.settings.org_file = Some(path);
        self.collapsed.clear();
        self.reload_org();
        self.save_settings();
        cx.notify();
    }
    fn new_org(&mut self, cx: &mut Context<Self>) {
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
                    this.org_error = Some(this.status.clone());
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn close_task_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.task_menu = None;
        if self.drawer.is_some() {
            self.drawer_focus.focus(window, cx);
        } else {
            self.focus_terminal(window, cx);
        }
        cx.notify();
    }
    fn task_file_action(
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
                        self.org_error =
                            Some("The task file no longer exists at its selected path.".into());
                    }
                }
            }
            TaskFileAction::Refresh => self.reload_org(),
        }
        cx.notify();
    }
    fn task_menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.task_menu else {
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
                self.task_menu = Some(next);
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
            .track_focus(&self.task_menu_focus)
            .on_key_down(cx.listener(Self::task_menu_key))
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                this.close_task_menu(window, cx);
                cx.stop_propagation();
            }));
        for (index, (action, label, icon)) in TaskFileAction::ITEMS.into_iter().enumerate() {
            let enabled = action.enabled(self.settings.org_file.is_some());
            let selected = self.task_menu == Some(index) && enabled;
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
        match self.history.daily_quote(today) {
            Ok(quote) => self.daily_quote = Some((today, quote)),
            Err(error) => {
                self.daily_quote = None;
                self.status = format!("Could not cache daily quote: {error}");
            }
        }
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        let mut changed = self.poll_music();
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
        let mut history_changed = false;
        for s in &mut self.sessions {
            match s.bridge.poll() {
                Ok(events) => {
                    changed |= !events.is_empty();
                    for event in events {
                        match event {
                            ShellEvent::Started { command, cwd } => {
                                s.cwd = cwd;
                                s.running = Some((command, Instant::now()));
                            }
                            ShellEvent::Finished {
                                command,
                                cwd,
                                started_at,
                                duration,
                                exit_code,
                            } => {
                                s.running = None;
                                s.cwd = cwd.clone();
                                let entry = HistoryEntry {
                                    command,
                                    cwd,
                                    started_at,
                                    duration,
                                    exit_code,
                                };
                                if self.settings.history_enabled {
                                    if let Err(e) = self.history.record(&s.id, &entry) {
                                        self.status = format!("History write: {e}");
                                    } else {
                                        history_changed = true;
                                    }
                                }
                                if std::mem::take(&mut s.notify_on_finish) {
                                    let notice = completion_notice(&s.id, duration, exit_code);
                                    self.status = notice.body.to_string();
                                    if !self.isolated {
                                        cx.show_system_notification(notice);
                                    }
                                }
                                s.last = Some(entry);
                            }
                            ShellEvent::Ready { cwd } => {
                                s.cwd = cwd;
                                // Private commands end with Ready, not a persisted
                                // Finished event. Never notify for an unrelated later command.
                                if s.running.take().is_some()
                                    && std::mem::take(&mut s.notify_on_finish)
                                {
                                    self.status = "Command returned to the prompt; completion status was not recorded.".into();
                                }
                                // The snapshot is published before each Ready record.
                                s.aliases_stale = true;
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
            // Only re-read the (up to 2 MiB) snapshot after a prompt replaced it.
            if std::mem::take(&mut s.aliases_stale)
                && let Ok(aliases) = s.bridge.aliases()
            {
                s.aliases = aliases;
            }
        }
        // Rows are only displayed by Search/Palette, which refresh on open.
        if history_changed && matches!(self.drawer, Some(Drawer::Search | Drawer::Palette)) {
            self.refresh_history();
        }
        if let Some(path) = &self.settings.org_file {
            let stamp = fs::metadata(path).and_then(|m| m.modified()).ok();
            if stamp != self.org_stamp {
                self.reload_org();
                changed = true;
            }
        }
        // Re-render while something on screen is time-based: live elapsed
        // tab timers, native output-search counts or a Spotify retry countdown.
        // An idle window otherwise stays idle between real changes.
        let live = self.sessions.iter().any(|s| s.running.is_some())
            || (self.drawer == Some(Drawer::Search) && self.search_filter.includes_output())
            || self.drawer == Some(Drawer::Music);
        if changed || live {
            cx.notify();
        }
    }
    fn start_tick(&mut self, cx: &mut Context<Self>) {
        if self.tick.is_some() {
            return;
        }
        self.tick = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                if this.update(cx, |this, cx| this.poll(cx)).is_err() {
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
        let response=window.prompt(PromptLevel::Warning,"Close shellpresso?",Some("Open terminal sessions and their running processes will be closed. Tasks and saved history stay on disk."),&["Cancel","Close sessions"],cx);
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
        if target_id == id && matches!(self.drawer, Some(Drawer::Search | Drawer::Rename)) {
            self.close_drawer(window, cx);
        }
        self.sessions.remove(index);
        // Vector indices shift on removal; session identity must not.
        let target = self.sessions.iter().position(|s| s.id == target_id);
        self.active = self
            .sessions
            .iter()
            .position(|s| s.id == active_id)
            .or(target)
            .unwrap_or(index.min(self.sessions.len() - 1));
        self.target = target.unwrap_or(self.active);
        self.split &= self.sessions.len() > 1;
        self.sync_visibility(window, cx);
        cx.notify();
    }
    fn drawer_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.key == "escape" {
            self.close_drawer(window, cx);
            cx.stop_propagation();
            return;
        }
        // Search (except Output) and the palette share list navigation; Enter
        // inserts/runs the selected row. Output Enter navigates matches below.
        let list_len = match self.drawer {
            Some(Drawer::Search) if self.search_filter != SearchFilter::Output => {
                Some(self.search_entries().len())
            }
            Some(Drawer::Palette) => Some(self.palette_entries().len()),
            _ => None,
        };
        if let Some(len) = list_len {
            // With no alias/history rows, All's Enter navigates output matches.
            let to_output = len == 0
                && self.drawer == Some(Drawer::Search)
                && self.search_filter == SearchFilter::All;
            match e.keystroke.key.as_str() {
                key @ ("up" | "down") => {
                    if len > 0 {
                        let current = self.palette_index.min(len - 1);
                        self.palette_index = if key == "up" {
                            current.saturating_sub(1)
                        } else {
                            (current + 1).min(len - 1)
                        };
                        self.palette_scroll.scroll_to_item(self.palette_index);
                    }
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "enter" if !to_output => {
                    let index = self.palette_index.min(len.saturating_sub(1));
                    if self.drawer == Some(Drawer::Palette) {
                        if let Some(entry) = self.palette_entries().into_iter().nth(index) {
                            self.run_palette(entry.action, window, cx);
                        }
                    } else if let Some(entry) = self.search_entries().into_iter().nth(index) {
                        self.insert(&entry.insert, window, cx);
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
        if self.drawer == Some(Drawer::Music) {
            if self.music_connected || self.music_busy {
                return;
            }
            if e.keystroke.key == "enter" {
                self.connect_music(cx);
                cx.stop_propagation();
                return;
            }
        }
        if !matches!(
            self.drawer,
            Some(Drawer::Search | Drawer::Palette | Drawer::Rename | Drawer::Music)
        ) {
            return;
        }
        if self.drawer == Some(Drawer::Search) && e.keystroke.key == "enter" {
            let direction = if e.keystroke.modifiers.shift {
                "previous"
            } else {
                "next"
            };
            self.sessions[self.target]
                .terminal
                .update(cx, |t, _| t.action(&format!("navigate_search:{direction}")));
            cx.stop_propagation();
            return;
        }
        let previous = self.query.clone();
        if e.keystroke.modifiers.platform && e.keystroke.key == "v" {
            if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                append_query(&mut self.query, &text);
            }
        } else if e.keystroke.modifiers.platform && e.keystroke.key == "a" {
            self.query.clear();
        } else if e.keystroke.key == "backspace" {
            self.query.pop();
        } else if !e.keystroke.modifiers.control
            && !e.keystroke.modifiers.platform
            && let Some(text) = &e.keystroke.key_char
        {
            append_query(&mut self.query, text);
        }
        if self.query == previous {
            return;
        }
        cx.stop_propagation();
        if self.drawer == Some(Drawer::Search) {
            self.update_search(cx);
        } else if self.drawer == Some(Drawer::Palette) {
            self.refresh_history();
            self.palette_index = 0;
            self.palette_scroll.scroll_to_item(0);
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
    fn sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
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
        if let Some(doc) = &self.org {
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
                let collapsed = self.collapsed.contains(&line);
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
                let row = div()
                    .id(("org", line))
                    .pl(px((task.level.saturating_sub(1).min(5) * 8) as f32))
                    .py(px(3.))
                    .flex()
                    .items_start()
                    .gap(px(5.))
                    .rounded(px(3.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(c.selection)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.collapsed.insert(line) {
                            this.collapsed.remove(&line);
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
            content=content.child(div().mt_6().text_size(px(15.)).child("Your tasks, in plain text."))
                .child(div().mt_2().text_color(rgb(c.muted)).child("Connect an Org file. Headings, TODO states and checklists stay in your own file."))
                .child(self.button("choose-first-org","Choose .org file →").mt_4().text_color(rgb(c.accent)).on_click(cx.listener(|this,_,_,cx|this.choose_org(cx))));
        }
        if let Some(e) = &self.org_error {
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
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(12.))
                            .text_color(rgb(c.fg))
                            .child("Tasks"),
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
                                    self.task_menu.is_some(),
                                )
                                .aria_label("Task file actions")
                                .aria_expanded(self.task_menu.is_some())
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        if this.task_menu.is_some() {
                                            this.close_task_menu(window, cx);
                                        } else {
                                            this.task_menu = Some(0);
                                            this.task_menu_focus.focus(window, cx);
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
            .when(self.task_menu.is_some(), |sidebar| {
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
    fn toggle(&self, id: &'static str, label: &'static str, enabled: bool) -> Stateful<Div> {
        let c = self.settings.colors();
        self.control(id)
            .justify_between()
            .role(Role::Switch)
            .aria_label(label)
            .aria_toggled(if enabled {
                Toggled::True
            } else {
                Toggled::False
            })
            .child(div().flex_1().child(label))
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(rgb(c.muted))
                    .child(if enabled { "On" } else { "Off" }),
            )
            .child(
                div()
                    .w(px(32.))
                    .h(px(18.))
                    .p(px(2.))
                    .rounded(px(9.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .when(enabled, |d| d.justify_end())
                    .bg(rgb(if enabled { c.accent } else { c.muted }))
                    .child(div().size(px(14.)).rounded_full().bg(rgb(0xffffff))),
            )
    }
    fn settings_content(&self, group: SettingsGroup, cx: &mut Context<Self>) -> AnyElement {
        let c = self.settings.colors();
        let mut content = div().flex().flex_col().gap_2().py_2();
        match group {
            SettingsGroup::Appearance => {
                for (index, theme) in THEMES.iter().enumerate() {
                    let selected = self.settings.theme == index;
                    content = content.child(
                        self.button(("theme", index), theme.name)
                            .justify_between()
                            .role(Role::RadioButton)
                            .aria_toggled(if selected {
                                Toggled::True
                            } else {
                                Toggled::False
                            })
                            .when(selected, |d| {
                                d.bg(rgb(c.selection))
                                    .child(Icon::Check.view().text_color(rgb(c.accent)))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.settings.theme = index;
                                this.apply_settings(cx);
                            })),
                    );
                }
                content = content.child(
                    self.toggle(
                        "watermark-enabled",
                        "Background watermark",
                        self.settings.watermark_enabled,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings.watermark_enabled = !this.settings.watermark_enabled;
                        this.apply_settings(cx);
                    })),
                );
            }
            SettingsGroup::Font => {
                for (index, font) in [
                    "Fira Code iScript",
                    "Fira Code",
                    "Menlo",
                    "SF Mono",
                    "Cascadia Code",
                ]
                .into_iter()
                .enumerate()
                {
                    let selected = self.settings.font_family == font;
                    content = content.child(
                        self.button(("font", index), font)
                            .justify_between()
                            .role(Role::RadioButton)
                            .aria_toggled(if selected {
                                Toggled::True
                            } else {
                                Toggled::False
                            })
                            .when(selected, |d| {
                                d.bg(rgb(c.selection))
                                    .child(Icon::Check.view().text_color(rgb(c.accent)))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.settings.font_family = font.into();
                                this.settings.italic =
                                    matches!(font, "Fira Code iScript" | "Cascadia Code");
                                this.apply_settings(cx);
                            })),
                    );
                }
                if self.settings.font_family == "Cascadia Code" {
                    content = content.child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(c.muted))
                            .child("SemiBold · cursive italics (ss01) · ligatures (calt)"),
                    );
                }
                content = content
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                self.icon_button("smaller", Icon::Minus, "", false)
                                    .aria_label("Decrease font size")
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.adjust_font(-1., cx)),
                                    ),
                            )
                            .child(format!("{} pt", self.settings.font_size))
                            .child(
                                self.icon_button("larger", Icon::Plus, "", false)
                                    .aria_label("Increase font size")
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.adjust_font(1., cx)),
                                    ),
                            ),
                    )
                    .child(
                        self.toggle("italic", "Italic font", self.settings.italic)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.italic = !this.settings.italic;
                                this.apply_settings(cx);
                            })),
                    )
                    .child(
                        self.button(
                            "spacing",
                            format!(
                                "Line spacing: {:+} px · click to cycle",
                                self.settings.line_adjust
                            ),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            let range = settings::LINE_ADJUST;
                            this.settings.line_adjust = if this.settings.line_adjust >= *range.end()
                            {
                                *range.start()
                            } else {
                                this.settings.line_adjust + 1
                            };
                            this.apply_settings(cx);
                        })),
                    );
            }
            SettingsGroup::Shell => {
                content = content.child(self.toggle("coffee-prompt", "Coffee Minimal prompt", self.settings.coffee_prompt).on_click(cx.listener(|this, _, _, cx| {
                    this.settings.coffee_prompt = !this.settings.coffee_prompt; this.save_settings(); cx.notify();
                })))
                .child(self.toggle("fuzzy-completion", "Fuzzy Tab completion", self.settings.fuzzy_completion).on_click(cx.listener(|this, _, _, cx| {
                    this.settings.fuzzy_completion = !this.settings.fuzzy_completion; this.save_settings(); cx.notify();
                })))
                .child(div().text_size(px(11.)).text_color(rgb(c.muted)).child("Open a new tab to apply. Minimal needs Powerlevel10k; fuzzy Tab needs fzf and compinit. Your dotfiles stay unchanged."));
            }
            SettingsGroup::Workflow => {
                content =
                    content
                        .child(
                            self.toggle(
                                "daily-quote-visible",
                                "Daily quote",
                                self.settings.daily_quote_visible,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.daily_quote_visible =
                                    !this.settings.daily_quote_visible;
                                this.refresh_daily_quote(chrono::Local::now().naive_local());
                                this.save_settings();
                                cx.notify();
                            })),
                        )
                        .when(self.settings.daily_quote_visible, |d| {
                            d.child(div().text_size(px(11.)).text_color(rgb(c.muted)).child(
                                format!(
                                    "Changes at 10:00 AM (local): {}",
                                    self.daily_quote
                                        .as_ref()
                                        .map(|(_, q)| q.as_str())
                                        .unwrap_or("Unavailable")
                                ),
                            ))
                        })
                        .child(
                            self.toggle(
                                "music-visible",
                                "Spotify mini-player",
                                self.settings.music_visible,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.music_visible = !this.settings.music_visible;
                                this.save_settings();
                                cx.notify();
                            })),
                        )
                        .child(
                            self.button("spotify-settings", "Spotify connection & controls…")
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.open_drawer(Drawer::Music, w, cx)
                                })),
                        )
                        .child(
                            self.toggle(
                                "notify-settings",
                                "Notify on command completion",
                                self.sessions[self.target].notify_on_finish,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_completion(cx))),
                        );
            }
            SettingsGroup::Privacy => {
                content = content.child(self.toggle("private", "Save command history", self.settings.history_enabled).on_click(cx.listener(|this, _, _, cx| {
                    this.settings.history_enabled = !this.settings.history_enabled; this.save_settings(); cx.notify();
                })))
                .child(div().text_size(px(11.)).text_color(rgb(c.muted)).child("Local only · last 10,000 commands. No output recording. Leading-space commands are skipped. Your zsh history is independent."))
                .child(self.button("clear-history", if self.clear_armed { "Click again to delete app history" } else { "Clear app history…" }).on_click(cx.listener(|this, _, _, cx| {
                    if this.clear_armed {
                        match this.history.clear() {
                            Ok(()) => { this.refresh_history(); this.status = "App history cleared (zsh history unchanged).".into(); }
                            Err(e) => this.status = e.to_string(),
                        }
                        this.clear_armed = false;
                    } else { this.clear_armed = true; }
                    cx.notify();
                })))
                .child(self.button("org-settings", "Choose Org file…").on_click(cx.listener(|this, _, _, cx| this.choose_org(cx))))
                .child(self.button("config-folder", "Open app data folder ↗").on_click(cx.listener(|this, _, _, cx| {
                    match settings::data_dir() { Ok(p) => cx.reveal_path(&p), Err(e) => this.status = e.to_string() }
                    cx.notify();
                })));
            }
        }
        content.into_any_element()
    }
    fn drawer(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = self.settings.colors();
        let drawer = self.drawer.expect("drawer rendered only when open");
        let title = match drawer {
            Drawer::Search => "Search",
            Drawer::Settings => "Settings",
            Drawer::Palette => "Commands · ↑ ↓ Enter",
            Drawer::Rename => "Rename this tab",
            Drawer::Music => "Spotify",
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
        match drawer {
            Drawer::Palette => {
                body = body.track_scroll(&self.palette_scroll);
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
                            .when(index == self.palette_index, |d| d.bg(rgb(c.selection)))
                            .hover(move |s| s.bg(rgb(c.selection)))
                            .child(div().child(entry.label))
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(c.muted))
                                    .child(entry.detail),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.run_palette(entry.action.clone(), window, cx)
                            })),
                    );
                }
            }
            Drawer::Rename => {
                body = body.child("Type a short tab name, then press Enter. Leave it empty to use the folder name.")
                    .child(div().text_color(rgb(c.muted)).text_size(px(11.)).child("Cmd+A clears the field. Escape cancels. Names last for this session."))
                    .child(self.button("rename-save", "Save name").on_click(cx.listener(|this, _, w, cx| this.rename_current(w, cx))));
            }
            Drawer::Music => {
                body = body.child(self.music_panel(cx));
            }
            Drawer::Search => {
                body = body.overflow_hidden();
                if let Some(notice) = &self.search_notice {
                    body = body.child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(rgb(c.accent))
                            .child(notice.clone()),
                    );
                }
                if self.search_filter.includes_output() {
                    let (total, selected) =
                        self.sessions[self.target].terminal.read(cx).search_status();
                    let summary = match (self.query.is_empty(), total, selected) {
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
                                .child(self.button("search-prev", "Previous").on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.sessions[this.target].terminal.update(cx, |t, _| {
                                            t.action("navigate_search:previous")
                                        });
                                    }),
                                ))
                                .child(self.button("search-next", "Next").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.sessions[this.target]
                                            .terminal
                                            .update(cx, |t, _| t.action("navigate_search:next"));
                                    },
                                ))),
                        );
                }
                if self.search_filter == SearchFilter::Output {
                    body = body.child(div().text_size(px(11.)).text_color(rgb(c.muted))
                        .child("This tab’s scrollback only. Enter: next · Shift+Enter: previous · Escape: close."));
                } else {
                    let entries = self.search_entries();
                    let selected = self.palette_index.min(entries.len().saturating_sub(1));
                    let help = match self.search_filter {
                        SearchFilter::Aliases => {
                            "Live aliases from this tab · refreshed at each prompt"
                        }
                        SearchFilter::History => "Saved command history · newest first",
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
                                .child(if entries.is_empty() && self.search_filter.includes_output() {
                                    "No alias/history results · Enter: next output match · Shift+Enter: previous".into()
                                } else {
                                    format!("{} results · ↑ ↓ select · Enter inserts, never runs", entries.len())
                                }),
                        );
                    let mut results = div()
                        .id("search-results")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.palette_scroll);
                    if entries.is_empty() {
                        results = results.child(div().mt_4().text_color(rgb(c.muted)).child(match self.search_filter {
                            SearchFilter::Aliases => "No matching aliases. Wait for the shell prompt or try another search.",
                            SearchFilter::History => "No matching history. Completed commands appear here when history is enabled.",
                            _ => "No matching aliases or history. Try another query or check Output.",
                        }));
                    }
                    for (index, entry) in entries.into_iter().enumerate() {
                        let copied = entry.insert.clone();
                        results = results.child(
                            div()
                                .id(("search-entry", index))
                                .cursor_pointer()
                                .role(Role::Button)
                                .aria_label(format!("Insert {} without running", entry.label))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.insert(&entry.insert, w, cx)
                                }))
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
                                                            (if entry.source
                                                                == SearchFilter::Aliases
                                                            {
                                                                Icon::Terminal
                                                            } else {
                                                                Icon::History
                                                            })
                                                            .view()
                                                            .size(px(13.))
                                                            .text_color(rgb(c.accent)),
                                                        )
                                                        .child(
                                                            if entry.source == SearchFilter::Aliases
                                                            {
                                                                "Alias · this tab"
                                                            } else {
                                                                "History"
                                                            },
                                                        ),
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
                                                    cx.write_to_clipboard(
                                                        ClipboardItem::new_string(copied.clone()),
                                                    );
                                                    this.status =
                                                        "Copied. Nothing was executed.".into();
                                                    cx.notify();
                                                }),
                                            ),
                                        ),
                                )
                                .child(
                                    div()
                                        .mt_1()
                                        .text_size(px(10.))
                                        .text_color(rgb(c.muted))
                                        .child(entry.detail),
                                ),
                        );
                    }
                    body = body.child(results);
                }
            }
            Drawer::Settings => {
                body = body.child(
                    self.icon_button(
                        "palette-settings",
                        Icon::Command,
                        "Command palette · Cmd+K",
                        false,
                    )
                    .on_click(
                        cx.listener(|this, _, w, cx| this.open_drawer(Drawer::Palette, w, cx)),
                    ),
                );
                if !self.status.is_empty() {
                    body = body.child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(c.muted))
                            .child(self.status.clone()),
                    );
                }
                if let Some(last) = &self.sessions[self.target].last {
                    body = body.child(div().text_size(px(10.)).text_color(rgb(c.muted)).child(
                        format!(
                            "Last command: {} · exit {}",
                            store::duration(last.duration),
                            last.exit_code
                        ),
                    ));
                }
                for (group, label, detail) in [
                    (
                        SettingsGroup::Appearance,
                        "Appearance",
                        self.settings.colors().name.to_string(),
                    ),
                    (
                        SettingsGroup::Font,
                        "Font & spacing",
                        format!(
                            "{} · {} pt",
                            self.settings.font_family, self.settings.font_size
                        ),
                    ),
                    (
                        SettingsGroup::Shell,
                        "Shell & completion",
                        "Applies to new tabs only".into(),
                    ),
                    (
                        SettingsGroup::Workflow,
                        "Workflow & music",
                        "Quotes, Spotify and notifications".into(),
                    ),
                    (
                        SettingsGroup::Privacy,
                        "Privacy & files",
                        if self.settings.history_enabled {
                            "App history on · view-only Org sidebar"
                        } else {
                            "App history off · zsh history unchanged"
                        }
                        .into(),
                    ),
                ] {
                    let expanded = self.settings_group == Some(group);
                    body = body.child(
                        self.control(("settings-group", group as usize))
                            .min_h(px(52.))
                            .justify_between()
                            .rounded_none()
                            .border_b_1()
                            .border_color(rgb(c.line))
                            .aria_label(label)
                            .aria_expanded(expanded)
                            .child(
                                div().flex_1().min_w_0().child(label).child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(rgb(c.muted))
                                        .truncate()
                                        .child(detail),
                                ),
                            )
                            .child(
                                (if expanded {
                                    Icon::ChevronDown
                                } else {
                                    Icon::ChevronRight
                                })
                                .view()
                                .text_color(rgb(c.muted)),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.settings_group = if this.settings_group == Some(group) {
                                    None
                                } else {
                                    Some(group)
                                };
                                this.clear_armed = false;
                                cx.notify();
                            })),
                    );
                    if expanded {
                        body = body.child(self.settings_content(group, cx));
                    }
                }
            }
        }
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
        if drawer != Drawer::Settings
            && !(drawer == Drawer::Music && (self.music_connected || self.music_busy))
        {
            panel = panel.child(
                div()
                    .id("search")
                    .mx_4()
                    .mb_3()
                    .px_2()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(c.accent))
                    .text_color(rgb(if self.query.is_empty() { c.muted } else { c.fg }))
                    .child(if self.query.is_empty() {
                        match drawer {
                            Drawer::Rename => "Tab name…",
                            Drawer::Music => "Paste Spotify Client ID here…",
                            Drawer::Palette => "Search commands, tabs, history…",
                            _ => "Search… type here",
                        }
                        .to_string()
                    } else {
                        self.query.clone()
                    })
                    .on_click(cx.listener(|this, _, w, cx| this.drawer_focus.focus(w, cx))),
            );
        }
        if drawer == Drawer::Search {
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
                        .when(self.search_filter == filter, |d| {
                            d.bg(rgb(c.selection)).text_color(rgb(c.accent))
                        })
                        .on_click(
                            cx.listener(move |this, _, w, cx| this.open_search(filter, w, cx)),
                        ),
                );
            }
            panel = panel.child(filters);
        }
        if drawer == Drawer::Palette {
            if !self.settings.history_enabled {
                panel = panel.child(
                    div()
                        .mx_4()
                        .mb_2()
                        .text_size(px(11.))
                        .text_color(rgb(c.accent))
                        .child("Private app history · zsh history is unchanged"),
                );
            }
            if !self.status.is_empty() {
                panel = panel.child(
                    div()
                        .mx_4()
                        .mb_3()
                        .text_size(px(11.))
                        .text_color(rgb(c.muted))
                        .child(self.status.clone()),
                );
            }
        }
        panel.child(body).into_any_element()
    }
}
impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.start_tick(cx);
        if let Some(index) = self
            .sessions
            .iter()
            .position(|s| s.terminal.read(cx).is_focused(window))
        {
            self.set_target(index, cx);
        }
        let c = self.settings.colors();
        let mut tabs = div()
            .id("session-tabs")
            .flex()
            .items_center()
            .gap(px(4.))
            .min_w_0()
            .overflow_x_scroll()
            .track_scroll(&self.tabs_scroll);
        for (i, session) in self.sessions.iter().enumerate() {
            let name = session_name(
                &session.cwd,
                &session.label,
                session
                    .running
                    .as_ref()
                    .map(|(command, _)| command.as_str()),
            );
            let selected = i == self.target;
            let close_id = session.id.clone();
            tabs = tabs.child(
                div()
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .min_w(px(150.))
                    .max_w(px(230.))
                    .border_b_2()
                    .border_color(rgb(if selected { c.accent } else { c.bg }))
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
                            .when_some(session.running.as_ref(), |d, (_, start)| {
                                d.child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(10.))
                                        .text_color(rgb(c.accent))
                                        .child(store::duration(start.elapsed().as_secs_f64())),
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
                        self.icon_button(("close-session", i), Icon::Close, "", false)
                            .min_h(px(28.))
                            .py(px(3.))
                            .px(px(7.))
                            .aria_label(format!("Close terminal tab {}", i + 1))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                cx.stop_propagation();
                                this.request_close_session(close_id.clone(), w, cx);
                            })),
                    ),
            );
        }
        let compact = f32::from(window.viewport_size().width) < 1100.;
        let music_width = if compact { 208. } else { 238. };
        let icon_only = compact || self.settings.music_visible;
        // Equal-width wings keep the quote at the WINDOW center, not merely
        // centered in whatever space happens to remain after the tabs.
        let right_reserve = if self.settings.music_visible {
            music_width + 4.
        } else {
            0.
        } + if icon_only { 72. } else { 180. }
            + if self.sessions[self.target].notify_on_finish {
                36.
            } else {
                0.
            }
            + 24.;
        let wing_reserve = (160. + self.sessions.len() as f32 * 234.).max(right_reserve);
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
                self.icon_button("sidebar", Icon::Sidebar, "Tasks", self.settings.sidebar)
                    .min_h(px(28.))
                    .py(px(3.))
                    .px(px(7.))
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
                        self.icon_button("new", Icon::Plus, "", false)
                            .min_h(px(28.))
                            .py(px(3.))
                            .px(px(7.))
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
                    self.icon_button("completion-armed", Icon::Bell, "", true)
                        .min_h(px(28.))
                        .py(px(3.))
                        .px(px(7.))
                        .aria_label("Cancel completion notification")
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_completion(cx))),
                )
            })
            .when(self.settings.music_visible, |d| {
                d.child(self.music_bar(music_width, cx))
            })
            .child(
                self.icon_button(
                    "find",
                    Icon::Search,
                    if icon_only { "" } else { "Search" },
                    self.drawer == Some(Drawer::Search),
                )
                .min_h(px(28.))
                .py(px(3.))
                .px(px(7.))
                .aria_label("Search aliases, history and terminal output")
                .on_click(cx.listener(|this, _, w, cx| {
                    if this.drawer == Some(Drawer::Search) {
                        this.close_drawer(w, cx);
                    } else {
                        this.open_search(SearchFilter::All, w, cx);
                    }
                })),
            )
            .child(
                self.icon_button(
                    "settings",
                    Icon::Settings,
                    if icon_only { "" } else { "Settings" },
                    self.drawer == Some(Drawer::Settings),
                )
                .min_h(px(28.))
                .py(px(3.))
                .px(px(7.))
                .aria_label("Settings and command palette (Command comma)")
                .aria_description(self.status.clone())
                .relative()
                .when(
                    !self.status.is_empty() || !self.settings.history_enabled,
                    |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(3.))
                                .right(px(3.))
                                .size(px(4.))
                                .rounded_full()
                                .bg(rgb(c.accent)),
                        )
                    },
                )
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
                        .aria_label(format!("Today's AI-written quote: {quote}"))
                        .child(format!("“{quote}”")),
                )
            })
            .child(right_controls);
        let mut terminals = div().flex_1().min_w_0().h_full().flex();
        if let Some(s) = self.sessions.get(self.active) {
            terminals =
                terminals.child(div().flex_1().min_w_0().h_full().child(s.terminal.clone()));
            if self.split && self.sessions.len() > 1 {
                let next = (self.active + 1) % self.sessions.len();
                terminals = terminals
                    .child(div().w(px(1.)).h_full().bg(rgb(c.line)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(self.sessions[next].terminal.clone()),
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
            .on_action(cx.listener(|this, _: &ShowHistory, w, cx| {
                this.open_search(SearchFilter::History, w, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowAliases, w, cx| {
                this.open_search(SearchFilter::Aliases, w, cx)
            }))
            .on_action(cx.listener(|this, _: &FindOutput, w, cx| {
                this.open_search(SearchFilter::Output, w, cx);
            }))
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
            .on_action(cx.listener(|this, _: &LargerFont, _, cx| this.adjust_font(1., cx)))
            .on_action(cx.listener(|this, _: &SmallerFont, _, cx| this.adjust_font(-1., cx)))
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
impl Workspace {
    fn palette_entries(&self) -> Vec<PaletteEntry> {
        let mut entries = vec![
            ("New terminal tab", "Cmd+T", PaletteAction::NewTab),
            (
                "Close current tab",
                "Cmd+W · asks confirmation",
                PaletteAction::CloseTab,
            ),
            (
                "Rename current tab",
                "Cmd+Shift+R",
                PaletteAction::Open(Drawer::Rename),
            ),
            (
                "Toggle split",
                "Keep the focused pane",
                PaletteAction::Split,
            ),
            (
                "Toggle task sidebar",
                "View-only Org tasks · Cmd+B",
                PaletteAction::Tasks,
            ),
            (
                "Find in terminal",
                "Cmd+F",
                PaletteAction::Search(SearchFilter::Output),
            ),
            (
                "Command history",
                "Insert without running · Cmd+Shift+H",
                PaletteAction::Search(SearchFilter::History),
            ),
            (
                "Session aliases",
                "From the current zsh session",
                PaletteAction::Search(SearchFilter::Aliases),
            ),
            (
                "Settings",
                "Theme, font and privacy",
                PaletteAction::Open(Drawer::Settings),
            ),
            (
                "Spotify",
                "Connect or control playback · Cmd+Shift+M",
                PaletteAction::Open(Drawer::Music),
            ),
            (
                if self.sessions[self.target].notify_on_finish {
                    "Cancel completion notification"
                } else {
                    "Notify when command finishes"
                },
                "Current or next command · one notification",
                PaletteAction::Notify,
            ),
        ]
        .into_iter()
        .map(|(label, detail, action)| PaletteEntry {
            label: label.into(),
            detail: detail.into(),
            action,
        })
        .collect::<Vec<_>>();
        for session in &self.sessions {
            entries.push(PaletteEntry {
                label: format!(
                    "Switch to {}",
                    session_name(
                        &session.cwd,
                        &session.label,
                        session
                            .running
                            .as_ref()
                            .map(|(command, _)| command.as_str())
                    )
                ),
                detail: compact_path(&session.cwd),
                action: PaletteAction::Switch(session.id.clone()),
            });
        }
        let query = self.query.to_lowercase();
        // Keep the empty palette focused on actions. Typed queries can also
        // find live aliases and history, always as insertion rather than Run.
        if !query.is_empty() {
            for (name, value) in self.sessions[self.target]
                .aliases
                .iter()
                .filter(|(name, value)| palette_matches(&format!("{name} {value}"), &query))
                .take(8)
            {
                entries.push(PaletteEntry {
                    label: format!("Alias: {name}"),
                    detail: value.clone(),
                    action: PaletteAction::Insert(name.clone()),
                });
            }
            for entry in self.history_rows.iter().take(8) {
                entries.push(PaletteEntry {
                    label: entry.command.clone(),
                    detail: format!("History · {} · insert only", compact_path(&entry.cwd)),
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

    fn run_palette(&mut self, action: PaletteAction, window: &mut Window, cx: &mut Context<Self>) {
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
            PaletteAction::Switch(id) => {
                if let Some(index) = self.sessions.iter().position(|s| s.id == id) {
                    self.select_session(index, window, cx);
                }
            }
            PaletteAction::Insert(_) => unreachable!("handled above"),
        }
    }

    fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.task_menu.is_some() {
            self.close_task_menu(window, cx);
        }
        self.settings.sidebar = !self.settings.sidebar;
        self.save_settings();
        cx.notify();
    }

    fn adjust_font(&mut self, delta: f32, cx: &mut Context<Self>) {
        self.settings.font_size = (self.settings.font_size + delta).clamp(9., 24.);
        self.apply_settings(cx);
    }

    fn new_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(e) = self.add_session(None, window, cx) {
            self.status = e.to_string();
            cx.notify();
        }
    }

    fn rename_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sessions[self.target].label = self.query.trim().chars().take(64).collect();
        self.close_drawer(window, cx);
        self.status = "Tab name updated.".into();
        cx.notify();
    }

    fn toggle_completion(&mut self, cx: &mut Context<Self>) {
        let session = &mut self.sessions[self.target];
        session.notify_on_finish = !session.notify_on_finish;
        self.status = if session.notify_on_finish {
            "Will notify once when this tab's current or next command finishes. macOS notification permission may be required."
        } else { "Completion notification cancelled." }.into();
        cx.notify();
    }

    fn music_request(&mut self, command: MusicCommand, cx: &mut Context<Self>) {
        if matches!(command, MusicCommand::Disconnect { .. }) {
            self.begin_music_disconnect();
        } else if self.music_disconnect_pending {
            return;
        }
        if matches!(
            command,
            MusicCommand::Toggle { .. }
                | MusicCommand::Next
                | MusicCommand::Previous
                | MusicCommand::Volume(_)
                | MusicCommand::Seek(_)
        ) && !self.playback.as_ref().is_some_and(|p| p.can_control)
        {
            self.music_status =
                "Choose an active Spotify device that allows playback controls.".into();
            cx.notify();
            return;
        }
        if (self.music_busy || self.music_retry_remaining().is_some())
            && !matches!(command, MusicCommand::Disconnect { .. })
        {
            return;
        }
        match self.spotify.send(command) {
            Ok(()) => {
                self.music_busy = true;
                self.music_polled = Instant::now();
            }
            Err(error) => {
                self.music_error = true;
                self.music_status = error;
            }
        }
        cx.notify();
    }

    fn begin_music_disconnect(&mut self) {
        self.music_disconnect_pending = true;
        self.settings.spotify_enabled = false;
        self.music_connected = false;
        self.playback = None;
        self.music_retry = None;
        self.music_error = false;
        self.music_status = "Stopping Spotify and removing saved credentials…".into();
        self.save_settings();
    }

    fn connect_music(&mut self, cx: &mut Context<Self>) {
        if self.music_busy
            || self.music_disconnect_pending
            || self.music_retry_remaining().is_some()
        {
            return;
        }
        let client_id = self.query.trim();
        if !spotify::valid_client_id(client_id) {
            self.music_status = "Paste the 32-character Client ID from your Spotify developer app—not a password, token or client secret.".into();
            cx.notify();
            return;
        }
        self.settings.spotify_client_id = client_id.to_owned();
        self.music_status = "Opening Spotify in your browser…".into();
        self.music_request(
            MusicCommand::Connect {
                client_id: client_id.into(),
            },
            cx,
        );
    }

    fn apply_music_event(&mut self, event: MusicEvent) {
        if self.music_disconnect_pending
            && matches!(
                event,
                MusicEvent::Connecting { .. } | MusicEvent::Connected | MusicEvent::Playback(_)
            )
        {
            return;
        }
        self.music_error = matches!(event, MusicEvent::Error { .. });
        self.music_retry = None;
        match event {
            MusicEvent::Connecting { browser } => {
                self.music_busy = true;
                self.music_status = if browser {
                    "Approve access in your browser. You can cancel below."
                } else {
                    "Restoring your saved Spotify login…"
                }
                .into();
            }
            MusicEvent::Connected => {
                self.music_connected = true;
                self.music_busy = false;
                // Show the mini-player after a first connection only. A startup
                // restore must not undo the user's "Hide mini-player" choice.
                if !self.settings.spotify_enabled {
                    self.settings.music_visible = true;
                }
                self.settings.spotify_enabled = true;
                self.music_status = "Connected. Playback stays on your Spotify device.".into();
                self.save_settings();
            }
            MusicEvent::Playback(playback) => {
                // Playback only arrives with valid credentials, including after
                // a startup restore that first failed on the network.
                self.music_connected = true;
                self.playback = playback;
                self.music_busy = false;
                self.music_status = if self.playback.is_some() {
                    "Connected. Playback stays on your Spotify device."
                } else {
                    "No active playback. Open Spotify on a device and start a track, then refresh."
                }
                .into();
            }
            MusicEvent::Stopped => self.begin_music_disconnect(),
            MusicEvent::Disconnected { removed } => {
                self.music_disconnect_pending = false;
                self.music_connected = false;
                self.music_busy = false;
                self.playback = None;
                self.settings.spotify_enabled = false;
                self.music_status = if removed {
                    "Disconnected. Saved Spotify credentials removed."
                } else {
                    "No saved Spotify login on this Mac. Connect again to use the player."
                }
                .into();
                self.save_settings();
            }
            MusicEvent::Error {
                message,
                retry_after,
            } => {
                self.music_busy = false;
                self.music_status = message;
                if !self.music_disconnect_pending {
                    self.music_retry = retry_after.map(|delay| (Instant::now(), delay));
                }
            }
        }
    }

    fn music_retry_remaining(&self) -> Option<Duration> {
        self.music_retry
            .and_then(|(start, delay)| delay.checked_sub(start.elapsed()))
            .filter(|delay| !delay.is_zero())
    }

    /// Returns whether any Spotify state visible in the UI changed.
    fn poll_music(&mut self) -> bool {
        let events = self.spotify.drain();
        let changed = !events.is_empty();
        for event in events {
            self.apply_music_event(event);
        }
        // A saved account whose startup restore failed transiently (offline,
        // Spotify 5xx/429) retries Restore after its delay instead of staying
        // disconnected until relaunch. Errors without a delay never auto-retry.
        let restore = self.settings.spotify_enabled
            && !self.music_connected
            && self.music_error
            && self.music_retry.is_some();
        if (self.music_connected || restore)
            && (self.settings.music_visible || self.drawer == Some(Drawer::Music))
            && !self.music_busy
            && self.music_retry_remaining().is_none()
            && (!self.music_error || self.music_retry.is_some())
            && self.music_polled.elapsed() >= Duration::from_secs(5)
        {
            self.music_polled = Instant::now();
            let command = if self.music_connected {
                MusicCommand::Refresh
            } else {
                MusicCommand::Restore {
                    client_id: self.settings.spotify_client_id.clone(),
                }
            };
            match self.spotify.send(command) {
                Ok(()) => self.music_busy = true,
                Err(error) => {
                    self.music_error = true;
                    self.music_status = error;
                }
            }
            return true;
        }
        changed
    }

    fn music_button(
        &self,
        id: &'static str,
        icon: Icon,
        label: &'static str,
        command: MusicCommand,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let enabled = !self.music_busy
            && self.music_retry_remaining().is_none()
            && self.playback.as_ref().is_some_and(|p| p.can_control);
        self.icon_button(id, icon, "", false)
            .min_h(px(26.))
            .py(px(2.))
            .px(px(7.))
            .aria_label(label)
            .when(!enabled, |d| d.opacity(0.4))
            .on_click(cx.listener(move |this, _, _, cx| {
                if enabled {
                    this.music_request(command.clone(), cx);
                }
            }))
    }

    fn music_summary(&self) -> (String, String) {
        if self.music_error {
            return ("Spotify needs attention".into(), self.music_status.clone());
        }
        if let Some(p) = &self.playback {
            let state = if p.playing { "Playing" } else { "Paused" };
            let artist = if p.artist.is_empty() {
                String::new()
            } else {
                format!("{} · ", p.artist)
            };
            return (
                p.title.clone(),
                format!(
                    "{artist}{state} · {} / {}",
                    music_time(p.progress_ms),
                    music_time(p.duration_ms)
                ),
            );
        }
        let title = if self.music_busy {
            "Fetching Spotify playback…"
        } else if self.music_connected {
            "No active playback"
        } else {
            "Connect Spotify"
        };
        (title.into(), self.music_status.clone())
    }

    fn music_bar(&self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let (title, detail) = self.music_summary();
        let c = self.settings.colors();
        let playing = self.playback.as_ref().is_some_and(|p| p.playing);
        div()
            .id("header-music")
            .w(px(width))
            .flex()
            .items_center()
            .gap(px(2.))
            .flex_shrink_0()
            .child(
                self.control("music-summary")
                    .min_h(px(26.))
                    .py(px(2.))
                    .flex_1()
                    .min_w_0()
                    .px(px(6.))
                    .overflow_hidden()
                    .aria_label(format!("Spotify: {title}. {detail}. Open Spotify controls"))
                    .gap(px(6.))
                    .child(crate::icons::spotify_brand(false))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(rgb(c.fg))
                            .child(title),
                    )
                    .on_click(cx.listener(|this, _, w, cx| this.open_drawer(Drawer::Music, w, cx))),
            )
            .when(self.music_connected, |d| {
                d.child(self.music_button(
                    "music-bar-toggle",
                    if playing { Icon::Pause } else { Icon::Play },
                    "Spotify play/pause",
                    MusicCommand::Toggle { playing },
                    cx,
                ))
                .child(self.music_button(
                    "music-bar-next",
                    Icon::Next,
                    "Spotify next track",
                    MusicCommand::Next,
                    cx,
                ))
            })
            .into_any_element()
    }

    fn music_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = self.settings.colors();
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().py(px(12.)).child(crate::icons::spotify_brand(true)))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(c.muted))
                    .child(self.music_status.clone()),
            );
        if let Some(remaining) = self.music_retry_remaining() {
            panel = panel.child(div().text_size(px(11.)).child(format!(
                "Retrying in {}s — no playback requests during this wait.",
                remaining.as_secs().saturating_add(1)
            )));
        }
        if self.music_connected {
            if let Some(playback) = &self.playback {
                let playing = playback.playing;
                panel = panel
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(playback.title.clone()),
                    )
                    .child(
                        div()
                            .text_color(rgb(c.muted))
                            .child(playback.artist.clone()),
                    )
                    .child(div().text_size(px(11.)).child(format!(
                        "{} / {} · {}",
                        music_time(playback.progress_ms),
                        music_time(playback.duration_ms),
                        playback.device
                    )))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(self.music_button(
                                "music-prev",
                                Icon::Previous,
                                "Previous track",
                                MusicCommand::Previous,
                                cx,
                            ))
                            .child(self.music_button(
                                "music-toggle",
                                if playing { Icon::Pause } else { Icon::Play },
                                "Play/pause",
                                MusicCommand::Toggle { playing },
                                cx,
                            ))
                            .child(self.music_button(
                                "music-next",
                                Icon::Next,
                                "Next track",
                                MusicCommand::Next,
                                cx,
                            )),
                    );
                if !playback.can_control {
                    panel = panel.child("This device restricts playback controls.");
                }
                if let Some(volume) = playback.volume {
                    panel = panel.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(self.music_button(
                                "volume-down",
                                Icon::Minus,
                                "Decrease Spotify volume",
                                MusicCommand::Volume(volume.saturating_sub(10)),
                                cx,
                            ))
                            .child(format!("Volume {volume}%"))
                            .child(self.music_button(
                                "volume-up",
                                Icon::Plus,
                                "Increase Spotify volume",
                                MusicCommand::Volume(volume.saturating_add(10).min(100)),
                                cx,
                            )),
                    );
                }
                let back = playback.progress_ms.saturating_sub(15_000);
                let ahead = playback
                    .progress_ms
                    .saturating_add(15_000)
                    .min(playback.duration_ms.saturating_sub(1));
                panel = panel.child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            self.button("seek-back", "−15 seconds")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.music_request(MusicCommand::Seek(back), cx)
                                })),
                        )
                        .child(
                            self.button("seek-ahead", "+15 seconds")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.music_request(MusicCommand::Seek(ahead), cx)
                                })),
                        ),
                );
                if let Some(url) = playback
                    .track_url
                    .as_ref()
                    .filter(|url| url.starts_with("https://open.spotify.com/"))
                {
                    let url = url.clone();
                    panel = panel.child(
                        self.button("track-spotify", "Open track in Spotify ↗")
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    );
                }
            }
            panel = panel
                .child(
                    self.button("open-spotify-player", "Open Spotify player ↗")
                        .on_click(|_, _, cx| cx.open_url("https://open.spotify.com/")),
                )
                .child(self.button("music-refresh", "Refresh playback").on_click(
                    cx.listener(|this, _, _, cx| this.music_request(MusicCommand::Refresh, cx)),
                ))
                .child(
                    self.button(
                        "music-hide",
                        if self.settings.music_visible {
                            "Hide mini-player"
                        } else {
                            "Show mini-player"
                        },
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings.music_visible = !this.settings.music_visible;
                        this.save_settings();
                        cx.notify();
                    })),
                );
        } else if !self.music_busy && !self.music_disconnect_pending {
            panel = panel.child("One-time setup: create a personal app in Spotify for Developers, enable Web API, then paste its Client ID above. No client secret is needed.")
                .child(self.button("spotify-dashboard", "Open Spotify developer dashboard ↗").on_click(|_, _, cx| cx.open_url("https://developer.spotify.com/dashboard")))
                .child(div().text_size(px(11.)).text_color(rgb(c.muted)).child("Add this exact redirect URI to that Spotify app:"))
                .child(div().text_size(px(11.)).child(spotify::REDIRECT_URI))
                .child(self.button("spotify-copy-redirect", "Copy redirect URI").on_click(|_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(spotify::REDIRECT_URI.into()))))
                .child(self.button("spotify-connect", "Connect Spotify Premium").on_click(cx.listener(|this, _, _, cx| this.connect_music(cx))))
                .child(div().text_size(px(11.)).text_color(rgb(c.muted)).child("The app owner needs Premium. Add your Spotify account to the app's allowed users. Cmd+A clears the Client ID field."));
        }
        // A saved Client ID may still have a Keychain login left by a failed
        // deletion in an earlier launch, so removal stays reachable.
        if self.music_connected
            || self.music_busy
            || self.settings.spotify_enabled
            || self.music_disconnect_pending
            || !self.settings.spotify_client_id.is_empty()
        {
            panel = panel.child(
                self.button(
                    "spotify-disconnect",
                    if self.music_busy {
                        "Cancel / disconnect"
                    } else if self.music_disconnect_pending {
                        "Retry removing saved credentials"
                    } else if self.music_connected || self.settings.spotify_enabled {
                        "Disconnect Spotify"
                    } else {
                        "Remove saved Spotify login"
                    },
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    let client_id = this.settings.spotify_client_id.clone();
                    this.music_request(MusicCommand::Disconnect { client_id }, cx)
                })),
            );
        }
        panel.child(div().mt_2().text_size(px(10.)).text_color(rgb(c.muted)).child("Spotify is optional. Credentials stay in macOS Keychain; terminal commands and tasks are never sent to Spotify. This is a remote control, not an audio player or downloader.")).into_any_element()
    }
}

fn task_font(settings: &Settings) -> Font {
    let mut font = font(settings.font_family.clone());
    if settings.italic {
        font.style = FontStyle::Italic;
    }
    if settings.font_family == "Cascadia Code" {
        font.weight = FontWeight::SEMIBOLD;
        font.features = FontFeatures(vec![("calt".into(), 1), ("ss01".into(), 1)].into());
    }
    font
}

/// Launch in a new PTY, never type a command into an existing shell or TUI.
fn task_editor_command(shell: &str, path: &std::path::Path, isolated: bool) -> Result<String> {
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

fn session_name(cwd: &str, label: &str, command: Option<&str>) -> String {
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

fn search_entries(
    filter: SearchFilter,
    query: &str,
    aliases: &[(String, String)],
    history: &[HistoryEntry],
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
            });
        }
    }
    if matches!(filter, SearchFilter::All | SearchFilter::History) {
        for entry in history.iter().take(200) {
            let date = chrono::DateTime::from_timestamp(entry.started_at as i64, 0)
                .map(|date| {
                    date.with_timezone(&chrono::Local)
                        .format("%d %b %Y · %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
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
            });
        }
    }
    entries
}

fn palette_matches(text: &str, query: &str) -> bool {
    if query.trim().is_empty() {
        return true;
    }
    let text = text.to_lowercase();
    query.split_whitespace().all(|word| text.contains(word))
}
fn music_time(milliseconds: u64) -> String {
    let seconds = milliseconds / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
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

fn compact_path(path: &str) -> String {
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
            KeyBinding::new("cmd-shift-r", RenameSession, None),
            KeyBinding::new("cmd-shift-m", ShowMusic, None),
            KeyBinding::new("cmd-b", ToggleSidebar, None),
            KeyBinding::new("cmd-f", FindOutput, None),
            KeyBinding::new("cmd-shift-h", ShowHistory, None),
            KeyBinding::new("cmd-shift-a", ShowAliases, None),
            KeyBinding::new("cmd-,", ShowSettings, None),
            KeyBinding::new("cmd-t", NewSession, None),
            KeyBinding::new("cmd-w", CloseSession, None),
            KeyBinding::new("cmd-d", Split, None),
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-shift-]", NextSession, None),
            KeyBinding::new("cmd-shift-[", PreviousSession, None),
            KeyBinding::new("cmd-=", LargerFont, None),
            KeyBinding::new("cmd--", SmallerFont, None),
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
                    MenuItem::action("Spotify…", ShowMusic),
                    MenuItem::action("Toggle tasks", ToggleSidebar),
                    MenuItem::action("History", ShowHistory),
                    MenuItem::action("Find in terminal", FindOutput),
                    MenuItem::action("Aliases", ShowAliases),
                    MenuItem::action("Larger font", LargerFont),
                    MenuItem::action("Smaller font", SmallerFont),
                ],
            },
        ]);
        let bounds = Bounds::centered(None, size(px(1240.), px(780.)), cx);
        let result = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                focus: !std::env::args_os().any(|a| a == "--smoke-test"),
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
                    if std::env::args_os().any(|a| a == "--smoke-test") {
                        let entity = cx.entity();
                        smoke::start_smoke(&entity, window, cx);
                    }
                });
                if !std::env::args_os().any(|a| a == "--smoke-test") {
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
    use super::{
        HistoryEntry, SearchFilter, append_query, completion_notice, music_time, palette_matches,
        search_entries,
    };

    #[test]
    fn task_font_tracks_terminal_family_style_and_features() {
        use super::{FontStyle, FontWeight, Settings, task_font};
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
    }

    #[test]
    fn palette_matching_and_private_completion_feedback() {
        assert!(palette_matches("Rename Current Tab", "tab rename"));
        assert!(!palette_matches("Rename Current Tab", "spotify"));
        assert!(palette_matches("anything", ""));
        assert_eq!(music_time(185_200), "3:05");
        let notice = completion_notice("session-id", 2.5, 1);
        assert_eq!(notice.title.as_ref(), "Command failed");
        assert!(notice.body.contains("exit 1"));
        assert!(!notice.body.contains("session-id"));
    }

    #[test]
    fn unified_search_sources_preserve_safe_insertion_and_copy_payloads() {
        let aliases = vec![
            ("gs".into(), "git status".into()),
            ("ll".into(), "ls -la".into()),
        ];
        // History is already filtered by the store, including directory matches.
        let history = vec![HistoryEntry {
            command: "printf 'first\nsecond' ".into(),
            cwd: "/tmp/git".into(),
            started_at: 1_700_000_000.,
            duration: 1.25,
            exit_code: 1,
        }];
        let all = search_entries(SearchFilter::All, "GIT", &aliases, &history);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].source, SearchFilter::Aliases);
        assert_eq!(all[0].label, "gs");
        assert_eq!(all[0].insert, "gs "); // Insert alias name, never its expansion.
        assert_eq!(all[1].source, SearchFilter::History);
        assert_eq!(all[1].insert, history[0].command); // Do not strip unsafe controls; insertion rejects them, copy preserves them.
        assert!(all[1].detail.contains("exit 1") && all[1].detail.contains("/tmp/git"));
        assert_eq!(
            search_entries(SearchFilter::History, "GIT", &aliases, &history).len(),
            1
        );
        assert!(search_entries(SearchFilter::Aliases, "missing", &aliases, &history).is_empty());
        assert!(search_entries(SearchFilter::Output, "", &aliases, &history).is_empty());
        assert!(SearchFilter::All.includes_output() && SearchFilter::Output.includes_output());
        assert!(
            !SearchFilter::History.includes_output() && !SearchFilter::Aliases.includes_output()
        );
        assert_eq!(
            search_entries(
                SearchFilter::All,
                "",
                &vec![aliases[0].clone(); 201],
                &vec![history[0].clone(); 201]
            )
            .len(),
            400
        );
    }

    #[test]
    fn tab_titles_follow_directory_and_foreground_command() {
        use super::session_name;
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
    fn task_editor_launch_preserves_literal_paths_and_isolates_smoke_config() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("tasks ' ; $(touch injected).org");
        let args = dir.path().join("args");
        let editor = dir.path().join("nvim");
        std::fs::write(&editor, "#!/bin/sh\nprintf '%s\\0' \"$@\" > \"$ARGS\"\n").unwrap();
        std::fs::set_permissions(&editor, std::fs::Permissions::from_mode(0o700)).unwrap();
        for isolated in [false, true] {
            let command = super::task_editor_command("/bin/zsh -df", &file, isolated).unwrap();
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
            super::task_editor_command("zsh", std::path::Path::new("/tmp/tasks\n.org"), false)
                .is_err()
        );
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
