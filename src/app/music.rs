//! Spotify mini-player and drawer UI.
use super::*;

pub(super) struct MusicState {
    pub(super) client: spotify::Spotify,
    pub(super) connected: bool,
    pub(super) query: String,
    pub(super) search: Option<(String, Vec<spotify::Track>)>,
    pub(super) busy: bool,
    // Keep explicit opt-out authoritative while queued work finishes or cleanup fails.
    pub(super) disconnect_pending: bool,
    pub(super) status: String,
    pub(super) error: bool,
    pub(super) playback: Option<spotify::Playback>,
    pub(super) retry: Option<(Instant, Duration)>,
}

impl MusicState {
    pub(super) fn new(isolated: bool) -> Self {
        Self {
            client: spotify::Spotify::new(isolated),
            connected: false,
            query: String::new(),
            search: None,
            busy: false,
            disconnect_pending: false,
            status: "Connect your Spotify Premium account.".into(),
            error: false,
            playback: None,
            retry: None,
        }
    }

    pub(super) fn retry_remaining(&self) -> Option<Duration> {
        self.retry
            .and_then(|(start, delay)| delay.checked_sub(start.elapsed()))
            .filter(|delay| !delay.is_zero())
    }

    /// True when no Spotify request, disconnect cleanup, or rate-limit cooldown is active.
    pub(super) fn is_ready(&self) -> bool {
        !self.busy && !self.disconnect_pending && self.retry_remaining().is_none()
    }
}

impl Workspace {
    pub(super) fn music_request(&mut self, command: MusicCommand, cx: &mut Context<Self>) {
        if matches!(command, MusicCommand::Disconnect { .. }) {
            self.begin_music_disconnect();
        } else if self.music.disconnect_pending {
            return;
        }
        if matches!(
            command,
            MusicCommand::Toggle { .. }
                | MusicCommand::Next
                | MusicCommand::Previous
                | MusicCommand::Volume(_)
                | MusicCommand::Seek(_)
        ) && !self.music.playback.as_ref().is_some_and(|p| p.can_control)
        {
            self.music.status =
                "Choose an active Spotify device that allows playback controls.".into();
            cx.notify();
            return;
        }
        if !self.music.is_ready() && !matches!(command, MusicCommand::Disconnect { .. }) {
            return;
        }
        let status_override = match &command {
            MusicCommand::Search { .. } => Some("Searching Spotify…"),
            MusicCommand::Refresh => Some("Refreshing Spotify playback…"),
            MusicCommand::Restore { .. } => Some("Checking saved Spotify login…"),
            _ => None,
        };
        match self.music.client.send(command) {
            Ok(()) => {
                self.music.busy = true;
                if let Some(status) = status_override {
                    self.music.status = status.into();
                }
            }
            Err(error) => {
                self.music.error = true;
                self.music.status = error;
            }
        }
        cx.notify();
    }

    pub(super) fn sync_music(&mut self, cx: &mut Context<Self>) {
        // Explicit user-triggered sync only; ignore if disconnecting, busy, or cooling down.
        if !self.music.is_ready() {
            return;
        }
        if self.music.connected {
            self.music_request(MusicCommand::Refresh, cx);
        } else if self.settings.spotify_enabled {
            self.music_request(
                MusicCommand::Restore {
                    client_id: self.settings.spotify_client_id.clone(),
                },
                cx,
            );
        }
    }

    pub(super) fn search_music(&mut self, cx: &mut Context<Self>) {
        let query = self.music.query.trim().to_owned();
        if self.music.connected && !query.is_empty() {
            self.music_request(MusicCommand::Search { query }, cx);
        }
    }

    pub(super) fn begin_music_disconnect(&mut self) {
        self.music.disconnect_pending = true;
        self.settings.spotify_enabled = false;
        self.music.connected = false;
        self.music.query.clear();
        self.music.search = None;
        self.music.playback = None;
        self.music.retry = None;
        self.music.error = false;
        self.music.status = "Stopping Spotify and removing saved credentials…".into();
        self.save_settings();
    }

