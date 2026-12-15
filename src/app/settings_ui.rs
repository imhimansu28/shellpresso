//! Grouped Settings drawer UI.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsGroup {
    Appearance,
    Font,
    Shell,
    Workflow,
    Privacy,
}

impl Workspace {
    pub(super) fn toggle(
        &self,
        id: &'static str,
        label: &'static str,
        enabled: bool,
    ) -> Stateful<Div> {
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

    fn radio_option(
        &self,
        id: impl Into<ElementId>,
        label: &'static str,
        selected: bool,
    ) -> Stateful<Div> {
        let c = self.settings.colors();
        self.button(id, label)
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
    }

    pub(super) fn settings_panel(
        &self,
        mut body: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = self.settings.colors();
        body = body.child(
            self.icon_button("ports-settings", Icon::Terminal, "Port Doctor", false)
                .on_click(cx.listener(|this, _, w, cx| this.open_drawer(Drawer::Ports, w, cx))),
        );
        body = body.child(
            self.icon_button(
                "palette-settings",
                Icon::Command,
                "Command palette · Cmd+K",
                false,
            )
            .on_click(cx.listener(|this, _, w, cx| this.open_drawer(Drawer::Palette, w, cx))),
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
            body = body.child(
                div()
                    .text_size(px(10.))
                    .text_color(rgb(c.muted))
                    .child(format!(
                        "Last command: {} · exit {}",
                        store::duration(last.duration),
                        last.exit_code
                    )),
            );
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
        // Keep Git & Projects below the five collapsible groups so existing
        // Settings hit-target coordinates remain unchanged.
        body.child(
            self.icon_button("git-settings", Icon::Git, "Git & Projects · Cmd+P", false)
                .mt_1()
                .on_click(cx.listener(|this, _, w, cx| this.open_drawer(Drawer::Git, w, cx))),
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
                        self.radio_option(("theme", index), theme.name, selected)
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
                        self.radio_option(("font", index), font, selected)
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
                            )
                            .child(
                                self.button("reset-font", "Reset")
                                    .min_h(px(26.))
                                    .py(px(2.))
                                    .px(px(8.))
                                    .text_size(px(11.))
                                    .aria_label("Reset zoom to default 12 pt")
                                    .when(
                                        (self.settings.font_size - settings::DEFAULT_FONT_SIZE)
                                            .abs()
                                            < f32::EPSILON,
                                        |b| b.opacity(0.45),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| this.reset_font(cx))),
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
                content = content
                    .child(
                        self.toggle(
                            "coffee-prompt",
                            "Coffee Minimal prompt",
                            self.settings.coffee_prompt,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.settings.coffee_prompt = !this.settings.coffee_prompt;
                            this.save_settings();
                            cx.notify();
                        })),
                    )
                    .child(
                        self.toggle(
                            "fuzzy-completion",
                            "Fuzzy Tab completion",
                            self.settings.fuzzy_completion,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.settings.fuzzy_completion = !this.settings.fuzzy_completion;
                            this.save_settings();
                            cx.notify();
                        })),
                    )
                    .child(div().text_size(px(11.)).text_color(rgb(c.muted)).child(
                        "Open a new tab to apply. Minimal needs Powerlevel10k; fuzzy Tab needs fzf and compinit. Your dotfiles stay unchanged.",
                    ));
            }
            SettingsGroup::Workflow => {
                content = content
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
                            "Notify when long commands finish",
                            self.settings.notify_long_commands,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_long_command_notifications(cx)
                        })),
                    )
                    .child(div().text_size(px(11.)).text_color(rgb(c.muted)).child(
                        "Every tab, commands taking 10s or more. For a single command: ⌘K → Notify when command finishes.",
                    ));
            }
            SettingsGroup::Privacy => {
                content = content
                    .child(
                        self.toggle(
                            "private",
                            "Save command history",
                            self.settings.history_enabled,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.settings.history_enabled = !this.settings.history_enabled;
                            this.save_settings();
                            cx.notify();
                        })),
                    )
                    .child(div().text_size(px(11.)).text_color(rgb(c.muted)).child(
                        "Local only · last 10,000 commands. No output recording. Leading-space commands are skipped. Your zsh history is independent.",
                    ))
                    .child(
                        self.button(
                            "clear-history",
                            if self.clear_armed {
                                "Click again to delete app history"
                            } else {
                                "Clear app history…"
                            },
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.clear_armed {
                                match this.history.clear() {
                                    Ok(()) => {
                                        this.refresh_history();
                                        this.status =
                                            "App history cleared (zsh history unchanged).".into();
                                    }
                                    Err(e) => this.status = e.to_string(),
                                }
                                this.clear_armed = false;
                            } else {
                                this.clear_armed = true;
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        self.button("org-settings", "Choose Org file…")
                            .on_click(cx.listener(|this, _, _, cx| this.choose_org(cx))),
                    )
                    .child(
                        self.button("config-folder", "Open app data folder ↗")
                            .on_click(cx.listener(|this, _, _, cx| {
                                match settings::data_dir() {
                                    Ok(p) => cx.reveal_path(&p),
                                    Err(e) => this.status = e.to_string(),
                                }
                                cx.notify();
                            })),
                    );
            }
        }
        content.into_any_element()
    }
}
