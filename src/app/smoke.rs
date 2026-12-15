//! Packaged-app end-to-end smoke journey (`--smoke-test`), gated behind the
//! `smoke-test` Cargo feature and isolated inside `scripts/smoke.sh`'s `/tmp` sandbox.
use super::*;

pub(super) fn start_smoke(view: &Entity<Workspace>, window: &mut Window, cx: &mut App) {
    let saved_clipboard = cx.read_from_clipboard();
    let view = view.downgrade();
    window
        .spawn(cx, async move |cx| {
            let result = run_smoke_journey(&view, cx).await;
            let report = match &result {
                Ok(()) => "PASS: native Metal rendering, real zsh PTY, daily quote 10 AM rollover, Org tasks & file menu, 12 sidebar resizes without prompt duplication, command timing/exit, native copy/paste/OSC 52, minimal Cmd+F terminal find, safely quoted file drops, split view & collapsed-group partner selection, 16-tab limit & Cmd+1..9 jumping, background failure indicators, tab rearranging & multi-tab groups, zoom shortcuts (Cmd+=/Cmd+-/Cmd+0), Cmd+K palette, Cmd+P Git & Projects drawer, grouped Settings persistence, zero-config offline Spotify fixture, and auto-close on final shell exit.".to_owned(),
                Err(e) => format!("FAIL: {e:#}"),
            };

            let _ = view.update_in(cx, |_, _, cx| {
                let text = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .unwrap_or_default();
                if text == "shellpresso-osc52"
                    || text.contains("clipboard smoke OK")
                    || text.contains("shellpresso smoke OK")
                    || text.contains("SPR-PROMPT")
                    || text.contains("daily tasks ' notes.org")
                {
                    cx.write_to_clipboard(
                        saved_clipboard.unwrap_or_else(|| ClipboardItem::new_string(String::new())),
                    );
                }
            });

            eprintln!("{report}");
            if let Ok(dir) = settings::data_dir() {
                let _ = fs::write(dir.join("smoke-result.txt"), &report);
            }
            cx.background_executor().timer(Duration::from_secs(1)).await;

            if result.is_ok() {
                // Final shell exit must close the window automatically without remove_window().
                let _ = view.update_in(cx, |this, _, cx| {
                    for session in &this.sessions {
                        session.terminal.update(cx, |t, _| {
                            let _ = t.insert_text("exit");
                            t.send_enter();
                        });
                    }
                });
                cx.background_executor().timer(Duration::from_secs(5)).await;
                if let Ok(dir) = settings::data_dir() {
                    let _ = fs::write(
                        dir.join("smoke-result.txt"),
                        "FAIL: last shell exit did not close the window",
                    );
                }
            }
            let _ = view.update_in(cx, |this, window, cx| {
                this.allow_close = true;
                window.remove_window();
                cx.quit();
            });
        })
        .detach();
}

async fn smoke_wait(
    cx: &mut AsyncWindowContext,
    timeout: Duration,
    label: &str,
    mut check: impl FnMut(&mut AsyncWindowContext) -> Result<bool>,
) -> Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        if check(cx)? {
            return Ok(());
        }
        anyhow::ensure!(Instant::now() < deadline, "timed out waiting for {label}");
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
}

fn read_terminal_text(
    view: &WeakEntity<Workspace>,
    index: usize,
    cx: &mut AsyncWindowContext,
) -> Result<String> {
    view.update_in(cx, |this, _, cx| {
        this.sessions[index].terminal.update(cx, |t, _| {
            t.action("select_all");
            t.action("copy_to_clipboard");
        });
        Ok(cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default())
    })?
}

