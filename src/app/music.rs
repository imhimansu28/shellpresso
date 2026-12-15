//! Zero-config local `Spotify.app` mini-player and drawer UI.
use super::*;

pub(super) struct MusicState {
    pub(super) client: spotify::Spotify,
    pub(super) running: bool,
    pub(super) busy: bool,
    pub(super) error: bool,
    pub(super) status: String,
    pub(super) playback: Option<spotify::Playback>,
}

impl MusicState {
    pub(super) fn new(isolated: bool) -> Self {
        Self {
            client: spotify::Spotify::new(isolated),
            running: false,
            busy: false,
            error: false,
            status: "Controls your local macOS Spotify.app with no account login or API setup."
                .into(),
            playback: None,
        }
    }

    pub(super) fn is_ready(&self) -> bool {
        !self.busy
    }
}

impl Workspace {
    pub(super) fn enable_music(&mut self, cx: &mut Context<Self>) {
        if !self.settings.spotify_enabled {
            self.settings.spotify_enabled = true;
            self.settings.music_visible = true;
            self.save_settings();
        }
        self.sync_music(cx);
    }

    pub(super) fn disable_music(&mut self, cx: &mut Context<Self>) {
        self.settings.spotify_enabled = false;
        self.settings.music_visible = false;
        self.music.running = false;
        self.music.busy = false;
        self.music.error = false;
        self.music.playback = None;
        self.music.status =
            "Spotify controls are off. Enable anytime to control local Spotify.app.".into();
        self.save_settings();
        cx.notify();
    }

    pub(super) fn music_request(&mut self, command: MusicCommand, cx: &mut Context<Self>) {
        if !self.music.is_ready() {
            return;
        }
        match self.music.client.send(command) {
            Ok(()) => {
                self.music.busy = true;
                self.music.error = false;
            }
            Err(error) => {
                self.music.error = true;
                self.music.status = error;
            }
        }
        cx.notify();
    }

    pub(super) fn sync_music(&mut self, cx: &mut Context<Self>) {
        if self.settings.spotify_enabled && self.music.is_ready() {
            self.music_request(MusicCommand::Refresh, cx);
        }
    }