    pub(super) fn connect_music(&mut self, cx: &mut Context<Self>) {
        if !self.music.is_ready() {
            return;
        }
        let client_id = self.search.query.trim();
        if !spotify::valid_client_id(client_id) {
            self.music.status = "Paste the 32-character Client ID from your Spotify developer app—not a password, token or client secret.".into();
            cx.notify();
            return;
        }
        self.settings.spotify_client_id = client_id.to_owned();
        self.music.status = "Opening Spotify in your browser…".into();
        self.music_request(
            MusicCommand::Connect {
                client_id: client_id.into(),
            },
            cx,
        );
    }

    pub(super) fn apply_music_event(&mut self, event: MusicEvent) {
        if self.music.disconnect_pending
            && matches!(
                event,
                MusicEvent::Connecting { .. }
                    | MusicEvent::Connected
                    | MusicEvent::Playback(_)
                    | MusicEvent::SearchResults { .. }
            )
        {
            return;
        }
        self.music.error = matches!(event, MusicEvent::Error { .. });
        self.music.retry = None;
        match event {
            MusicEvent::Connecting { browser } => {
                self.music.busy = true;
                self.music.status = if browser {
                    "Approve access in your browser. You can cancel below."
                } else {
                    "Restoring your saved Spotify login…"
                }
                .into();
            }
            MusicEvent::Connected => {
                self.music.connected = true;
                self.music.busy = false;
                // Show the mini-player after a first connection only. A startup
                // restore must not undo the user's "Hide mini-player" choice.
                if !self.settings.spotify_enabled {
                    self.settings.music_visible = true;
                }
                self.settings.spotify_enabled = true;
                self.music.status = "Connected. Playback stays on your Spotify device.".into();
                self.save_settings();
            }
            MusicEvent::Playback(playback) => {
                // Playback only arrives with valid credentials, including after
                // a startup restore that first failed on the network.
                self.music.connected = true;
                self.music.playback = playback;
                self.music.busy = false;
                self.music.status = if self.music.playback.is_some() {
                    "Connected. Playback stays on your Spotify device."
                } else {
                    "No active playback. Open Spotify on a device and start a track, then refresh."
                }
                .into();
            }
            MusicEvent::SearchResults { query, tracks } => {
                self.music.busy = false;
                if self.music.connected && query == self.music.query.trim() {
                    self.music.search = Some((query, tracks));
                }
                self.music.status = "Connected. Playback stays on your Spotify device.".into();
            }
            MusicEvent::Stopped => self.begin_music_disconnect(),
            MusicEvent::Disconnected { removed } => {
                self.music.disconnect_pending = false;
                self.music.connected = false;
                self.music.query.clear();
                self.music.search = None;
                self.music.busy = false;
                self.music.playback = None;
                self.settings.spotify_enabled = false;
                self.music.status = if removed {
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
                self.music.busy = false;
                self.music.status = message;
                if !self.music.disconnect_pending {
                    self.music.retry = retry_after.map(|delay| (Instant::now(), delay));
                }
            }
        }
    }

    /// Drains completed Spotify worker events. Never polls or retries automatically.
    pub(super) fn poll_music(&mut self) -> bool {
        let events = self.music.client.drain();
        let changed = !events.is_empty();
        for event in events {
            self.apply_music_event(event);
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
        let enabled =
            self.music.is_ready() && self.music.playback.as_ref().is_some_and(|p| p.can_control);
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

    pub(super) fn music_summary(&self) -> (String, String) {
        if self.music.error {
            return ("Spotify needs attention".into(), self.music.status.clone());
        }
        if let Some(p) = &self.music.playback {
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
        let title = if self.music.busy {
            "Fetching Spotify playback…"
        } else if self.music.connected {
            "No active playback"
        } else if self.settings.spotify_enabled {
            "Spotify (idle)"
        } else {
            "Connect Spotify"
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
            .when(
                !self.music.connected && self.settings.spotify_enabled,
                |d| {
                    let can_sync = self.music.is_ready();
                    d.child(
                        self.icon_button("music-bar-sync", Icon::Refresh, "", false)
                            .min_h(px(26.))
                            .py(px(2.))
                            .px(px(7.))
                            .aria_label("Sync Spotify playback")
                            .when(!can_sync, |b| b.opacity(0.4))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if can_sync {
                                    this.sync_music(cx);
                                }
                            })),
                    )
                },
            )
            .when(self.music.connected, |d| {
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

    pub(super) fn music_panel(&self, cx: &mut Context<Self>) -> AnyElement {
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
                    .child(self.music.status.clone()),
            );
        if let Some(remaining) = self.music.retry_remaining() {
            panel = panel.child(div().text_size(px(11.)).child(format!(
                "Spotify rate limit: wait {}s before refreshing again.",
                remaining.as_secs().saturating_add(1)
            )));
        }
        if self.music.connected {
            let available = self.music.is_ready();
            panel = panel.child(
                self.button("music-search", "Search songs (Enter)")
                    .aria_label("Search Spotify songs")
                    .when(!available || self.music.query.trim().is_empty(), |button| {
                        button.opacity(0.45)
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.search_music(cx))),
            );
            if let Some((_, tracks)) = self
                .music
                .search
                .as_ref()
                .filter(|(query, _)| query == self.music.query.trim())
            {
                if tracks.is_empty() {
                    panel = panel.child(
                        div()
                            .text_color(rgb(c.muted))
                            .child("No songs found. Try another song or artist."),
                    );
                }
                for (index, track) in tracks.iter().enumerate() {
                    let uri = track.uri.clone();
                    let enabled = available
                        && track.playable
                        && self.music.playback.as_ref().is_none_or(|p| p.can_control);
                    let url = format!(
                        "https://open.spotify.com/track/{}",
                        track.uri.trim_start_matches("spotify:track:")
                    );
                    panel = panel.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .py_1()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .id(("music-result", index))
                                            .truncate()
                                            .cursor_pointer()
                                            .child(track.title.clone())
                                            .on_click(move |_, _, cx| cx.open_url(&url)),
                                    )
                                    .child(
                                        div().text_size(px(11.)).text_color(rgb(c.muted)).child(
                                            format!(
                                                "{} · {}{}",
                                                track.artist,
                                                music_time(track.duration_ms),
                                                if track.playable {
                                                    ""
                                                } else {
                                                    " · Unavailable"
                                                }
                                            ),
                                        ),
                                    ),
                            )
                            .child(
                                self.icon_button(
                                    ("music-play-result", index),
                                    Icon::Play,
                                    "",
                                    false,
                                )
                                .aria_label(format!("Play {} by {}", track.title, track.artist))
                                .when(!enabled, |button| button.opacity(0.4))
                                .when(enabled, |button| {
                                    button.on_click(cx.listener(move |this, _, _, cx| {
                                        this.music_request(
                                            MusicCommand::PlayTrack { uri: uri.clone() },
                                            cx,
                                        );
                                    }))
                                }),
                            ),
                    );
                }
            }
            if let Some(playback) = &self.music.playback {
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
            let secondary_actions = div()
                .flex()
                .flex_col()
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(c.line))
                .overflow_hidden()
                .child(
                    self.icon_button(
                        "open-spotify-player",
                        Icon::Play,
                        "Open Spotify player ↗",
                        false,
                    )
                    .rounded_none()
                    .border_b_1()
                    .border_color(rgb(c.line))
                    .on_click(|_, _, cx| cx.open_url("https://open.spotify.com/")),
                )
                .child(
                    self.icon_button("music-refresh", Icon::Refresh, "Refresh playback", false)
                        .rounded_none()
                        .border_b_1()
                        .border_color(rgb(c.line))
                        .when(!available, |button| button.opacity(0.4))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if available {
                                this.sync_music(cx);
                            }
                        })),
                )
                .child(
                    self.icon_button(
                        "music-hide",
                        Icon::Minus,
                        if self.settings.music_visible {
                            "Hide mini-player"
                        } else {
                            "Show mini-player"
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
            panel = panel.child(secondary_actions);
        } else if !self.music.busy && !self.music.disconnect_pending {
            if self.settings.spotify_enabled {
                let can_sync = self.music.is_ready();
                panel = panel
                    .child(div().text_size(px(11.)).text_color(rgb(c.muted)).child(
                        "Manual mode: shellpresso does not poll or retry Spotify in the background.",
                    ))
                    .child(
                        self.icon_button(
                            "spotify-sync",
                            Icon::Refresh,
                            "Sync Spotify playback",
                            false,
                        )
                        .border_1()
                        .border_color(rgb(c.line))
                        .when(!can_sync, |button| button.opacity(0.4))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if can_sync {
                                this.sync_music(cx);
                            }
                        })),
                    );
            } else {
                panel = panel
                    .child("One-time setup: create a personal app in Spotify for Developers, enable Web API, then paste its Client ID above. No client secret is needed.")
                    .child(
                        self.button("spotify-dashboard", "Open Spotify developer dashboard ↗")
                            .on_click(|_, _, cx| cx.open_url("https://developer.spotify.com/dashboard")),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(c.muted))
                            .child("Add this exact redirect URI to that Spotify app:"),
                    )
                    .child(div().text_size(px(11.)).child(spotify::REDIRECT_URI))
                    .child(
                        self.button("spotify-copy-redirect", "Copy redirect URI")
                            .on_click(|_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    spotify::REDIRECT_URI.into(),
                                ))
                            }),
                    )
                    .child(
                        self.button("spotify-connect", "Connect Spotify Premium")
                            .on_click(cx.listener(|this, _, _, cx| this.connect_music(cx))),
                    )
                    .child(div().text_size(px(11.)).text_color(rgb(c.muted)).child(
                        "The app owner needs Premium. Add your Spotify account to the app's allowed users. Cmd+A clears the Client ID field.",
                    ));
            }
        }
        // A saved Client ID may still have a Keychain login left by a failed
        // deletion in an earlier launch, so removal stays reachable.
        if self.music.connected
            || self.music.busy
            || self.settings.spotify_enabled
            || self.music.disconnect_pending
            || !self.settings.spotify_client_id.is_empty()
        {
            panel = panel.child(
                self.icon_button(
                    "spotify-disconnect",
                    Icon::Close,
                    if self.music.busy {
                        "Cancel / disconnect"
                    } else if self.music.disconnect_pending {
                        "Retry removing saved credentials"
                    } else if self.music.connected || self.settings.spotify_enabled {
                        "Disconnect Spotify"
                    } else {
                        "Remove saved Spotify login"
                    },
                    false,
                )
                .border_1()
                .border_color(rgb(c.line))
                .text_color(rgb(c.palette[1]))
                .on_click(cx.listener(|this, _, _, cx| {
                    let client_id = this.settings.spotify_client_id.clone();
                    this.music_request(MusicCommand::Disconnect { client_id }, cx)
                })),
            );
        }
        panel
            .child(div().mt_2().text_size(px(10.)).text_color(rgb(c.muted)).child(
                "Spotify is optional. Credentials stay in macOS Keychain; terminal commands and tasks are never sent to Spotify. This is a remote control, not an audio player or downloader.",
            ))
            .into_any_element()
    }
}

pub(super) fn music_time(milliseconds: u64) -> String {
    let seconds = milliseconds / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::{MusicState, music_time};
    use std::time::{Duration, Instant};

    #[test]
    fn music_time_formats_minutes_and_seconds() {
        assert_eq!(music_time(185_200), "3:05");
        assert_eq!(music_time(0), "0:00");
    }

    #[test]
    fn retry_cooldown_expires_without_auto_polling() {
        let mut state = MusicState::new(true);
        assert!(state.retry_remaining().is_none());
        assert!(state.is_ready());
        state.busy = true;
        assert!(!state.is_ready());
        state.busy = false;
        state.disconnect_pending = true;
        assert!(!state.is_ready());
        state.disconnect_pending = false;
        state.retry = Some((Instant::now(), Duration::from_secs(30)));
        assert!(state.retry_remaining().is_some());
        assert!(!state.is_ready());
        state.retry = Some((
            Instant::now() - Duration::from_secs(35),
            Duration::from_secs(30),
        ));
        assert!(state.retry_remaining().is_none());
        assert!(state.is_ready());
        state.retry = Some((Instant::now(), Duration::ZERO));
        assert!(state.retry_remaining().is_none());
        assert!(state.is_ready());
    }
}