async fn run_smoke_journey(
    view: &WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    // 1. Wait for real interactive zsh to draw its first prompt.
    smoke_wait(cx, Duration::from_secs(20), "first zsh prompt", |cx| {
        let alive = view.update_in(cx, |this, _, cx| {
            this.sessions[0].terminal.read(cx).is_alive()
        })?;
        if !alive {
            return Ok(false);
        }
        Ok(read_terminal_text(view, 0, cx)?.contains("SPR-PROMPT"))
    })
    .await?;

    // 2. Daily quote caching & 10:00 AM local rollover.
    view.update_in(cx, |this, _, _| -> Result<()> {
        let now = chrono::Local::now().naive_local();
        let original = this
            .daily_quote
            .clone()
            .context("Daily quote missing on startup")?;
        this.refresh_daily_quote(now);
        anyhow::ensure!(
            this.daily_quote == Some(original.clone()),
            "same-period quote changed"
        );
        let next_day = original.0.succ_opt().context("invalid fixture day")?;
        this.refresh_daily_quote(next_day.and_hms_opt(9, 59, 59).unwrap());
        anyhow::ensure!(
            this.daily_quote == Some(original.clone()),
            "quote changed before 10 AM"
        );
        this.refresh_daily_quote(next_day.and_hms_opt(10, 0, 0).unwrap());
        anyhow::ensure!(
            this.daily_quote.as_ref().unwrap().1 != original.1,
            "10 AM did not advance quote"
        );
        this.refresh_daily_quote(now);
        anyhow::ensure!(
            this.daily_quote == Some(original),
            "cached period was not restored"
        );
        Ok(())
    })??;

    #[cfg(feature = "visual-check")]
    view.update_in(cx, |_, window, _| -> Result<()> {
        let image = window.render_to_image()?;
        let scale = window.scale_factor();
        let painted = image
            .enumerate_pixels()
            .filter(|(x, y, pixel)| {
                (*x as f32) >= 15. * scale
                    && (*x as f32) < 33. * scale
                    && (*y as f32) >= 11. * scale
                    && (*y as f32) < 29. * scale
                    && u32::from(pixel[0]) + u32::from(pixel[1]) + u32::from(pixel[2]) < 520
            })
            .count();
        anyhow::ensure!(painted > 15, "Tasks icon has no visible vector pixels");
        let y = (14. * scale) as u32;
        let fill = image.get_pixel(image.width() / 2, y);
        anyhow::ensure!(
            fill != image.get_pixel(image.width() / 2, 0),
            "quote highlight missing"
        );
        let matching: Vec<_> = (0..image.width())
            .filter(|&x| image.get_pixel(x, y) == fill)
            .collect();
        let left = *matching.first().context("quote highlight not painted")?;
        let right = *matching.last().unwrap();
        anyhow::ensure!(
            (left as f32 + right as f32 + 1. - image.width() as f32).abs() <= 2.,
            "quote is not centered in header"
        );
        image.save(settings::data_dir()?.join("ui-start.png"))?;
        Ok(())
    })??;

    #[cfg(feature = "visual-check")]
    smoke_task_style(view, cx).await?;
    smoke_task_file_menu(view, cx).await?;

    // 3. Stage pending command without running, resize sidebar 12x, verify prompt stability.
    let pending_command = format!(
        "printf 'shellpresso smoke OK\\n'; sleep 0.4; false # {}",
        "pending-input ".repeat(16).trim_end()
    );
    view.update_in(cx, |this, _, cx| -> Result<()> {
        anyhow::ensure!(
            this.tasks.doc.as_ref().is_some_and(|d| d.tasks.len() == 3),
            "Org fixture was not rendered"
        );
        this.sessions[0]
            .terminal
            .update(cx, |t, _| t.insert_text(&pending_command))
            .map_err(anyhow::Error::msg)?;
        Ok(())
    })??;

    for cycle in 0..12 {
        view.update_in(cx, |_, window, cx| {
            window.dispatch_action(Box::new(ToggleSidebar), cx)
        })?;
        cx.background_executor()
            .timer(Duration::from_millis(120))
            .await;
        let text = read_terminal_text(view, 0, cx)?;
        anyhow::ensure!(
            text.matches("SPR-PROMPT").count() == 1,
            "sidebar resize {cycle} duplicated/lost the prompt: {text:?}"
        );
        anyhow::ensure!(
            text.matches(pending_command.as_str()).count() == 1,
            "sidebar resize {cycle} lost/duplicated pending input: {text:?}"
        );
        anyhow::ensure!(
            view.update_in(cx, |this, _, _| this.sessions[0].last.is_none())?,
            "resize executed pending input"
        );
    }

    // 4. Watermark & live theme reload without restarting zsh.
    for (enabled, theme) in [(false, 0), (true, 2), (true, 6), (true, 0)] {
        view.update_in(cx, |this, _, cx| {
            this.settings.watermark_enabled = enabled;
            this.settings.theme = theme;
            this.apply_settings(cx);
        })?;
        cx.background_executor()
            .timer(Duration::from_millis(120))
            .await;
    }

    // 5. Execute command, verify running tab title, exit code, timing, and Metal frames.
    view.update_in(cx, |this, _, cx| {
        this.sessions[0].terminal.update(cx, |t, _| t.send_enter());
    })?;
    smoke_wait(cx, Duration::from_secs(5), "running tab title", |cx| {
        view.update_in(cx, |this, _, _| {
            let s = &this.sessions[0];
            Ok(s.running
                .as_deref()
                .is_some_and(|cmd| session_name(&s.cwd, &s.label, Some(cmd)) == "printf"))
        })?
    })
    .await?;

    smoke_wait(
        cx,
        Duration::from_secs(10),
        "foreground command completion",
        |cx| {
            view.update_in(cx, |this, _, _| {
                Ok(this.sessions[0].running.is_none() && this.sessions[0].last.is_some())
            })?
        },
    )
    .await?;

    view.update_in(cx, |this, window, cx| -> Result<()> {
        let last = this.sessions[0].last.context("missing command timing")?;
        anyhow::ensure!(
            last.exit_code == 1,
            "expected exit 1, got {}",
            last.exit_code
        );
        anyhow::ensure!(
            (0.20..5.0).contains(&last.duration),
            "unexpected command duration {}",
            last.duration
        );
        let frames = this.sessions[0]
            .terminal
            .update(cx, |t, _| t.rendered_frames());
        anyhow::ensure!(frames > 0, "Ghostty did not present a Metal frame");
        this.focus_terminal(window, cx);
        Ok(())
    })??;

    // 6. Native clipboard paste (`Cmd+V`) + OSC 52 copy from terminal apps.
    view.update_in(cx, |_, _, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(
            "printf 'clipboard smoke OK\\n'".into(),
        ));
    })?;
    smoke_key(cx, "cmd-v", None)?;
    cx.background_executor()
        .timer(Duration::from_millis(150))
        .await;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| this.sessions[0].last.map(|l| l.exit_code))? == Some(1),
        "single-line paste executed without Enter"
    );
    view.update_in(cx, |this, _, cx| {
        this.sessions[0].terminal.update(cx, |t, _| t.send_enter());
    })?;
    smoke_wait(
        cx,
        Duration::from_secs(5),
        "clipboard command exit 0",
        |cx| {
            view.update_in(cx, |this, _, _| {
                this.sessions[0].last.is_some_and(|l| l.exit_code == 0)
            })
        },
    )
    .await?;

    view.update_in(cx, |this, _, cx| -> Result<()> {
        this.sessions[0]
            .terminal
            .update(cx, |t, _| {
                t.insert_text(r" printf '\033]52;c;c2hlbGxwcmVzc28tb3NjNTI=\a'")?;
                t.send_enter();
                Ok::<_, String>(())
            })
            .map_err(anyhow::Error::msg)
    })??;
    smoke_wait(cx, Duration::from_secs(5), "OSC 52 clipboard copy", |cx| {
        let copied = view.update_in(cx, |_, _, cx| {
            cx.read_from_clipboard().and_then(|item| item.text())
        })?;
        Ok(copied.as_deref() == Some("shellpresso-osc52"))
    })
    .await?;

    // 7. Minimal `Cmd+F` Find in Terminal + match navigation + query preservation across tabs.
    smoke_key(cx, "cmd-f", None)?;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| this.drawer == Some(Drawer::Find))?,
        "Cmd+F did not open Find in terminal drawer"
    );
    for ch in "smoke".chars() {
        smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?;
    }
    let first = view.update_in(cx, |this, _, _| this.sessions[0].terminal.clone())?;
    smoke_search_status(cx, &first, |(total, _)| total.is_some_and(|n| n >= 2)).await?;
    smoke_key(cx, "enter", Some("\n"))?;
    let (_, selected) =
        smoke_search_status(cx, &first, |(total, sel)| total.is_some() && sel.is_some()).await?;
    #[cfg(feature = "visual-check")]
    view.update_in(cx, |this, window, cx| -> Result<()> {
        window
            .render_to_image()?
            .save(settings::data_dir()?.join("ui-search.png"))?;
        this.sessions[0].terminal.update(cx, |t, _| {
            t.save_frame(&settings::data_dir()?.join("ui-search-terminal.png"))
        })?;
        Ok(())
    })??;
    smoke_key(cx, "enter", Some("\n"))?;
    smoke_search_status(cx, &first, |(_, cur)| cur.is_some() && cur != selected).await?;
    smoke_key(cx, "shift-enter", Some("\n"))?;
    smoke_search_status(cx, &first, |(_, cur)| cur == selected).await?;
    smoke_key(cx, "escape", None)?;
    smoke_search_status(cx, &first, |state| state == (None, None)).await?;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| this.find_query == "smoke"
            && this.drawer.is_none())?,
        "closing Find did not preserve find_query or dismiss drawer"
    );
    drop(first);

    // 8. Safely quoted file drop without auto-execution.
    let dropped = settings::data_dir()?.join("drop 'quoted file.txt");
    fs::write(&dropped, "fixture")?;
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        let position = point(window.viewport_size().width - px(100.), px(200.));
        window.dispatch_event(
            PlatformInput::FileDrop(FileDropEvent::Entered {
                position,
                paths: ExternalPaths(vec![dropped.clone()].into()),
            }),
            cx,
        );
    })?;
    cx.background_executor()
        .timer(Duration::from_millis(150))
        .await;
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        let position = point(window.viewport_size().width - px(100.), px(200.));
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                position,
                button: MouseButton::Left,
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
            cx,
        );
        window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Ended), cx);
    })?;
    cx.background_executor()
        .timer(Duration::from_millis(200))
        .await;
    let dropped_screen = read_terminal_text(view, 0, cx)?;
    anyhow::ensure!(
        dropped_screen.contains(&crate::shell::quote(&dropped.to_string_lossy())),
        "file drop lost its safely quoted path: {dropped_screen:?}"
    );
    smoke_key(cx, "ctrl-u", None)?;

    // 9. Sessions, confirmation prompt, Tab Groups, Split View across collapsed groups, and Zoom.
    smoke_sessions_groups_and_zoom(view, cx).await?;

    // 10. Command Palette, Rename, Notifications, Git & Projects, Settings, and Zero-Config Spotify.
    smoke_drawers_and_spotify(view, cx).await?;

    // 11. Optional real Neovim TUI & dedicated task editor save-refresh check.
    if let Some(nvim) = std::env::var_os("SHELLPRESSO_NVIM_BIN") {
        smoke_neovim(view, cx, &nvim).await?;
    }

    // 12. Real shell exit removes only the exiting tab and preserves focus on survivor.
    let (survivor, exiting) = view.update_in(cx, |this, window, cx| -> Result<_> {
        let survivor = this.sessions[this.target].id.clone();
        this.add_session(None, window, cx)?;
        Ok((survivor, this.sessions[this.target].id.clone()))
    })??;
    smoke_wait(cx, Duration::from_secs(10), "second tab prompt", |cx| {
        let idx = view.update_in(cx, |this, _, _| this.target)?;
        Ok(read_terminal_text(view, idx, cx)?.contains("SPR-PROMPT"))
    })
    .await?;
    for ch in "exit".chars() {
        smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?;
    }
    smoke_key(cx, "enter", Some("\n"))?;
    smoke_wait(cx, Duration::from_secs(5), "exited tab removal", |cx| {
        view.update_in(cx, |this, _, _| {
            !this.sessions.iter().any(|s| s.id == exiting)
        })
    })
    .await?;
    view.update_in(cx, |this, window, cx| -> Result<()> {
        anyhow::ensure!(
            this.sessions.len() == 1
                && this.sessions[0].id == survivor
                && this.sessions[0].terminal.read(cx).is_focused(window),
            "shell exit closed or unfocused the surviving session"
        );
        Ok(())
    })??;

    Ok(())
}

