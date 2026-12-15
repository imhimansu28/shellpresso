//! Port Doctor UI. Snapshots are explicit; discovery never runs on the UI thread.
use super::*;
use crate::ports::{self, Identity, Listener, Root};
use std::sync::mpsc::{self, Receiver, TryRecvError};

type Update = Result<(Vec<Listener>, String)>;

#[derive(Default)]
pub(super) struct PortDoctor {
    pub(super) rows: Vec<Listener>,
    pub(super) message: String,
    receiver: Option<Receiver<Update>>,
    pub(super) inspected: Option<(Identity, String)>,
    pub(super) has_snapshot: bool,
    pub(super) confirming: bool,
}

impl PortDoctor {
    pub(super) fn busy(&self) -> bool {
        self.receiver.is_some()
    }

    fn start(&mut self, operation: impl FnOnce() -> Update + Send + 'static) {
        if self.busy() {
            return;
        }
        let (tx, rx) = mpsc::sync_channel(1);
        match std::thread::Builder::new()
            .name("port-doctor".into())
            .spawn(move || {
                let _ = tx.send(operation());
            }) {
            Ok(_) => {
                self.receiver = Some(rx);
                self.rows.clear();
                self.has_snapshot = false;
                self.message = "Checking local TCP listeners…".into();
            }
            Err(_) => self.message = "Could not start Port Doctor. Try Refresh.".into(),
        }
    }

    pub(super) fn poll(&mut self) -> bool {
        let Some(rx) = &self.receiver else {
            return false;
        };
        match rx.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                self.message = "Port scan stopped unexpectedly. Try Refresh.".into()
            }
            Ok(Err(error)) => self.message = error.to_string(),
            Ok(Ok((rows, message))) => {
                self.has_snapshot = true;
                self.rows = rows;
                self.message = message;
            }
        }
        self.receiver = None;
        true
    }
}

impl Workspace {
    pub(super) fn port_roots(&mut self) -> Vec<Root> {
        self.sessions
            .iter_mut()
            .filter_map(|session| {
                if session.exited {
                    return None;
                }
                if session.process.is_none() {
                    session.process = session
                        .bridge
                        .process_stamp()
                        .and_then(|(pid, stamp)| ports::session_identity(pid, stamp));
                }
                let identity = session.process?;
                (ports::identity(identity.pid) == Some(identity)).then(|| Root {
                    identity,
                    tab: session.id.clone(),
                })
            })
            .collect()
    }

    pub(super) fn refresh_ports(&mut self, cx: &mut Context<Self>) {
        if self.isolated {
            self.port_doctor.message = "Offline smoke fixture · live scanning disabled".into();
        } else if !self.port_doctor.busy() && !self.port_doctor.confirming {
            let roots = self.port_roots();
            self.port_doctor.start(move || {
                let rows = ports::scan(&roots)?;
                let message = format!(
                    "{} TCP listeners · snapshot · Refresh to update",
                    rows.len()
                );
                Ok((rows, message))
            });
        }
        cx.notify();
    }

    fn go_to_port_tab(&mut self, tab: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.sessions.iter().position(|s| s.id == tab && !s.exited) {
            self.close_drawer(window, cx);
            self.select_session(index, window, cx);
        } else {
            self.port_doctor.message = "That tab has closed. Refresh the port list.".into();
            cx.notify();
        }
    }