    pub(super) fn poll_music(&mut self) -> bool {
        let events = self.music.client.drain();
        let changed = !events.is_empty();
        for event in events {
            self.music.busy = false;
            match event {
                MusicEvent::Status { running, playback } => {
                    self.music.error = false;
                    self.music.running = running;
                    self.music.playback = playback;
                    self.music.status = if !running {
                        "Spotify.app is not running on this Mac.".into()
                    } else if self.music.playback.is_some() {
                        "Controlling local Spotify.app.".into()
                    } else {
                        "Spotify.app is open with no active track.".into()
                    };
                }
                MusicEvent::Error(message) => {
                    self.music.error = true;
                    self.music.status = message;
                }
            }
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
        let enabled = self.music.is_ready();
        self.icon_button(id, icon, "", false)
            .min_h(px(26.))
            .py(px(2.))
            .px(px(6.))
            .aria_label(label)
            .when(!enabled, |d| d.opacity(0.4))
            .on_click(cx.listener(move |this, _, _, cx| {
                if enabled {
                    this.music_request(command, cx);
                }
            }))
    }

    pub(super) fn music_summary(&self) -> (String, String) {
        if self.music.error {
            return ("Spotify needs permission".into(), self.music.status.clone());
        }
        if let Some(p) = &self.music.playback {
            let state = if p.playing { "Playing" } else { "Paused" };
            let detail = if p.artist.is_empty() {
                state.to_owned()
            } else {
                format!("{} · {state}", p.artist)
            };
            return (p.title.clone(), detail);
        }
        let title = if self.music.busy {
            "Checking Spotify…"
        } else if !self.settings.spotify_enabled {
            "Enable Spotify"
        } else if self.music.running {
            "No track playing"
        } else {
            "Spotify (idle)"
        };
        (title.into(), self.music.status.clone())
    }

    pub(super) fn music_bar(&self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let (title, detail) = self.music_summary();
        let c = self.settings.colors();
        let playing = self.music.playback.as_ref().is_some_and(|p| p.playing);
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
                    .aria_label(format!("Spotify: {title}. {detail}. Open Spotify drawer"))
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
            .child(self.music_button(
                "music-bar-prev",
                Icon::Previous,
                "Spotify previous track",
                MusicCommand::Previous,
                cx,
            ))
            .child(self.music_button(
                "music-bar-toggle",
                if playing { Icon::Pause } else { Icon::Play },
                "Spotify play/pause",
                MusicCommand::Toggle,
                cx,
            ))
            .child(self.music_button(
                "music-bar-next",
                Icon::Next,
                "Spotify next track",
                MusicCommand::Next,
                cx,
            ))
            .into_any_element()
    }

    pub(super) fn music_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = self.settings.colors();
        let ready = self.music.is_ready();
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().py(px(10.)).child(crate::icons::spotify_brand(true)))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(if self.music.error {
                        rgb(c.palette[1])
                    } else {
                        rgb(c.muted)
                    })
                    .child(self.music.status.clone()),
            );

        if !self.settings.spotify_enabled {
            return panel
                .child(
                    self.button("spotify-enable", "Enable local Spotify controls")
                        .on_click(cx.listener(|this, _, _, cx| this.enable_music(cx))),
                )
                .child(
                    div().mt_1().text_size(px(11.)).text_color(rgb(c.muted)).child(
                        "No Spotify Developer Client ID, OAuth login, or network polling required—controls the Spotify desktop app directly on your Mac.",
                    ),
                )
                .into_any_element();
        }

        if let Some(playback) = &self.music.playback {
            let playing = playback.playing;
            panel = panel
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(playback.title.clone()),
                )
                .when(!playback.artist.is_empty(), |d| {
                    d.child(
                        div()
                            .text_color(rgb(c.muted))
                            .child(playback.artist.clone()),
                    )
                })
                .when(!playback.album.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(c.muted))
                            .child(playback.album.clone()),
                    )
                })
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
                            MusicCommand::Toggle,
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
        }

        let actions = div()
            .flex()
            .flex_col()
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(c.line))
            .overflow_hidden()
            .child(
                self.icon_button("open-spotify-app", Icon::Play, "Open Spotify.app", false)
                    .rounded_none()
                    .border_b_1()
                    .border_color(rgb(c.line))
                    .when(!ready, |b| b.opacity(0.4))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if ready {
                            this.music_request(MusicCommand::OpenApp, cx);
                        }
                    })),
            )
            .child(
                self.icon_button("music-refresh", Icon::Refresh, "Refresh track info", false)
                    .rounded_none()
                    .border_b_1()
                    .border_color(rgb(c.line))
                    .when(!ready, |b| b.opacity(0.4))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if ready {
                            this.sync_music(cx);
                        }
                    })),
            )
            .child(
                self.icon_button(
                    "music-hide",
                    Icon::Minus,
                    if self.settings.music_visible {
                        "Hide header mini-player"
                    } else {
                        "Show header mini-player"
                    },
                    false,
                )
                .rounded_none()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.settings.music_visible = !this.settings.music_visible;
                    this.save_settings();
                    cx.notify();
                })),
            );

        panel
            .child(actions)
            .child(
                self.icon_button(
                    "spotify-disable",
                    Icon::Close,
                    "Turn off Spotify controls",
                    false,
                )
                .border_1()
                .border_color(rgb(c.line))
                .text_color(rgb(c.palette[1]))
                .on_click(cx.listener(|this, _, _, cx| this.disable_music(cx))),
            )
            .child(
                div().mt_2().text_size(px(10.)).text_color(rgb(c.muted)).child(
                    "Local macOS AppleEvents only—zero network calls, tokens, or background polling.",
                ),
            )
            .into_any_element()
    }
}