async fn smoke_sessions_groups_and_zoom(
    view: &WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    let baseline_id = view.update_in(cx, |this, _, _| this.sessions[0].id.clone())?;
    smoke_key(cx, "cmd-t", None)?;
    smoke_key(cx, "cmd-t", None)?;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| this.sessions.len() == 3)?,
        "Cmd+T did not open 3 tabs"
    );

    // Background failure indicator clears on focus via Cmd+1..9.
    smoke_key(cx, "cmd-1", None)?;
    view.update_in(cx, |this, _, cx| {
        this.sessions[1].terminal.update(cx, |t, _| {
            let _ = t.insert_text("false");
            t.send_enter();
        });
    })?;
    smoke_wait(
        cx,
        Duration::from_secs(5),
        "background tab failure dot",
        |cx| view.update_in(cx, |this, _, _| this.sessions[1].unseen_failure == Some(1)),
    )
    .await?;
    smoke_key(cx, "cmd-2", None)?;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| this.sessions[1].unseen_failure.is_none())?,
        "focusing failed tab did not clear unseen_failure"
    );
    smoke_key(cx, "cmd-9", None)?;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| this.target == 2)?,
        "Cmd+9 did not jump to the last open tab"
    );

    // Multi-tab group creation, collapse, Split View skipping collapsed group, reorder, ungroup.
    let (id0, id1, id2) = view.update_in(cx, |this, _, _| {
        (
            this.sessions[0].id.clone(),
            this.sessions[1].id.clone(),
            this.sessions[2].id.clone(),
        )
    })?;
    smoke_key(cx, "cmd-shift-g", None)?;
    view.update_in(cx, |this, _, cx| {
        this.tab_groups.selected_tabs.clear();
        this.tab_groups.selected_tabs.insert(id1.clone());
        cx.notify();
    })?;
    for ch in "API".chars() {
        smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?;
    }
    smoke_key(cx, "enter", Some("\n"))?;
    let gid = view.update_in(cx, |this, _, _| this.tab_groups.groups[0].id)?;

    #[cfg(feature = "visual-check")]
    cx.update(|window, cx| -> Result<()> {
        window.draw(cx).clear(cx);
        window
            .render_to_image()?
            .save(settings::data_dir()?.join("ui-tab-groups.png"))?;
        Ok(())
    })??;

    // Focus tab 0, collapse group containing tab 1, then activate Split View (`Cmd+D`):
    // Split View must pair tab 0 with uncollapsed tab 2, NOT hidden tab 1!
    smoke_key(cx, "escape", None)?;
    smoke_key(cx, "cmd-1", None)?;
    view.update_in(cx, |this, window, cx| {
        this.toggle_group_collapsed(gid, window, cx);
    })?;
    smoke_key(cx, "cmd-d", None)?;
    view.update_in(cx, |this, _, _| -> Result<()> {
        anyhow::ensure!(
            this.split && this.split_partner() == Some(2),
            "Split View paired with a tab hidden inside a collapsed group: {:?}",
            this.split_partner()
        );
        Ok(())
    })??;
    smoke_key(cx, "cmd-d", None)?;

    // Cmd+2 into collapsed group auto-expands it; Ctrl+Cmd+Left reorders; ungroup preserves tabs.
    smoke_key(cx, "cmd-2", None)?;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| !this.tab_groups.groups[0].collapsed)?,
        "selecting grouped tab did not auto-expand its group"
    );
    view.update_in(cx, |this, window, cx| -> Result<()> {
        this.drop_tab_on_tab(&id2, &id1, window, cx);
        this.dissolve_group(gid, cx);
        anyhow::ensure!(
            this.tab_groups.groups.is_empty() && this.sessions.len() == 3,
            "ungrouping lost sessions"
        );
        let _ = id0;
        Ok(())
    })??;

    // Zoom shortcuts stay synchronized (`Cmd+=`, `Cmd+Shift+=`, `Cmd+-`, `Cmd+0`).
    for (key, expected) in [
        ("cmd-=", 13.),
        ("cmd-shift-=", 14.),
        ("cmd--", 13.),
        ("cmd-0", 12.),
    ] {
        smoke_key(cx, key, None)?;
        let actual = view.update_in(cx, |this, _, _| this.settings.font_size)?;
        anyhow::ensure!(
            (actual - expected).abs() < f32::EPSILON,
            "zoom shortcut {key} set font_size to {actual} instead of {expected}"
        );
    }

    // Close temporary tabs via deterministic confirmation prompt, keeping baseline tab 0.
    let answer = std::rc::Rc::new(std::cell::Cell::new(1));
    let response = answer.clone();
    cx.update(|_, cx| {
        cx.set_prompt_builder(move |_, _, _, _, handle, window, cx| {
            let prompt = cx.new(|cx| SmokePrompt(cx.focus_handle()));
            let result = handle.with_view(prompt.clone(), window, cx);
            let answer = response.get();
            cx.defer(move |cx| prompt.update(cx, |_, cx| cx.emit(PromptResponse(answer))));
            result
        })
    })?;

    while view.update_in(cx, |this, _, _| this.sessions.len() > 1)? {
        view.update_in(cx, |this, window, cx| {
            if let Some(pos) = this.sessions.iter().position(|s| s.id != baseline_id) {
                this.select_session(pos, window, cx);
            }
        })?;
        smoke_key(cx, "cmd-w", None)?;
        cx.background_executor()
            .timer(Duration::from_millis(200))
            .await;
    }
    answer.set(0);
    smoke_key(cx, "cmd-w", None)?;
    cx.background_executor()
        .timer(Duration::from_millis(150))
        .await;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| this.sessions.len() == 1
            && !this.confirming)?,
        "cancelling last-tab close failed"
    );
    cx.update(|_, cx| cx.reset_prompt_builder())?;
    Ok(())
}