    fn stop_port(&mut self, row: Listener, window: &mut Window, cx: &mut Context<Self>) {
        if self.port_doctor.busy() || self.port_doctor.confirming || !row.stoppable {
            return;
        }
        self.port_doctor.confirming = true;
        let detail = format!(
            "Send SIGTERM to {} (PID {}) on {}? This stops the process, not just this port, and may interrupt requests or unsaved work. No force kill or automatic retry.",
            row.name, row.identity.pid, row.address
        );
        let response = window.prompt(
            PromptLevel::Warning,
            "Stop this development process?",
            Some(&detail),
            &["Cancel", "Stop process"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let accepted = response.await == Ok(1);
            let _ = this.update_in(cx, |this, _, cx| {
                this.port_doctor.confirming = false;
                if accepted && this.isolated {
                    this.port_doctor.message = "Offline smoke fixture · no signal sent".into();
                } else if accepted {
                    let roots = this.port_roots();
                    this.port_doctor.start(move || {
                        ports::terminate(&row, &roots)?;
                        // Do not claim a successful exit: a process can ignore SIGTERM.
                        let rows = ports::scan(&roots).map_err(|error| anyhow::anyhow!(
                            "SIGTERM sent, but rescan failed: {error}. Refresh to check the process."))?;
                        Ok((rows, "SIGTERM sent. Refresh to check whether the process has exited.".into()))
                    });
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn ports_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = self.settings.colors();
        let doctor = &self.port_doctor;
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
                            .text_size(px(11.))
                            .text_color(rgb(c.muted))
                            .child("Local TCP · your user only"),
                    )
                    .child(
                        self.icon_button("ports-refresh", Icon::Refresh, "Refresh", false)
                            .when(doctor.busy() || doctor.confirming, |button| {
                                button.opacity(0.4).cursor_default()
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.refresh_ports(cx))),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(c.muted))
                    .child(doctor.message.clone()),
            );
        let rows: Vec<_> = doctor
            .rows
            .iter()
            .filter(|row| row.matches(&self.search.query))
            .collect();
        if doctor.has_snapshot && !doctor.busy() && rows.is_empty() {
            panel = panel.child(div().py_3().child(if self.search.query.trim().is_empty() {
                "No listeners in this snapshot. Start your dev server, then Refresh."
            } else {
                "No ports match this filter."
            }));
        }
        for (index, row) in rows.into_iter().enumerate() {
            let live_tab = row
                .tab
                .as_ref()
                .and_then(|id| self.sessions.iter().find(|s| &s.id == id && !s.exited));
            let location = live_tab
                .map(|s| format!("Tab · {}", session_name(&s.cwd, &s.label, None)))
                .unwrap_or_else(|| "External / unassociated process".into());
            let key = (row.identity, row.address.clone());
            let expanded = doctor.inspected.as_ref() == Some(&key);
            let mut item = div()
                .flex()
                .flex_col()
                .gap_1()
                .py_2()
                .border_b_1()
                .border_color(rgb(c.line))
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
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(c.accent))
                                .child(format!(":{}  {}", row.port, row.name)),
                        )
                        .child(
                            self.button(
                                ("port-inspect", index),
                                if expanded { "Less" } else { "Inspect" },
                            )
                            .aria_expanded(expanded)
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.port_doctor.inspected =
                                        if expanded { None } else { Some(key.clone()) };
                                    cx.notify();
                                },
                            )),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(c.muted))
                        .child(format!(
                            "{} · {} · PID {}",
                            row.address,
                            if row.ipv6 { "IPv6" } else { "IPv4" },
                            row.identity.pid
                        )),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(c.muted))
                        .child(location),
                );
            if expanded {
                item = item
                    .child(div().text_size(px(11.)).child(format!(
                            "Working directory: {}",
                            row.cwd
                                .as_deref()
                                .unwrap_or("Unavailable (process exited or access restricted)")
                        )))
                    .child(div().text_size(px(10.)).text_color(rgb(c.muted)).child(
                        "Open HTTP is for web servers; TCP alone does not identify the protocol.",
                    ));
            }
            let mut actions = div().flex().flex_wrap().gap_1();
            if let Some(url) = row.http_url() {
                actions = actions.child(self.button(("port-http", index), "Open HTTP").on_click(
                    cx.listener(move |this, _, _, cx| {
                        if !this.isolated {
                            cx.open_url(&url);
                        }
                    }),
                ));
            }
            if let Some(tab) = live_tab.map(|s| s.id.clone()) {
                actions =
                    actions.child(self.button(("port-tab", index), "Go to tab").on_click(
                        cx.listener(move |this, _, w, cx| this.go_to_port_tab(&tab, w, cx)),
                    ));
            }
            let stoppable = row.stoppable && live_tab.is_some() && !doctor.confirming;
            let row = row.clone();
            actions = actions.child(self.button(("port-stop", index), "Stop…")
                .aria_label(if stoppable { "Confirm stopping process" } else { "Stop unavailable: only child processes of open terminal tabs can be stopped" })
                .when(!stoppable, |button| button.opacity(0.4).cursor_default())
                .on_click(cx.listener(move |this, _, w, cx| {
                    if stoppable { this.stop_port(row.clone(), w, cx); }
                })));
            panel = panel.child(item.child(actions));
        }
        panel.child(div().mt_2().text_size(px(10.)).text_color(rgb(c.muted))
            .child("Stop is limited to verified children of open tabs. External services and terminal shells are protected. No sudo, force kill, UDP or remote/container discovery."))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::PortDoctor;
    use std::{
        sync::mpsc,
        time::{Duration, Instant},
    };

    #[test]
    fn scan_state_is_single_flight_and_recovers_from_errors() {
        let mut doctor = PortDoctor::default();
        let (tx, rx) = mpsc::sync_channel(1);
        doctor.start(move || {
            rx.recv()?;
            Ok((vec![], "Empty snapshot".into()))
        });
        doctor.start(|| panic!("a second scan must not start"));
        assert!(doctor.busy());
        assert!(!doctor.poll());
        tx.send(()).unwrap();
        let wait = |doctor: &mut PortDoctor| {
            let deadline = Instant::now() + Duration::from_secs(3);
            while !doctor.poll() {
                assert!(Instant::now() < deadline, "worker failed to respond");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait(&mut doctor);
        assert!(doctor.has_snapshot && !doctor.busy());
        assert_eq!(doctor.message, "Empty snapshot");
        doctor.start(|| anyhow::bail!("Fixture scan failed"));
        assert!(!doctor.has_snapshot);
        wait(&mut doctor);
        assert!(!doctor.busy() && !doctor.has_snapshot);
        assert_eq!(doctor.message, "Fixture scan failed");
        let (tx, rx) = mpsc::sync_channel(1);
        doctor.receiver = Some(rx);
        drop(tx);
        assert!(doctor.poll() && !doctor.busy());
        assert!(doctor.message.contains("unexpectedly"));
    }
}