async fn smoke_drawers_and_spotify(
    view: &WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    // 1. Command Palette (`Cmd+K`) -> Rename tab -> save & Escape cancel.
    smoke_key(cx, "cmd-k", None)?;
    for ch in "rename".chars() {
        smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?;
    }
    smoke_key(cx, "enter", Some("\n"))?;
    for ch in "Smoke tab".chars() {
        smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?;
    }
    smoke_key(cx, "enter", Some("\n"))?;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| {
            this.drawer.is_none() && this.sessions[this.target].label == "Smoke tab"
        })?,
        "palette rename did not save tab label"
    );

    // 2. Git & Projects (`Cmd+P`) offline guard + filter + open/reuse folder tab.
    let cwd0 = view.update_in(cx, |this, _, _| this.sessions[0].cwd.clone())?;
    let project_dir = settings::data_dir()?.join("proj 'dir");
    fs::create_dir_all(project_dir.join("src"))?;
    fs::write(project_dir.join("src/hello.rs"), "fn main() {}\n")?;
    smoke_key(cx, "cmd-p", None)?;
    view.update_in(cx, |this, _, cx| -> Result<()> {
        anyhow::ensure!(
            this.drawer == Some(Drawer::Git)
                && this.git_doctor.message.contains("live scanning disabled"),
            "Cmd+P did not open offline-guarded Git drawer"
        );
        this.git_doctor.snapshot = Some(crate::git::Snapshot {
            repo_root: Some(project_dir.clone()),
            branch: Some("feat/smoke".into()),
            ahead: 1,
            behind: 0,
            files: vec![crate::git::ChangedFile {
                status: "M".into(),
                rel_path: "src/hello.rs".into(),
                abs_path: project_dir.join("src/hello.rs"),
            }],
            projects: vec![crate::git::ProjectEntry {
                name: "home".into(),
                path: PathBuf::from(&cwd0),
                branch: None,
                is_worktree: false,
                org_candidate: None,
            }],
        });
        this.git_doctor.has_snapshot = true;
        cx.notify();
        Ok(())
    })??;
    for ch in "hello".chars() {
        smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?;
    }
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| this.git_items().len() == 1)?,
        "Git drawer filter did not match changed file"
    );
    smoke_key(cx, "escape", None)?;

    // 3. Zero-config local Spotify offline fixture (`Cmd+Shift+M` -> enable -> toggle/next/prev -> disable).
    smoke_key(cx, "cmd-shift-m", None)?;
    view.update_in(cx, |this, _, cx| this.enable_music(cx))?;
    smoke_wait(cx, Duration::from_secs(3), "Spotify fixture sync", |cx| {
        view.update_in(cx, |this, _, _| {
            this.music
                .playback
                .as_ref()
                .is_some_and(|p| p.title == "Fixture track (not live Spotify)")
        })
    })
    .await?;

    #[cfg(feature = "visual-check")]
    cx.update(|window, cx| -> Result<()> {
        window.draw(cx).clear(cx);
        window
            .render_to_image()?
            .save(settings::data_dir()?.join("ui-spotify-player-fixture.png"))?;
        Ok(())
    })??;

    view.update_in(cx, |this, _, cx| this.music_request(MusicCommand::Next, cx))?;
    smoke_wait(
        cx,
        Duration::from_secs(3),
        "Spotify fixture next track",
        |cx| {
            view.update_in(cx, |this, _, _| {
                this.music
                    .playback
                    .as_ref()
                    .is_some_and(|p| p.title == "Clean Compile" && p.playing)
            })
        },
    )
    .await?;
    view.update_in(cx, |this, _, cx| this.disable_music(cx))?;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| {
            !this.settings.spotify_enabled
                && !this.settings.music_visible
                && this.music.playback.is_none()
        })?,
        "disable_music did not turn off Spotify controls cleanly"
    );
    smoke_key(cx, "escape", None)?;

    // 4. Settings drawer persistence & Org sidebar auto-reload only while visible.
    view.update_in(cx, |this, window, cx| -> Result<()> {
        this.settings_group = Some(SettingsGroup::Shell);
        this.open_drawer(Drawer::Settings, window, cx);
        this.settings.fuzzy_completion = true;
        this.save_settings();
        anyhow::ensure!(
            Settings::load()?.fuzzy_completion,
            "Settings did not persist"
        );
        this.settings.fuzzy_completion = false;
        this.save_settings();
        Ok(())
    })??;
    #[cfg(feature = "visual-check")]
    cx.update(|window, cx| -> Result<()> {
        window.draw(cx).clear(cx);
        window
            .render_to_image()?
            .save(settings::data_dir()?.join("ui-settings.png"))?;
        Ok(())
    })??;
    smoke_key(cx, "escape", None)?;

    // Ensure sidebar is visible and verify external Org file edit auto-refreshes.
    view.update_in(cx, |this, _, cx| -> Result<()> {
        this.settings.sidebar = true;
        this.sessions[0].label.clear();
        let path = this
            .settings
            .org_file
            .as_ref()
            .context("missing Org fixture")?;
        fs::write(
            path,
            format!("* TODO Added during smoke\n{}", fs::read_to_string(path)?),
        )?;
        cx.notify();
        Ok(())
    })??;
    smoke_wait(cx, Duration::from_secs(3), "Org auto-refresh", |cx| {
        view.update_in(cx, |this, _, _| {
            this.tasks
                .doc
                .as_ref()
                .is_some_and(|doc| doc.tasks.len() == 4)
        })
    })
    .await?;

    Ok(())
}

async fn smoke_neovim(
    view: &WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
    nvim: &std::ffi::OsStr,
) -> Result<()> {
    let dir = settings::data_dir()?;
    let command = format!(
        "{} -u {} --noplugin -i NONE -n",
        crate::shell::quote(&nvim.to_string_lossy()),
        crate::shell::quote(&dir.join("keyboard.lua").to_string_lossy())
    );
    view.update_in(cx, |this, window, cx| -> Result<()> {
        this.drawer = None;
        this.focus_terminal(window, cx);
        this.sessions[this.target]
            .terminal
            .update(cx, |t, _| {
                t.insert_text(&command)?;
                t.send_enter();
                Ok::<_, String>(())
            })
            .map_err(anyhow::Error::msg)
    })??;
    smoke_wait(cx, Duration::from_secs(10), "Neovim TUI ready", |_| {
        Ok(dir.join("keyboard-ready").exists())
    })
    .await?;
    smoke_key(cx, "enter", Some("\n"))?;
    smoke_key(cx, "shift-enter", Some("\n"))?;
    smoke_wait(
        cx,
        Duration::from_secs(3),
        "Neovim Enter vs Shift+Enter",
        |_| {
            Ok(
                fs::read_to_string(dir.join("keyboard-result")).unwrap_or_default()
                    == "enter\nshift-enter\n",
            )
        },
    )
    .await?;
    Ok(())
}

async fn smoke_task_file_menu(
    view: &WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    let original = view.update_in(cx, |this, _, cx| {
        let original = this.settings.org_file.take();
        this.reload_org();
        cx.notify();
        original
    })?;
    let trigger = point(px(215.), px(62.));
    smoke_click(cx, trigger)?;
    anyhow::ensure!(
        view.update_in(cx, |this, window, _| {
            this.tasks.menu == Some(0) && this.tasks.menu_focus.is_focused(window)
        })?,
        "task file menu did not open/focus"
    );
    smoke_key(cx, "down", None)?;
    smoke_key(cx, "down", None)?;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| this.tasks.menu == Some(0))?,
        "keyboard selected a disabled menu item"
    );
    smoke_key(cx, "escape", None)?;
    let created = org::create(&settings::data_dir()?.join("new tasks ' café"))?;
    view.update_in(cx, |this, _, cx| this.select_org(created, cx))?;
    smoke_click(cx, trigger)?;
    smoke_key(cx, "up", None)?;
    smoke_key(cx, "enter", Some("\n"))?;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| {
            this.tasks.menu.is_none()
                && this
                    .tasks
                    .doc
                    .as_ref()
                    .is_some_and(|doc| doc.title == "Tasks")
        })?,
        "refresh did not reload selected Org file"
    );
    view.update_in(cx, |this, _, cx| {
        this.select_org(original.expect("smoke Org fixture"), cx);
    })?;
    Ok(())
}

#[cfg(feature = "visual-check")]
async fn smoke_task_style(view: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext) -> Result<()> {
    let original = view.update_in(cx, |this, _, _| {
        let original = (this.settings.clone(), this.tasks.doc.take());
        this.settings.sidebar = true;
        this.tasks.doc = Some(org::parse(
            "#+TITLE: Office Tasks\n#+TODO: TODO WAIT | DONE\n* Daily Tasks\n** TODO [#A] Review PRs :rust:\n- [X] Build\n- [ ] Smoke\n** DONE Clean dependencies\n",
        ));
        original
    })?;
    for (name, theme) in [("light", 6), ("dark", 2)] {
        view.update_in(cx, |this, _, cx| {
            this.settings.theme = theme;
            this.apply_settings(cx);
        })?;
        cx.background_executor()
            .timer(Duration::from_millis(120))
            .await;
        cx.update(|window, cx| -> Result<()> {
            window.draw(cx).clear(cx);
            window
                .render_to_image()?
                .save(settings::data_dir()?.join(format!("ui-tasks-{name}.png")))?;
            Ok(())
        })??;
    }
    view.update_in(cx, |this, _, cx| {
        (this.settings, this.tasks.doc) = original;
        this.apply_settings(cx);
    })?;
    Ok(())
}

fn smoke_key(cx: &mut AsyncWindowContext, key: &str, text: Option<&str>) -> Result<()> {
    let mut keystroke = Keystroke::parse(key)?;
    keystroke.key_char = text.map(str::to_owned);
    cx.update(|window, cx| {
        window.dispatch_event(
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke,
                is_held: false,
                prefer_character_input: false,
            }),
            cx,
        );
        window.draw(cx).clear(cx);
    })?;
    Ok(())
}

async fn smoke_search_status(
    cx: &mut AsyncWindowContext,
    terminal: &Entity<Terminal>,
    matches: impl Fn((Option<usize>, Option<usize>)) -> bool,
) -> Result<(Option<usize>, Option<usize>)> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let state = cx.read_entity(terminal, |terminal, _| terminal.search_status());
        if matches(state) {
            return Ok(state);
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "native search did not reach expected state; got {state:?}"
        );
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
}

fn smoke_click(cx: &mut AsyncWindowContext, position: Point<Pixels>) -> Result<()> {
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                position,
                button: MouseButton::Left,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                position,
                button: MouseButton::Left,
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
            cx,
        );
        window.draw(cx).clear(cx);
    })?;
    Ok(())
}

struct SmokePrompt(FocusHandle);
impl EventEmitter<PromptResponse> for SmokePrompt {}
impl Focusable for SmokePrompt {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}
impl Render for SmokePrompt {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().track_focus(&self.0)
    }
}
