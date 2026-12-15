//! Packaged-app smoke journey, compiled into the binary but only reachable via
//! `--smoke-test` with the isolated settings/ZDOTDIR prepared by scripts/smoke.sh.
use super::search::HistoryScope;
use super::*;

/// Opt-in end-to-end check: only run with scripts/smoke.sh's isolated config.
/// Exercises the packaged GUI and the real native renderer/PTY, not a mock shell.
pub(super) fn start_smoke(view: &Entity<Workspace>, window: &mut Window, cx: &mut App) {
    let saved_clipboard = cx.read_from_clipboard();
    let view = view.downgrade();
    window.spawn(cx, async move |cx| {
        let result: Result<()> = async {
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                let ready = view.update_in(cx, |this, _, cx| {
                    let s = &this.sessions[0];
                    s.terminal.read(cx).is_alive()
                        && s.aliases.iter().any(|(name, _)| name == "spr_smoke_alias")
                })?;
                if ready { break; }
                anyhow::ensure!(Instant::now() < deadline, "zsh fixture did not reach its first prompt");
                cx.background_executor().timer(Duration::from_millis(100)).await;
            }
            view.update_in(cx, |this, _, _| -> Result<()> {
                let now = chrono::Local::now().naive_local();
                let original = this.daily_quote.clone().context("Daily quote missing on startup")?;
                this.refresh_daily_quote(now);
                anyhow::ensure!(this.daily_quote == Some(original.clone()), "same-period quote changed");
                this.settings.daily_quote_visible = false;
                this.refresh_daily_quote(now);
                this.settings.daily_quote_visible = true;
                this.refresh_daily_quote(now);
                anyhow::ensure!(this.daily_quote == Some(original.clone()), "visibility reshuffled quote");
                let next_day = original.0.succ_opt().context("invalid fixture day")?;
                this.refresh_daily_quote(next_day.and_hms_opt(0, 0, 0).unwrap());
                anyhow::ensure!(this.daily_quote == Some(original.clone()), "quote changed at midnight");
                this.refresh_daily_quote(next_day.and_hms_opt(9, 59, 59).unwrap());
                anyhow::ensure!(this.daily_quote == Some(original.clone()), "quote changed before 10 AM");
                this.refresh_daily_quote(next_day.and_hms_opt(10, 0, 0).unwrap());
                anyhow::ensure!(this.daily_quote.as_ref().unwrap().1 != original.1, "10 AM did not advance quote");
                this.refresh_daily_quote(now);
                anyhow::ensure!(this.daily_quote == Some(original), "cached period was not restored");
                Ok(())
            })??;
            #[cfg(feature = "visual-check")]
            view.update_in(cx, |_, window, _| -> Result<()> {
                let image = window.render_to_image()?;
                let scale = window.scale_factor();
                // The Tasks vector occupies logical x=15..33, y=11..29.
                // Verify painted pixels, not just an SVG element existing in layout.
                let painted = image.enumerate_pixels().filter(|(x,y,pixel)| {
                    (*x as f32) >= 15. * scale && (*x as f32) < 33. * scale
                        && (*y as f32) >= 11. * scale && (*y as f32) < 29. * scale
                        && u32::from(pixel[0]) + u32::from(pixel[1]) + u32::from(pixel[2]) < 520
                }).count();
                anyhow::ensure!(painted > 15, "Tasks icon has no visible vector pixels");
                // The quote's subtle fill should be centered in the window,
                // independently of the different widths of left/right controls.
                let y = (14. * scale) as u32;
                let fill = image.get_pixel(image.width() / 2, y);
                anyhow::ensure!(fill != image.get_pixel(image.width() / 2, 0), "quote highlight missing");
                let matching: Vec<_> = (0..image.width()).filter(|&x| image.get_pixel(x, y) == fill).collect();
                let left = *matching.first().context("quote highlight not painted")?;
                let right = *matching.last().unwrap();
                anyhow::ensure!((left as f32 + right as f32 + 1. - image.width() as f32).abs() <= 2., "quote is not centered in header");
                image.save(settings::data_dir()?.join("ui-start.png"))?;
                Ok(())
            })??;
            #[cfg(feature = "visual-check")]
            smoke_task_style(&view, cx).await?;
            smoke_task_file_menu(&view, cx).await?;
            let pending_command = format!("printf 'shellpresso smoke OK\\n'; sleep 1; false # {}", "pending-input ".repeat(24).trim_end());
            view.update_in(cx, |this, window, cx| {
                anyhow::ensure!(this.tasks.doc.as_ref().is_some_and(|d|d.tasks.len() == 3), "Org fixture was not rendered");
                this.open_search(SearchFilter::Aliases, window, cx);
                this.insert(&pending_command, window, cx);
                Ok::<_, anyhow::Error>(())
            })??;
            // Exercise real sidebar actions with an unsubmitted command and a
            // full-width multiline prompt, not just an empty terminal surface.
            for cycle in 0..12 {
                view.update_in(cx, |_, window, cx| window.dispatch_action(Box::new(ToggleSidebar), cx))?;
                cx.background_executor().timer(Duration::from_millis(150)).await;
                view.update_in(cx, |this, _, cx| -> Result<()> {
                    this.sessions[0].terminal.update(cx, |t, _| {
                        t.action("select_all");
                        t.action("copy_to_clipboard");
                    });
                    let text = cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default();
                    anyhow::ensure!(text.matches("SPR-PROMPT").count() == 1,
                        "sidebar resize {cycle} duplicated/lost the prompt: {text:?}");
                    anyhow::ensure!(text.matches(pending_command.as_str()).count() == 1,
                        "sidebar resize {cycle} lost/duplicated pending input: {text:?}");
                    anyhow::ensure!(this.history.recent("")?.is_empty(), "resize executed pending input");
                    #[cfg(feature = "visual-check")]
                    if cycle >= 10 {
                        let name = if this.settings.sidebar { "ui-terminal-open.png" } else { "ui-terminal-closed.png" };
                        this.sessions[0].terminal.update(cx, |t, _| t.save_frame(&settings::data_dir()?.join(name)))?;
                    }
                    Ok(())
                })??;
            }
            // Reload the native background without recreating the shell or
            // adding an input-intercepting overlay. Fixtures stay isolated.
            for (enabled, theme, capture) in [(false, 0, "ui-watermark-off.png"), (true, 2, "ui-watermark-dark.png"), (true, 6, "ui-watermark-gruvbox.png")] {
                view.update_in(cx, |this, _, cx| {
                    this.settings.watermark_enabled = enabled;
                    this.settings.theme = theme;
                    this.apply_settings(cx);
                })?;
                cx.background_executor().timer(Duration::from_millis(250)).await;
                #[cfg(feature = "visual-check")]
                view.update_in(cx, |this, window, cx| -> Result<()> {
                    this.sessions[0].terminal.update(cx, |t, _| t.save_frame(&settings::data_dir()?.join(capture)))?;
                    window.render_to_image()?.save(settings::data_dir()?.join(format!("ui-quote-theme-{theme}.png")))?;
                    Ok(())
                })??;
                let _ = capture;
            }
            view.update_in(cx, |this, _, cx| {
                this.settings.theme = 0;
                this.apply_settings(cx);
            })?;
            view.update_in(cx, |_, window, cx| window.dispatch_action(Box::new(FindOutput),cx))?;
            cx.background_executor().timer(Duration::from_millis(100)).await;
            view.update_in(cx, |this,window,cx| {
                anyhow::ensure!(this.drawer==Some(Drawer::Search),"Find action did not open output search");
                this.open_drawer(Drawer::Search,window,cx);
                Ok::<_,anyhow::Error>(())
            })??;
            // Insertion must not execute. Only the explicit Enter below may start it.
            cx.background_executor().timer(Duration::from_millis(400)).await;
            view.update_in(cx, |this, _, cx| {
                anyhow::ensure!(this.history.recent("")?.is_empty(), "insertion unexpectedly executed a command");
                this.sessions[0].terminal.update(cx, |t, _|t.send_enter());
                Ok::<_, anyhow::Error>(())
            })??;
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let running = view.update_in(cx, |this, _, _| -> Result<bool> {
                    let session = &this.sessions[0];
                    if let Some(command) = &session.running {
                        anyhow::ensure!(session_name(&session.cwd, &session.label, Some(command)) == "printf", "running command did not replace the tab title");
                        Ok(true)
                    } else { Ok(false) }
                })??;
                if running { break; }
                anyhow::ensure!(Instant::now() < deadline, "command never entered the running tab state");
                cx.background_executor().timer(Duration::from_millis(30)).await;
            }
            // Insertion during a foreground command is refused visibly in the panel.
            view.update_in(cx, |this, window, cx| -> Result<()> {
                this.open_search(SearchFilter::History, window, cx);
                this.insert("printf refused", window, cx);
                anyhow::ensure!(this.drawer == Some(Drawer::Search) && this.search.notice.as_deref().is_some_and(|n| n.contains("running")),
                    "refused insertion closed Search or gave no feedback");
                this.close_drawer(window, cx);
                anyhow::ensure!(this.search.notice.is_none(), "stale insertion notice survived closing Search");
                Ok(())
            })??;
            #[cfg(feature = "visual-check")]
            cx.update(|window, cx| -> Result<()> {
                window.draw(cx).clear(cx);
                window.render_to_image()?.save(settings::data_dir()?.join("ui-tab-running.png"))?;
                Ok(())
            })??;
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let completed = view.update_in(cx, |this, _, _| {
                    this.sessions[0].last.as_ref().is_some_and(|e| e.command.contains("smoke OK"))
                })?;
                if completed {break;}
                anyhow::ensure!(Instant::now() < deadline, "foreground command did not complete");
                cx.background_executor().timer(Duration::from_millis(100)).await;
            }
            view.update_in(cx, |this, window, cx| {
                anyhow::ensure!(this.sessions[0].running.is_none(), "completed command left the tab running");
                let entries = this.history.recent("smoke OK")?;
                anyhow::ensure!(entries.len() == 1 && entries[0].exit_code == 1, "exit status/history mismatch");
                anyhow::ensure!(entries[0].command == pending_command.trim_end(), "resize changed the submitted command: {:?} != {:?}", entries[0].command, pending_command.trim_end());
                anyhow::ensure!(entries[0].duration >= 0.20 && entries[0].duration < 5.0, "duration is invalid");
                let frames=this.sessions[0].terminal.update(cx,|t,_|t.rendered_frames());
                anyhow::ensure!(frames > 0, "Ghostty did not present a Metal frame");
                this.focus_terminal(window, cx);
                cx.write_to_clipboard(ClipboardItem::new_string("printf 'clipboard smoke OK\\n'".into()));
                Ok::<_, anyhow::Error>(())
            })??;
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                    position: point(px(250.), px(45.)), button: MouseButton::Left,
                    modifiers: Modifiers::default(), click_count: 1, first_mouse: false,
                }), cx);
                window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent {
                    position: point(px(800.), px(500.)), pressed_button: Some(MouseButton::Left),
                    modifiers: Modifiers::default(),
                }), cx);
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                    position: point(px(800.), px(500.)), button: MouseButton::Left,
                    modifiers: Modifiers::default(), click_count: 1,
                }), cx);
            })?;
            smoke_key(cx, "cmd-c", None)?;
            view.update_in(cx, |this, _, cx| {
                let copied=cx.read_from_clipboard().and_then(|item|item.text()).unwrap_or_default();
                anyhow::ensure!(copied.contains("shellpresso smoke OK"),"native terminal copy missed command output");

                anyhow::ensure!(this.sessions[0].terminal.update(cx,|t,_|t.action("search:smoke")),"native scrollback search rejected");
                this.sessions[0].terminal.update(cx,|t,_|t.action("end_search"));
                // Route clipboard shortcuts through GPUI, not directly to Ghostty.
                cx.write_to_clipboard(ClipboardItem::new_string("printf 'clipboard smoke OK\\n'".into()));
                Ok::<_, anyhow::Error>(())
            })??;
            smoke_key(cx, "cmd-v", None)?;
            view.update_in(cx, |this, window, cx| {
                this.settings.theme=2; this.apply_settings(cx);
                this.settings.sidebar=false;
                this.open_search(SearchFilter::History, window, cx);
                Ok::<_, anyhow::Error>(())
            })??;
            cx.background_executor().timer(Duration::from_millis(400)).await;
            #[cfg(feature = "visual-check")]
            view.update_in(cx, |_, window, _| -> Result<()> {
                window.render_to_image()?.save(settings::data_dir()?.join("ui-history.png"))?;
                Ok(())
            })??;
            view.update_in(cx, |this,window,cx| {
                anyhow::ensure!(this.history.recent("")?.len()==1,"paste executed without Enter");
                this.drawer=None;this.focus_terminal(window,cx);
                this.sessions[0].terminal.update(cx,|t,_|t.send_enter());
                Ok::<_, anyhow::Error>(())
            })??;
            let deadline=Instant::now()+Duration::from_secs(10);
            loop {
                let complete=view.update_in(cx, |this,_,_|this.sessions[0].last.as_ref().is_some_and(|e|e.command.contains("clipboard smoke")))?;
                if complete{break;}
                anyhow::ensure!(Instant::now()<deadline,"clipboard paste did not reach zsh");
                cx.background_executor().timer(Duration::from_millis(100)).await;
            }
            // TUIs such as Textual copy their own selection with OSC 52; it must
            // reach the system clipboard. Leading space keeps history counts unchanged.
            view.update_in(cx, |this, _, cx| {
                this.sessions[0].terminal.update(cx, |t, _| {
                    t.insert_text(r" printf '\033]52;c;c2hlbGxwcmVzc28tb3NjNTI=\a'")?;
                    t.send_enter();
                    Ok::<_, String>(())
                }).map_err(anyhow::Error::msg)
            })??;
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let copied = view.update_in(cx, |_, _, cx| cx.read_from_clipboard().and_then(|item| item.text()))?;
                if copied.as_deref() == Some("shellpresso-osc52") { break; }
                anyhow::ensure!(Instant::now() < deadline, "OSC 52 copy from a terminal program did not reach the clipboard");
                cx.background_executor().timer(Duration::from_millis(100)).await;
            }
            view.update_in(cx,|this,window,cx|{
                anyhow::ensure!(this.history.recent("clipboard smoke")?.len()==1,"clipboard command not persisted");
                this.split=true;this.add_session(None, window,cx)?;
                this.settings.sidebar=true;
                this.settings.theme=0;this.apply_settings(cx);
                Ok::<_,anyhow::Error>(())
            })??;
            cx.background_executor().timer(Duration::from_secs(1)).await;
            view.update_in(cx,|this,_,cx|{
                anyhow::ensure!(this.sessions.len()==2 && this.sessions.iter().all(|s|s.terminal.read(cx).is_alive()),"split session failed");
                Ok::<_,anyhow::Error>(())
            })??;
            // Reproduce switching tabs while a drawer is open but the terminal
            // has keyboard focus (the same state as clicking into the pane).
            view.update_in(cx, |this, window, cx| {
                this.split = false;
                this.sync_visibility(window, cx);
                this.open_search(SearchFilter::Aliases, window, cx);
                this.focus_terminal(window, cx);
                cx.notify();
            })?;
            cx.background_executor().timer(Duration::from_millis(150)).await;
            smoke_key(cx, "cmd-shift-]", None)?;
            cx.background_executor().timer(Duration::from_millis(300)).await;
            view.update_in(cx, |this, window, cx| -> Result<()> {
                anyhow::ensure!(this.target == this.active, "tab switch left options targeting a hidden session");
                anyhow::ensure!(this.drawer_focus.is_focused(window), "tab switch left focus on a hidden terminal");
                this.open_search(SearchFilter::Output, window, cx);
                Ok(())
            })??;
            cx.background_executor().timer(Duration::from_millis(150)).await;
            for ch in "smoke".chars() { smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?; }
            let first = view.update_in(cx, |this, _, _| this.sessions[0].terminal.clone())?;
            let second = view.update_in(cx, |this, _, _| this.sessions[1].terminal.clone())?;
            smoke_search_status(cx, &first, |(total, _)| total == Some(4)).await?;
            smoke_key(cx, "enter", Some("\n"))?;
            let (_, selected) = smoke_search_status(cx, &first, |(total, selected)| total == Some(4) && selected.is_some()).await?;
            #[cfg(feature = "visual-check")]
            view.update_in(cx, |this, window, cx| -> Result<()> {
                window.render_to_image()?.save(settings::data_dir()?.join("ui-search.png"))?;
                this.sessions[0].terminal.update(cx, |t, _| t.save_frame(&settings::data_dir()?.join("ui-search-terminal.png")))?;
                Ok(())
            })??;
            smoke_key(cx, "enter", Some("\n"))?;
            smoke_search_status(cx, &first, |(total, current)| total == Some(4) && current.is_some() && current != selected).await?;
            smoke_key(cx, "shift-enter", Some("\n"))?;
            smoke_search_status(cx, &first, |(total, current)| total == Some(4) && current == selected).await?;
            view.update_in(cx, |this, _, _| -> Result<()> {
                anyhow::ensure!(this.search.query == "smoke", "Enter corrupted the search query: {:?}", this.search.query);
                Ok(())
            })??;
            // The same query is shared across actual filter hit targets.
            let all_filter = cx.update(|window, _| point(window.viewport_size().width - px(296.), px(158.)))?;
            smoke_click(cx, all_filter)?;
            view.update_in(cx, |this, _, _| -> Result<()> {
                anyhow::ensure!(this.drawer == Some(Drawer::Search) && this.search.filter == SearchFilter::All && this.search.query == "smoke", "All filter click lost search state");
                let entries = this.search_entries();
                anyhow::ensure!(entries.len() == 3 && entries[0].source == SearchFilter::Aliases && entries[1].source == SearchFilter::History, "All filter did not combine active aliases and matching history");
                Ok(())
            })??;
            #[cfg(feature = "visual-check")]
            view.update_in(cx, |_, window, _| -> Result<()> {
                window.render_to_image()?.save(settings::data_dir()?.join("ui-search-all.png"))?;
                Ok(())
            })??;
            let copy_position = cx.update(|window, _| point(window.viewport_size().width - px(42.), px(328.)))?;
            smoke_click(cx, copy_position)?;
            view.update_in(cx, |this, _, cx| -> Result<()> {
                anyhow::ensure!(this.drawer == Some(Drawer::Search) && cx.read_from_clipboard().and_then(|item| item.text()).as_deref() == Some("spr_smoke_alias "), "copy result inserted a command or changed its payload");
                anyhow::ensure!(this.history.recent("")?.len() == 2, "copy result executed a command");
                Ok(())
            })??;
            smoke_key(cx, "down", None)?;
            view.update_in(cx, |this, _, _| -> Result<()> {
                anyhow::ensure!(this.search.index == 1, "unified results cannot be selected with arrows");
                Ok(())
            })??;
            smoke_key(cx, "cmd-shift-h", None)?;
            smoke_search_status(cx, &first, |state| state == (None, None)).await?;
            view.update_in(cx, |this, _, _| -> Result<()> {
                anyhow::ensure!(this.search.query == "smoke" && this.search_entries().len() == 2, "History filter discarded query or leaked aliases");
                Ok(())
            })??;
            smoke_key(cx, "cmd-f", None)?;
            smoke_search_status(cx, &first, |(total, _)| total == Some(4)).await?;
            // Search follows the new tab without carrying a refusal from the old one.
            view.update_in(cx, |this, _, _| {
                this.search.notice = Some("A command is running in the old tab.".into());
            })?;
            smoke_key(cx, "cmd-shift-]", None)?;
            view.update_in(cx, |this, _, _| -> Result<()> {
                anyhow::ensure!(this.search.notice.is_none(), "tab switch kept another tab's insertion refusal");
                Ok(())
            })??;
            smoke_search_status(cx, &first, |state| state == (None, None)).await?;
            smoke_search_status(cx, &second, |state| state == (Some(0), None)).await?;
            // Close through the actual X hit target, not only the Escape path.
            cx.background_executor().timer(Duration::from_millis(150)).await;
            let close_position = cx.update(|window, _| point(window.viewport_size().width - px(32.), px(68.)))?;
            smoke_click(cx, close_position)?;
            smoke_search_status(cx, &second, |state| state == (None, None)).await?;
            view.update_in(cx, |this, window, cx| -> Result<()> {
                anyhow::ensure!(this.drawer.is_none() && this.sessions[1].terminal.read(cx).is_focused(window), "close button did not return focus to the visible tab");
                anyhow::ensure!(this.history.recent("")?.len() == 2, "drawer typing leaked into a shell command");
                Ok(())
            })??;
            // History filtering must still work after changing tabs and drawers.
            smoke_key(cx, "cmd-shift-h", None)?;
            cx.background_executor().timer(Duration::from_millis(150)).await;
            for ch in "clipboard".chars() { smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?; }
            view.update_in(cx, |this, _, _| -> Result<()> {
                anyhow::ensure!(this.drawer == Some(Drawer::Search) && this.search.filter == SearchFilter::History && this.search.history_rows.len() == 1 && this.search.history_rows[0].command.contains("clipboard"), "history filter failed after tab switch");
                Ok(())
            })??;
            smoke_key(cx, "cmd-shift-a", None)?;
            cx.background_executor().timer(Duration::from_millis(150)).await;
            view.update_in(cx, |this, _, _| -> Result<()> {
                anyhow::ensure!(this.search.query == "clipboard", "switching search filter discarded the query");
                Ok(())
            })??;
            smoke_key(cx, "cmd-a", None)?;
            for ch in "spr_smoke".chars() { smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?; }
            view.update_in(cx, |this, _, _| -> Result<()> {
                anyhow::ensure!(this.drawer == Some(Drawer::Search) && this.search.filter == SearchFilter::Aliases && this.search.query == "spr_smoke" && this.sessions[this.target].aliases.iter().any(|(name, _)| name == "spr_smoke_alias"), "alias filter/session failed after tab switch");
                Ok(())
            })??;
            smoke_key(cx, "enter", Some("\n"))?;
            cx.background_executor().timer(Duration::from_millis(300)).await;
            view.update_in(cx, |this, _, _| -> Result<()> {
                anyhow::ensure!(this.drawer.is_none() && this.history.recent("")?.len() == 2 && this.sessions[this.target].running.is_none(), "alias selection executed a command or left Search open");
                Ok(())
            })??;
            smoke_key(cx, "ctrl-u", None)?;
            // Real platform drag/drop: spaces and quotes stay one unexecuted path.
            let dropped = settings::data_dir()?.join("drop 'quoted file.txt");
            fs::write(&dropped, "fixture")?;
            cx.background_executor().timer(Duration::from_millis(150)).await;
            cx.update(|window, cx| {
                // Inactive/occluded test windows may defer platform frames.
                // Commit pending layout without activating the user's desktop.
                window.draw(cx).clear(cx);
                let position = point(window.viewport_size().width - px(100.), px(200.));
                window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Entered { position, paths: ExternalPaths(vec![dropped.clone()].into()) }), cx);
            })?;
            // Drop handlers are installed during the drag's next paint. Dispatch
            // the same mouse-up as Submit without GPUI's desktop activation.
            cx.background_executor().timer(Duration::from_millis(150)).await;
            cx.update(|window, cx| {
                // Inactive/occluded test windows may defer platform frames.
                // Commit pending layout without activating the user's desktop.
                window.draw(cx).clear(cx);
                let position = point(window.viewport_size().width - px(100.), px(200.));
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { position, button: MouseButton::Left, modifiers: Modifiers::default(), click_count: 1 }), cx);
                window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Ended), cx);
            })?;
            cx.background_executor().timer(Duration::from_millis(200)).await;
            view.update_in(cx, |this, _, cx| -> Result<()> {
                this.sessions[1].terminal.update(cx, |t, _| { t.action("select_all"); t.action("copy_to_clipboard"); });
                let text = cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default();
                anyhow::ensure!(text.contains(&crate::shell::quote(&dropped.to_string_lossy())), "file drop lost its safely quoted path: {text:?}");
                anyhow::ensure!(this.history.recent("")?.len() == 2, "file drop executed without Enter");
                Ok(())
            })??;
            smoke_key(cx, "ctrl-u", None)?;
            drop(first);
            drop(second);
            smoke_session_controls(&view, cx).await?;
            smoke_productivity(&view, cx).await?;
            smoke_ports(&view, cx).await?;
            smoke_developer_tools(&view, cx).await?;
            if let Some(nvim) = std::env::var_os("SHELLPRESSO_NVIM_BIN") {
                let dir = settings::data_dir()?;
                let command = format!("{} -u {} --noplugin -i NONE -n",
                    crate::shell::quote(&nvim.to_string_lossy()),
                    crate::shell::quote(&dir.join("keyboard.lua").to_string_lossy()));
                view.update_in(cx, |this, window, cx| -> Result<()> {
                    this.drawer = None;
                    this.focus_terminal(window, cx);
                    this.sessions[this.target].terminal.update(cx, |t, _| {
                        t.insert_text(&command)?;
                        t.send_enter();
                        Ok::<_, String>(())
                    }).map_err(anyhow::Error::msg)?;
                    Ok(())
                })??;
                let deadline = Instant::now() + Duration::from_secs(10);
                while !dir.join("keyboard-ready").exists() {
                    anyhow::ensure!(Instant::now() < deadline, "Neovim TUI did not start");
                    cx.background_executor().timer(Duration::from_millis(50)).await;
                }
                #[cfg(feature = "visual-check")]
                if std::env::var_os("SHELLPRESSO_FONT_COMPARE").is_some() {
                    let config = view.update_in(cx, |this, _, _| {
                        let mut settings = this.settings.clone();
                        settings.watermark_enabled = false;
                        settings.terminal_config("")
                    })?;
                    let config_path = dir.join("font-comparison.conf");
                    for (name, contents) in [
                        ("enabled", config.clone()),
                        ("no-cursive", config.replace("calt, ss01", "calt, -ss01")),
                        ("no-ligatures", config.replace("calt, ss01", "-calt, ss01")),
                        ("restored", config),
                    ] {
                        fs::write(&config_path, contents)?;
                        view.update_in(cx, |this, _, cx| {
                            this.sessions[this.target].terminal.update(cx, |t, _| t.apply_config(&config_path))
                        })?.map_err(anyhow::Error::msg)?;
                        smoke_key(cx, "ctrl-l", None)?;
                        cx.background_executor().timer(Duration::from_millis(400)).await;
                        view.update_in(cx, |this, _, cx| {
                            this.sessions[this.target].terminal.update(cx, |t, _|
                                t.save_frame(&dir.join(format!("ui-nvim-cascadia-{name}.png"))))
                        })??;
                    }
                    let enabled = fs::read(dir.join("ui-nvim-cascadia-enabled.png"))?;
                    for name in ["no-cursive", "no-ligatures"] {
                        anyhow::ensure!(fs::read(dir.join(format!("ui-nvim-cascadia-{name}.png")))? != enabled,
                            "native font comparison did not change {name}");
                    }
                    anyhow::ensure!(fs::read(dir.join("ui-nvim-cascadia-restored.png"))? == enabled,
                        "restoring font features changed native rendering");
                }
                // Use the actual macOS GPUI payload (Enter carries newline text).
                smoke_key(cx, "enter", Some("\n"))?;
                smoke_key(cx, "shift-enter", Some("\n"))?;
                let deadline = Instant::now() + Duration::from_secs(3);
                loop {
                    let keys = fs::read_to_string(dir.join("keyboard-result")).unwrap_or_default();
                    if keys == "enter\nshift-enter\n" { break; }
                    anyhow::ensure!(Instant::now() < deadline,
                        "Neovim did not distinguish Enter/Shift+Enter: {keys:?}");
                    cx.background_executor().timer(Duration::from_millis(50)).await;
                }
                eprintln!("PASS: real Neovim TUI receives distinct Enter and Shift+Enter mappings");

                // Use the actual sidebar button and Neovim save path, with only
                // a disposable Org copy. No real notes or editor plugins are used.
                let task_file = dir.join("daily tasks ' notes.org");
                let (original_file, session_count) = view.update_in(cx, |this, window, cx| -> Result<_> {
                    let original = this.settings.org_file.clone().context("missing task fixture")?;
                    fs::copy(&original, &task_file)?;
                    this.settings.org_file = Some(task_file.clone());
                    this.settings.sidebar = true;
                    this.reload_org();
                    this.close_drawer(window, cx);
                    Ok((original, this.sessions.len()))
                })??;
                cx.background_executor().timer(Duration::from_millis(150)).await;
                let edit_position = point(px(177.), px(62.));
                smoke_click(cx, edit_position)?;
                let deadline = Instant::now() + Duration::from_secs(10);
                loop {
                    let ready = view.update_in(cx, |this, _, cx| {
                        this.sessions[this.target].terminal.update(cx, |t, _| { t.action("select_all"); t.action("copy_to_clipboard"); });
                        let screen = cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default();
                        screen.contains("daily tasks ' notes.org") && screen.contains("#+TITLE: Developer workspace")
                    })?;
                    if ready { break; }
                    anyhow::ensure!(Instant::now() < deadline, "task editor did not display the selected Org file");
                    cx.background_executor().timer(Duration::from_millis(50)).await;
                }
                view.update_in(cx, |this, window, cx| -> Result<()> {
                    anyhow::ensure!(this.sessions.len() == session_count + 1 && this.sessions[this.target].editor_file.as_ref() == Some(&task_file),
                        "Edit tasks did not open the selected file in a dedicated tab");
                    this.edit_tasks(window, cx);
                    anyhow::ensure!(this.sessions.len() == session_count + 1, "repeated Edit tasks duplicated the live editor");
                    this.insert("must-not-be-inserted", window, cx);
                    anyhow::ensure!(this.search.notice.as_deref().is_some_and(|n| n.contains("task editor")), "Search insertion entered Neovim");
                    this.close_drawer(window, cx);
                    Ok(())
                })??;
                // Normal-mode commands must be real keys, not the terminal's
                // text/paste API (Neovim treats bracketed paste as buffer text).
                smoke_key(cx, "shift-g", Some("G"))?;
                smoke_key(cx, "o", Some("o"))?;
                for ch in "** TODO Morning routine".chars() {
                    smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?;
                }
                smoke_key(cx, "escape", None)?;
                // Allow Neovim's Escape sequence timeout before the next command.
                cx.background_executor().timer(Duration::from_millis(150)).await;
                for ch in ":w".chars() { smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?; }
                smoke_key(cx, "enter", Some("\n"))?;
                let deadline = Instant::now() + Duration::from_secs(5);
                loop {
                    let refreshed = view.update_in(cx, |this, _, _| this.tasks.doc.as_ref().is_some_and(|doc|
                        doc.tasks.iter().any(|task| task.title == "Morning routine" && task.state.as_deref() == Some("TODO"))))?;
                    if refreshed { break; }
                    anyhow::ensure!(Instant::now() < deadline, "Neovim save did not refresh the task sidebar");
                    cx.background_executor().timer(Duration::from_millis(50)).await;
                }
                #[cfg(feature = "visual-check")]
                view.update_in(cx, |this, window, cx| -> Result<()> {
                    window.render_to_image()?.save(dir.join("ui-edit-tasks.png"))?;
                    this.sessions[this.target].terminal.update(cx, |t, _| t.save_frame(&dir.join("ui-edit-tasks-nvim.png")))?;
                    Ok(())
                })??;
                let editor_id = view.update_in(cx, |this, _, _| this.sessions[this.target].id.clone())?;
                for ch in ":q".chars() { smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?; }
                smoke_key(cx, "enter", Some("\n"))?;
                let deadline = Instant::now() + Duration::from_secs(5);
                loop {
                    if view.update_in(cx, |this, _, _| !this.sessions.iter().any(|s| s.id == editor_id))? { break; }
                    anyhow::ensure!(Instant::now() < deadline, "task editor tab did not close after :q");
                    cx.background_executor().timer(Duration::from_millis(50)).await;
                }
                view.update_in(cx, |this, _, _| {
                    this.settings.org_file = Some(original_file);
                    this.reload_org();
                })?;
                eprintln!("PASS: Edit tasks opens/reuses a dedicated Neovim tab and saved Org changes refresh the sidebar");
            }
            // Follow an actual cd, rather than a synthetic title or terminal escape sequence.
            let folder = settings::data_dir()?.join("tab-title-fixture");
            fs::create_dir(&folder)?;
            view.update_in(cx, |this, _, cx| -> Result<()> {
                this.sessions[this.target].label.clear();
                this.sessions[this.target].terminal.update(cx, |t, _| {
                    t.insert_text(&format!("cd {}", crate::shell::quote(&folder.to_string_lossy())))?;
                    t.send_enter();
                    Ok::<_, String>(())
                }).map_err(anyhow::Error::msg)?;
                Ok(())
            })??;
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let followed = view.update_in(cx, |this, _, _| {
                    let session = &this.sessions[this.target];
                    session.running.is_none() && session.cwd == folder.to_string_lossy()
                        && session_name(&session.cwd, &session.label, None) == "tab-title-fixture"
                })?;
                if followed { break; }
                anyhow::ensure!(Instant::now() < deadline, "idle tab did not follow the shell's directory");
                cx.background_executor().timer(Duration::from_millis(50)).await;
            }
            view.update_in(cx, |this, window, cx| {
                this.status.clear();
                this.settings_group = None;
                this.open_drawer(Drawer::Settings, window, cx);
            })?;
            cx.background_executor().timer(Duration::from_millis(150)).await;
            #[cfg(feature = "visual-check")]
            cx.update(|window, cx| -> Result<()> {
                window.draw(cx).clear(cx);
                window.render_to_image()?.save(settings::data_dir()?.join("ui-settings.png"))?;
                Ok(())
            })??;
            let shell_group = cx.update(|window, _| point(window.viewport_size().width - px(170.), px(345.)))?;
            smoke_click(cx, shell_group)?;
            view.update_in(cx, |this, _, _| -> Result<()> {
                anyhow::ensure!(this.settings_group == Some(SettingsGroup::Shell), "Shell settings group did not expand");
                anyhow::ensure!(!this.settings.fuzzy_completion, "isolated completion default changed");
                Ok(())
            })??;
            let toggle = cx.update(|window, _| point(window.viewport_size().width - px(40.), px(443.)))?;
            smoke_click(cx, toggle)?;
            view.update_in(cx, |this, _, _| -> Result<()> {
                anyhow::ensure!(this.settings.fuzzy_completion && Settings::load()?.fuzzy_completion, "fuzzy completion switch did not persist On");
                Ok(())
            })??;
            #[cfg(feature = "visual-check")]
            cx.update(|window, _| -> Result<()> {
                window.render_to_image()?.save(settings::data_dir()?.join("ui-shell-options.png"))?;
                Ok(())
            })??;
            smoke_click(cx, toggle)?;
            view.update_in(cx, |this, _, _| -> Result<()> {
                anyhow::ensure!(!this.settings.fuzzy_completion && !Settings::load()?.fuzzy_completion, "switch did not persist Off");
                Ok(())
            })??;
            smoke_click(cx, shell_group)?;
            view.update_in(cx, |this, _, _| -> Result<()> {
                anyhow::ensure!(this.settings_group.is_none(), "settings group did not collapse");
                Ok(())
            })??;
            let palette = cx.update(|window, _| point(window.viewport_size().width - px(170.), px(152.)))?;
            smoke_click(cx, palette)?;
            view.update_in(cx, |this, _, _| -> Result<()> {
                anyhow::ensure!(this.drawer == Some(Drawer::Palette), "Settings command palette entry did not open");
                Ok(())
            })??;
            // Privacy hides the command text, not the busy state. Inserting from
            // Search must remain blocked until this real leading-space command ends.
            let history_count = view.update_in(cx, |this, window, cx| -> Result<usize> {
                this.close_drawer(window, cx);
                let count = this.history.recent("")?.len();
                this.insert(" read -r spr_private_reply # private-smoke-value", window, cx);
                anyhow::ensure!(this.search.notice.is_none(), "private fixture insertion was refused: {:?}", this.search.notice);
                this.sessions[this.target].terminal.update(cx, |t, _| t.send_enter());
                Ok(count)
            })??;
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let running = view.update_in(cx, |this, _, _| {
                    this.sessions[this.target].running.as_deref() == Some("[private]")
                })?;
                if running { break; }
                if Instant::now() >= deadline {
                    view.update_in(cx, |this, _, cx| {
                        let session = &this.sessions[this.target];
                        session.terminal.update(cx, |t, _| { t.action("select_all"); t.action("copy_to_clipboard"); });
                        eprintln!("Private fixture timeout: running={:?}, last={:?}, status={}, screen={:?}", session.running, session.last, this.status,
                            cx.read_from_clipboard().and_then(|item| item.text()));
                    })?;
                    anyhow::bail!("private command did not preserve redacted busy state");
                }
                cx.background_executor().timer(Duration::from_millis(30)).await;
            }
            view.update_in(cx, |this, window, cx| -> Result<()> {
                this.sessions[this.target].notify_on_finish = true;
                this.open_search(SearchFilter::History, window, cx);
                this.insert("printf must-not-insert", window, cx);
                anyhow::ensure!(this.search.notice.as_deref().is_some_and(|n| n.contains("running")), "private command bypassed insertion protection");
                this.close_drawer(window, cx);
                // Release the fixture's read only after asserting the running guard.
                this.sessions[this.target].terminal.update(cx, |t, _| {
                    t.insert_text("fixture response")?;
                    t.send_enter();
                    Ok::<_, String>(())
                }).map_err(anyhow::Error::msg)?;
                Ok(())
            })??;
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let complete = view.update_in(cx, |this, _, _| this.sessions[this.target].running.is_none())?;
                if complete { break; }
                anyhow::ensure!(Instant::now() < deadline, "private command left the tab busy");
                cx.background_executor().timer(Duration::from_millis(50)).await;
            }
            view.update_in(cx, |this, _, _| -> Result<()> {
                anyhow::ensure!(this.history.recent("")?.len() == history_count && this.history.recent("private-smoke-value")?.is_empty(),
                    "private command was saved in app history");
                anyhow::ensure!(!this.sessions[this.target].notify_on_finish && this.status.contains("completion status was not recorded"),
                    "private completion left a notification armed for an unrelated command");
                Ok(())
            })??;
            // A real shell exit must remove its tab without closing the survivor.
            let (survivor, exiting, count) = view.update_in(cx, |this, window, cx| -> Result<_> {
                let survivor = this.sessions[this.target].id.clone();
                let count = this.sessions.len();
                this.add_session(None, window, cx)?;
                Ok((survivor, this.sessions[this.target].id.clone(), count))
            })??;
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                if view.update_in(cx, |this, _, _| !this.sessions[this.target].aliases.is_empty())? { break; }
                anyhow::ensure!(Instant::now() < deadline, "exit fixture shell did not become ready");
                cx.background_executor().timer(Duration::from_millis(50)).await;
            }
            for ch in "exit".chars() { smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?; }
            smoke_key(cx, "enter", Some("\n"))?;
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if view.update_in(cx, |this, _, _| !this.sessions.iter().any(|s| s.id == exiting))? { break; }
                anyhow::ensure!(Instant::now() < deadline, "exit left a dead tab open");
                cx.background_executor().timer(Duration::from_millis(50)).await;
            }
            view.update_in(cx, |this, window, cx| -> Result<()> {
                anyhow::ensure!(this.sessions.len() == count && this.sessions[this.target].id == survivor
                    && this.sessions[this.target].terminal.read(cx).is_alive()
                    && this.sessions[this.target].terminal.read(cx).is_focused(window) && !this.confirming,
                    "shell exit closed or unfocused the surviving session");
                anyhow::ensure!(this.history.recent("exit")?.iter().any(|entry| entry.command == "exit"),
                    "shell exit lost its final history entry");
                Ok(())
            })??;
            Ok(())
        }.await;
        let report=match &result {Ok(())=>"PASS: native Metal rendering, real zsh, Org fixture, aliases, safe insertion, command timing/exit, SQLite history, native copy/paste/search, automatic tab close on shell exit, live themes, 12 sidebar resizes without prompt/input duplication, split sessions, cross-tab focus, unified search filters/query preservation/safe selection, real output matches/navigation, close/cancel safety, tab overflow, split focus, Org refresh, safely quoted file drops, palette navigation/insertion, tab rename/cancel, one-shot completion, daily quote caching/10 AM rollover, live watermark toggling, compact header/player hit targets, live command/directory tab titles, grouped settings/toggle persistence, Port Doctor filter/inspect/tab/refresh/confirmation/isolation, Cmd+1..8 tab jumping, background failure indicators, pinned folder-scoped history, Git & Projects drawer, tab reordering and multi-tab groups, and isolated Spotify setup/search validation.".to_string(),Err(e)=>format!("FAIL: {e:#}")};
        let _ = view.update_in(cx, |_, _, cx| {
            let text = cx.read_from_clipboard().and_then(|item|item.text()).unwrap_or_default();
            if text == "spr_smoke_alias " || text == "shellpresso-osc52" || text == "printf 'clipboard smoke OK\\n'" || text.contains("shellpresso smoke OK") || text.contains("SPR-PROMPT") || text.contains("daily tasks ' notes.org") {
                cx.write_to_clipboard(saved_clipboard.unwrap_or_else(||ClipboardItem::new_string(String::new())));
            }
        });
        eprintln!("{report}");
        if let Ok(dir)=settings::data_dir(){let _=fs::write(dir.join("smoke-result.txt"),&report);}
        // Briefly leave the final UI available for a window-only screenshot.
        cx.background_executor().timer(Duration::from_secs(2)).await;
        if result.is_ok() {
            // Success must also close the final window through shell exit, not
            // through a test-only remove_window call. A watchdog reports failure.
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
                let _ = fs::write(dir.join("smoke-result.txt"), "FAIL: last shell exit did not close the window");
            }
        }
        let _=view.update_in(cx,|this,window,cx|{this.allow_close=true;window.remove_window();cx.quit();});
    }).detach();
}

/// Exercise the same GPUI event path as real keys, not drawer methods directly.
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
        // Test windows intentionally stay inactive; don't depend on the OS
        // presenting their next frame before inspecting layout/focus.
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

// A deterministic prompt fixture for the isolated smoke process. Production
// continues to use the native confirmation dialog; no user app is automated.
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

async fn smoke_session_controls(
    view: &WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    // Clicking the right split then collapsing must keep that pane selected.
    smoke_key(cx, "cmd-d", None)?;
    cx.background_executor()
        .timer(Duration::from_millis(200))
        .await;
    let position =
        cx.update(|window, _| point(window.viewport_size().width - px(100.), px(200.)))?;
    smoke_click(cx, position)?;
    cx.background_executor()
        .timer(Duration::from_millis(300))
        .await;
    let focused = view.update_in(cx, |this, _, _| this.sessions[this.target].id.clone())?;
    smoke_key(cx, "cmd-d", None)?;
    cx.background_executor()
        .timer(Duration::from_millis(200))
        .await;
    view.update_in(cx, |this, _, _| -> Result<()> {
        anyhow::ensure!(
            !this.split && this.sessions[this.active].id == focused,
            "collapsing split switched away from the focused pane"
        );
        Ok(())
    })??;
    // Overflow must keep tab close controls reachable beside the header player.
    view.update_in(cx, |this, window, cx| {
        this.settings.music_visible = true;
        window.resize(size(px(900.), px(600.)));
        cx.notify();
    })?;
    for _ in 0..3 {
        smoke_key(cx, "cmd-t", None)?;
        cx.background_executor()
            .timer(Duration::from_millis(200))
            .await;
    }
    view.update_in(cx, |this, window, _| -> Result<()> {
        anyhow::ensure!(
            this.sessions.len() == 5 && this.tabs_scroll.max_offset().x > px(0.),
            "tab overflow fixture did not scroll"
        );
        let bounds = this
            .tabs_scroll
            .bounds_for_item(this.target)
            .context("active tab has no layout bounds")?;
        let right = bounds.right() + this.tabs_scroll.offset().x;
        anyhow::ensure!(
            right <= this.tabs_scroll.bounds().right() + px(1.),
            "selected tab is clipped outside tab strip"
        );
        anyhow::ensure!(
            this.tabs_scroll.bounds().size.width >= px(150.) && bounds.bottom() <= px(40.),
            "compact header clipped tabs or exceeded its height"
        );
        #[cfg(feature = "visual-check")]
        window
            .render_to_image()?
            .save(settings::data_dir()?.join("ui-tabs.png"))?;
        let _ = window;
        Ok(())
    })??;
    // Select a middle tab, then close a preceding background tab. Position-only
    // bookkeeping used to silently change the selected session here.
    for _ in 0..3 {
        smoke_key(cx, "cmd-shift-[", None)?;
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
    }
    let selected_id = view.update_in(cx, |this, _, cx| {
        this.tabs_scroll.scroll_to_item(0);
        cx.notify();
        this.sessions[this.target].id.clone()
    })?;
    let answer = std::rc::Rc::new(std::cell::Cell::new(0));
    let prompt_count = std::rc::Rc::new(std::cell::Cell::new(0));
    let response = answer.clone();
    let count = prompt_count.clone();
    cx.update(|_, cx| {
        cx.set_prompt_builder(move |_, _, _, _, handle, window, cx| {
            count.set(count.get() + 1);
            let prompt = cx.new(|cx| SmokePrompt(cx.focus_handle()));
            let result = handle.with_view(prompt.clone(), window, cx);
            let answer = response.get();
            cx.defer(move |cx| prompt.update(cx, |_, cx| cx.emit(PromptResponse(answer))));
            result
        })
    })?;
    for (response, expected) in [(0, 5), (1, 4)] {
        answer.set(response);
        cx.background_executor()
            .timer(Duration::from_millis(150))
            .await;
        cx.update(|window, cx| window.draw(cx).clear(cx))?;
        let position = view.update_in(cx, |this, _, _| {
            let bounds = this
                .tabs_scroll
                .bounds_for_item(0)
                .expect("first tab layout");
            point(
                bounds.right() + this.tabs_scroll.offset().x - px(16.),
                bounds.center().y,
            )
        })?;
        smoke_click(cx, position)?;
        cx.background_executor()
            .timer(Duration::from_millis(300))
            .await;
        view.update_in(cx, |this, _, cx| -> Result<()> {
            anyhow::ensure!(
                this.sessions.len() == expected && this.sessions[this.target].id == selected_id,
                "background-tab close/cancel changed the wrong session"
            );
            anyhow::ensure!(
                this.sessions.iter().all(|s| s.terminal.read(cx).is_alive()),
                "closing one tab stopped another tab"
            );
            Ok(())
        })??;
    }
    anyhow::ensure!(
        prompt_count.get() == 2,
        "close button skipped confirmation or opened duplicate prompts: {}",
        prompt_count.get()
    );
    // Confirm active-tab closes, then cancel closing the last surviving tab.
    for expected in (1..4).rev() {
        smoke_key(cx, "cmd-w", None)?;
        cx.background_executor()
            .timer(Duration::from_millis(300))
            .await;
        anyhow::ensure!(
            view.update_in(cx, |this, _, _| this.sessions.len())? == expected,
            "confirmed active-tab close did not remove exactly one session"
        );
    }
    answer.set(0);
    smoke_key(cx, "cmd-w", None)?;
    cx.background_executor()
        .timer(Duration::from_millis(200))
        .await;
    view.update_in(cx, |this, _, cx| -> Result<()> {
        anyhow::ensure!(
            this.sessions.len() == 1
                && this.sessions[0].terminal.read(cx).is_alive()
                && !this.confirming,
            "cancel did not preserve last session"
        );
        // Only edit the disposable Org fixture under the smoke root.
        let path = this
            .settings
            .org_file
            .as_ref()
            .context("missing Org fixture")?;
        anyhow::ensure!(
            path.parent() == settings::data_dir()?.parent(),
            "refusing to edit a non-fixture Org file"
        );
        this.tasks
            .collapsed
            .insert(this.tasks.doc.as_ref().unwrap().tasks[0].line);
        fs::write(
            path,
            format!("* TODO Added during smoke\n{}", fs::read_to_string(path)?),
        )?;
        Ok(())
    })??;
    cx.update(|window, cx| {
        cx.reset_prompt_builder();
        window.resize(size(px(1240.), px(780.)));
    })?;
    cx.background_executor()
        .timer(Duration::from_millis(500))
        .await;
    view.update_in(cx, |this, _, _| -> Result<()> {
        anyhow::ensure!(
            this.tasks
                .doc
                .as_ref()
                .is_some_and(|doc| doc.tasks.len() == 4)
                && this.tasks.collapsed.is_empty(),
            "Org auto-refresh retained stale heading collapse keys"
        );
        Ok(())
    })??;
    view.update_in(cx, |this, _, cx| {
        this.settings.music_visible = false;
        cx.notify();
    })?;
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
    view.update_in(cx, |this, window, _| -> Result<()> {
        anyhow::ensure!(
            this.tasks.menu == Some(0) && this.tasks.menu_focus.is_focused(window),
            "task file menu did not open/focus"
        );
        #[cfg(feature = "visual-check")]
        window
            .render_to_image()?
            .save(settings::data_dir()?.join("ui-task-menu-empty.png"))?;
        Ok(())
    })??;
    smoke_key(cx, "down", None)?;
    smoke_key(cx, "down", None)?;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| this.tasks.menu == Some(0))?,
        "keyboard selected a disabled menu item"
    );
    // Disabled Finder must neither launch Finder nor dismiss the menu.
    smoke_click(cx, point(px(100.), px(169.)))?;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| this.tasks.menu.is_some())?,
        "disabled Finder item handled the click"
    );
    smoke_key(cx, "escape", None)?;
    view.update_in(cx, |this, window, cx| -> Result<()> {
        anyhow::ensure!(
            this.tasks.menu.is_none()
                && this.sessions[this.target]
                    .terminal
                    .read(cx)
                    .is_focused(window),
            "menu Escape did not restore terminal focus"
        );
        Ok(())
    })??;
    smoke_click(cx, point(px(177.), px(62.)))?;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| this.settings.org_file.is_none()
            && this.tasks.error.is_none())?,
        "disabled header editor handled the click"
    );
    // Exercise the same creation/selection path as the dialog, without opening OS UI.
    let created = org::create(&settings::data_dir()?.join("new tasks ' café"))?;
    view.update_in(cx, |this, _, cx| {
        this.select_org(created.clone(), cx);
    })?;
    smoke_click(cx, trigger)?;
    view.update_in(cx, |this, window, _| -> Result<()> {
        anyhow::ensure!(this.tasks.menu.is_some(), "menu did not reopen with a file");
        #[cfg(feature = "visual-check")]
        window
            .render_to_image()?
            .save(settings::data_dir()?.join("ui-task-menu-file.png"))?;
        let _ = window;
        Ok(())
    })??;
    view.update_in(cx, |this, _, _| this.tasks.doc = None)?;
    smoke_key(cx, "up", None)?;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| this.tasks.menu == Some(3))?,
        "refresh is not keyboard reachable"
    );
    smoke_key(cx, "enter", Some("\n"))?;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| this.tasks.menu.is_none()
            && this
                .tasks
                .doc
                .as_ref()
                .is_some_and(|doc| doc.title == "Tasks"))?,
        "refresh did not reload selected file"
    );
    smoke_click(cx, trigger)?;
    smoke_click(cx, trigger)?;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| this.tasks.menu.is_none())?,
        "repeated menu trigger did not dismiss"
    );
    smoke_click(cx, trigger)?;
    smoke_click(cx, point(px(100.), px(310.)))?;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| this.tasks.menu.is_none()
            && this.tasks.collapsed.is_empty())?,
        "outside dismissal clicked through into the outline"
    );
    smoke_click(cx, trigger)?;
    smoke_key(cx, "cmd-b", None)?;
    view.update_in(cx, |this, window, cx| -> Result<()> {
        anyhow::ensure!(
            !this.settings.sidebar
                && this.tasks.menu.is_none()
                && this.sessions[this.target]
                    .terminal
                    .read(cx)
                    .is_focused(window),
            "hiding sidebar left the menu open or lost terminal focus"
        );
        Ok(())
    })??;
    smoke_key(cx, "cmd-b", None)?;
    view.update_in(cx, |this, _, cx| {
        this.select_org(original.expect("smoke Org fixture"), cx);
    })?;
    eprintln!(
        "PASS: task file menu, disabled actions, keyboard refresh, dismissal and safe new-file selection"
    );
    Ok(())
}

#[cfg(feature = "visual-check")]
async fn smoke_task_style(view: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext) -> Result<()> {
    // In-memory display fixture only: never touch the user's Org file or editor.
    let original = view.update_in(cx, |this, _, _| {
        let original = (this.settings.clone(), this.tasks.doc.take());
        this.settings.sidebar = true;
        this.tasks.doc = Some(org::parse(
            "#+TITLE: Office Tasks
#+TODO: TODO WAIT | DONE
* Daily Recurring Tasks
** TODO [#A] Check Emails :office:
SCHEDULED: <2026-10-26 Mon +1d> DEADLINE: <2026-10-27 Tue>
- [X] Read messages
- [ ] Reply to team
** WAIT Check Email Errors - 9:30 AM
SCHEDULED: <2026-10-26 Mon 09:30 +1d>
** DONE Review PRs
* Main Tasks
** TODO Résumé and 日本語 notes
",
        ));
        original
    })?;
    for (name, theme, family, italic, size) in [
        ("light", 6, "Cascadia Code", true, 12.),
        ("dark", 2, "Menlo", false, 12.),
        ("large", 6, "Cascadia Code", true, 24.),
    ] {
        view.update_in(cx, |this, _, cx| {
            this.settings.theme = theme;
            this.settings.font_family = family.into();
            this.settings.italic = italic;
            this.settings.font_size = size;
            this.apply_settings(cx);
        })?;
        cx.background_executor()
            .timer(Duration::from_millis(150))
            .await;
        cx.update(|window, cx| -> Result<()> {
            window.draw(cx).clear(cx);
            let image = window.render_to_image()?;
            if size == 12. {
                let scale = window.scale_factor();
                for index in [1, 2, 3, 4, 5] {
                    let color = THEMES[theme].palette[index + if theme == 6 { 8 } else { 0 }];
                    let painted = image
                        .enumerate_pixels()
                        .filter(|(x, y, p)| {
                            (*x as f32) < 244. * scale
                                && (*y as f32) > 85. * scale
                                && (*y as f32) < image.height() as f32 - 80. * scale
                                && p[0] == (color >> 16) as u8
                                && p[1] == (color >> 8) as u8
                                && p[2] == color as u8
                        })
                        .count();
                    anyhow::ensure!(
                        painted > 3,
                        "Org semantic colour {index} missing in {name} theme"
                    );
                }
            }
            image.save(settings::data_dir()?.join(format!("ui-tasks-{name}.png")))?;
            if size == 24. {
                window.dispatch_event(
                    PlatformInput::ScrollWheel(ScrollWheelEvent {
                        position: point(px(120.), px(300.)),
                        delta: ScrollDelta::Pixels(point(px(0.), px(-10000.))),
                        ..Default::default()
                    }),
                    cx,
                );
                window.draw(cx).clear(cx);
                let scrolled = window.render_to_image()?;
                anyhow::ensure!(scrolled != image, "large Org text cannot scroll");
                scrolled.save(settings::data_dir()?.join("ui-tasks-large-scrolled.png"))?;
            }
            Ok(())
        })??;
    }
    view.update_in(cx, |this, _, cx| {
        (this.settings, this.tasks.doc) = original;
        this.apply_settings(cx);
    })?;
    eprintln!(
        "PASS: compact Org typography and semantic colours render in light/dark themes and at 24px"
    );
    Ok(())
}

async fn smoke_productivity(
    view: &WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    // The same event path a user takes: discover rename, type, save, then cancel.
    smoke_key(cx, "cmd-k", None)?;
    for ch in "rename".chars() {
        smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?;
    }
    smoke_key(cx, "enter", Some("\n"))?;
    for ch in "Smoke tab".chars() {
        smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?;
    }
    smoke_key(cx, "enter", Some("\n"))?;
    view.update_in(cx, |this, _, _| -> Result<()> {
        anyhow::ensure!(
            this.drawer.is_none() && this.sessions[this.target].label == "Smoke tab",
            "palette rename did not save only the tab name"
        );
        Ok(())
    })??;
    smoke_key(cx, "cmd-shift-r", None)?;
    smoke_key(cx, "cmd-a", None)?;
    smoke_key(cx, "x", Some("x"))?;
    smoke_key(cx, "escape", None)?;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| this.sessions[this.target].label.clone())? == "Smoke tab",
        "cancel renamed a tab"
    );

    smoke_key(cx, "cmd-k", None)?;
    smoke_key(cx, "down", None)?;
    smoke_key(cx, "up", None)?;
    for ch in "clipboard".chars() {
        smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?;
    }
    view.update_in(cx, |this, _, _| -> Result<()> {
        anyhow::ensure!(
            this.palette_entries().len() == 1 && this.search.index == 0,
            "palette history filtering or keyboard selection failed"
        );
        Ok(())
    })??;
    smoke_key(cx, "enter", Some("\n"))?;
    cx.background_executor()
        .timer(Duration::from_millis(150))
        .await;
    view.update_in(cx, |this, _, cx| -> Result<()> {
        anyhow::ensure!(
            this.drawer.is_none() && this.history.recent("")?.len() == 2,
            "palette unexpectedly ran history selection"
        );
        this.sessions[this.target].terminal.update(cx, |t, _| {
            t.action("select_all");
            t.action("copy_to_clipboard");
        });
        anyhow::ensure!(
            cx.read_from_clipboard()
                .and_then(|c| c.text())
                .unwrap_or_default()
                .contains("printf 'clipboard smoke OK"),
            "palette did not insert history text"
        );
        Ok(())
    })??;
    smoke_key(cx, "ctrl-u", None)?;
    smoke_key(cx, "cmd-k", None)?;
    for ch in "notify when".chars() {
        smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?;
    }
    smoke_key(cx, "enter", Some("\n"))?;
    view.update_in(cx, |this, _, cx| -> Result<()> {
        anyhow::ensure!(
            this.sessions[this.target].notify_on_finish,
            "notification did not arm"
        );
        this.sessions[this.target]
            .terminal
            .update(cx, |t, _| {
                t.insert_text("true")?;
                t.send_enter();
                Ok::<_, String>(())
            })
            .map_err(anyhow::Error::msg)?;
        Ok(())
    })??;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let completed = view.update_in(cx, |this, _, _| {
            !this.sessions[this.target].notify_on_finish
                && this.sessions[this.target]
                    .last
                    .as_ref()
                    .is_some_and(|e| e.command == "true")
        })?;
        if completed {
            break;
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "one-shot completion notification did not complete"
        );
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    // Setup errors are rendered locally. Never contact Spotify or Keychain here.
    smoke_key(cx, "cmd-shift-m", None)?;
    for ch in "invalid".chars() {
        smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?;
    }
    smoke_key(cx, "enter", Some("\n"))?;
    view.update_in(cx, |this, _, _| -> Result<()> {
        anyhow::ensure!(
            !this.music.busy && !this.music.connected && this.music.status.contains("32-character"),
            "invalid Spotify setup was accepted"
        );
        Ok(())
    })??;
    smoke_key(cx, "cmd-a", None)?;
    #[cfg(feature = "visual-check")]
    cx.update(|window, _| -> Result<()> {
        window
            .render_to_image()?
            .save(settings::data_dir()?.join("ui-spotify-setup.png"))?;
        Ok(())
    })??;
    // Render the player against explicitly labelled fixture metadata only. This
    // does not claim a live login; the isolated backend rejects every operation.
    view.update_in(cx, |this, window, cx| {
        this.music.connected = true;
        this.settings.music_visible = true;
        this.music.status = "UI fixture only — no Spotify account connected.".into();
        this.apply_music_event(MusicEvent::Playback(Some(spotify::Playback {
            title: "Fixture track (not live Spotify)".into(),
            artist: "Visual test".into(),
            playing: false,
            progress_ms: 45_000,
            duration_ms: 180_000,
            volume: Some(40),
            device: "Fixture device".into(),
            can_control: true,
            track_url: None,
        })));
        let (title, detail) = this.music_summary();
        assert_eq!(title, "Fixture track (not live Spotify)");
        assert!(detail.contains("Visual test · Paused · 0:45 / 3:00"));
        assert!(!this.music.busy);
        this.music.status = "UI fixture only — no Spotify account connected.".into();
        window.resize(size(px(900.), px(600.)));
        cx.notify();
    })?;
    cx.background_executor()
        .timer(Duration::from_millis(200))
        .await;
    cx.update(|window, cx| window.draw(cx).clear(cx))?;
    #[cfg(feature = "visual-check")]
    cx.update(|window, _| -> Result<()> {
        window
            .render_to_image()?
            .save(settings::data_dir()?.join("ui-spotify-player-fixture.png"))?;
        Ok(())
    })??;
    #[cfg(feature = "visual-check")]
    {
        let original_theme = view.update_in(cx, |this, _, _| this.settings.theme)?;
        for theme in [6, 2] {
            // Light Gruvbox and dark Dracula.
            view.update_in(cx, |this, _, cx| {
                this.settings.theme = theme;
                this.apply_settings(cx);
            })?;
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            cx.update(|window, _| -> Result<()> {
                let image = window.render_to_image()?;
                let scale = window.scale_factor();
                let green_in = |header: bool| {
                    image
                        .enumerate_pixels()
                        .filter(|(x, y, p)| {
                            let in_region = if header {
                                (*y as f32) < 40. * scale
                            } else {
                                *x as f32 > image.width() as f32 - 360. * scale
                                    && (*y as f32) > 60. * scale
                                    && (*y as f32) < 220. * scale
                            };
                            in_region && p[0] == 30 && p[1] == 215 && p[2] == 96
                        })
                        .count()
                };
                anyhow::ensure!(
                    green_in(true) > 50,
                    "Spotify header lost official green on theme {theme}"
                );
                anyhow::ensure!(
                    green_in(false) > 50,
                    "Spotify panel lost official green on theme {theme}"
                );
                image.save(settings::data_dir()?.join(format!("ui-spotify-brand-{theme}.png")))?;
                Ok(())
            })??;
        }
        view.update_in(cx, |this, _, cx| {
            this.settings.theme = original_theme;
            this.apply_settings(cx);
        })?;
    }
    #[cfg(feature = "visual-check")]
    {
        let theme = view.update_in(cx, |this, window, cx| {
            let theme = this.settings.theme;
            this.settings.theme = 6;
            this.music.playback.as_mut().unwrap().playing = true;
            window.resize(size(px(1600.), px(780.)));
            this.apply_settings(cx);
            theme
        })?;
        cx.background_executor()
            .timer(Duration::from_millis(200))
            .await;
        cx.update(|window, cx| -> Result<()> {
            window.draw(cx).clear(cx);
            let image = window.render_to_image()?;
            let y = (14. * window.scale_factor()) as u32;
            let fill = image.get_pixel(image.width() / 2, y);
            anyhow::ensure!(
                fill != image.get_pixel(image.width() / 2, 0),
                "player displaced the quote highlight"
            );
            let matching: Vec<_> = (0..image.width())
                .filter(|&x| image.get_pixel(x, y) == fill)
                .collect();
            anyhow::ensure!(
                (*matching.first().unwrap() as f32 + *matching.last().unwrap() as f32 + 1.
                    - image.width() as f32)
                    .abs()
                    <= 2.,
                "header player moved quote off center"
            );
            image.save(settings::data_dir()?.join("ui-header-player-wide.png"))?;
            Ok(())
        })??;
        view.update_in(cx, |this, window, cx| {
            this.settings.theme = theme;
            window.resize(size(px(900.), px(600.)));
            this.apply_settings(cx);
        })?;
    }
    for (offset, playing) in [(130., false), (130., true), (96., true)] {
        view.update_in(cx, |this, _, cx| {
            this.music.status = "Awaiting isolated header click".into();
            this.music.error = false;
            this.music.playback.as_mut().unwrap().playing = playing;
            cx.notify();
        })?;
        let position =
            cx.update(|window, _| point(window.viewport_size().width - px(offset), px(20.)))?;
        smoke_click(cx, position)?;
        view.update_in(cx, |this, _, _| -> Result<()> {
            anyhow::ensure!(
                this.music.status.contains("isolated") && !this.music.busy,
                "header play/pause/next control did not reach the isolated backend safely"
            );
            Ok(())
        })??;
    }
    view.update_in(cx, |this, window, cx| {
        if this.drawer != Some(Drawer::Music) {
            this.open_drawer(Drawer::Music, window, cx);
        }
        this.drawer_focus.focus(window, cx);
    })?;
    for ch in "coffee".chars() {
        smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?;
    }
    view.update_in(cx, |this, _, _| -> Result<()> {
        anyhow::ensure!(
            this.music.query == "coffee" && this.search.query.is_empty(),
            "music query reused non-music input"
        );
        Ok(())
    })??;
    smoke_key(cx, "enter", Some("\n"))?;
    view.update_in(cx, |this, _, cx| -> Result<()> {
        anyhow::ensure!(
            this.music.status.contains("isolated"),
            "search did not reach the isolated backend"
        );
        this.apply_music_event(MusicEvent::SearchResults {
            query: "old query".into(),
            tracks: vec![],
        });
        anyhow::ensure!(
            this.music.search.is_none(),
            "stale search replaced current results"
        );
        this.apply_music_event(MusicEvent::SearchResults {
            query: "coffee".into(),
            tracks: vec![spotify::Track {
                uri: "spotify:track:4iV5W9uYEdYUVa79Axb7Rh".into(),
                title: "Coffee fixture (not live)".into(),
                artist: "Test artist".into(),
                duration_ms: 180000,
                playable: true,
            }],
        });
        anyhow::ensure!(
            this.music
                .search
                .as_ref()
                .is_some_and(|(_, tracks)| tracks.len() == 1),
            "search results were not stored"
        );
        cx.notify();
        Ok(())
    })??;
    #[cfg(feature = "visual-check")]
    cx.update(|window, cx| -> Result<()> {
        window.draw(cx).clear(cx);
        window
            .render_to_image()?
            .save(settings::data_dir()?.join("ui-spotify-search.png"))?;
        Ok(())
    })??;
    let play_result =
        cx.update(|window, _| point(window.viewport_size().width - px(33.), px(306.)))?;
    smoke_click(cx, play_result)?;
    view.update_in(cx, |this, _, _| -> Result<()> {
        anyhow::ensure!(
            this.music.status.contains("isolated") && !this.music.busy,
            "search result Play did not reach the isolated backend"
        );
        Ok(())
    })??;
    view.update_in(cx, |this, window, cx| -> Result<()> {
        // A fetch error must be visible in the header, not silently look connected.
        this.apply_music_event(MusicEvent::Error {
            message: "Fixture playback unavailable".into(),
            retry_after: Some(Duration::from_secs(30)),
        });
        this.poll_music();
        assert!(!this.music.busy);
        assert!(this.music.retry_remaining().is_some());
        this.music_request(MusicCommand::Refresh, cx);
        assert_eq!(
            this.music_summary(),
            (
                "Spotify needs attention".into(),
                "Fixture playback unavailable".into()
            )
        );
        let mut playback = this.music.playback.clone().unwrap();
        playback.title = "Next fixture track".into();
        playback.playing = true;
        this.music.busy = true;
        this.apply_music_event(MusicEvent::Playback(Some(playback)));
        assert_eq!(this.music_summary().0, "Next fixture track");
        assert!(this.music_summary().1.contains("Playing"));
        assert!(!this.music.busy && !this.music.error);
        assert!(this.music.retry.is_none());
        // Connected mode never polls automatically in the background.
        assert!(!this.poll_music() && !this.music.busy);
        this.apply_music_event(MusicEvent::Playback(None));
        assert_eq!(this.music_summary().0, "No active playback");
        this.music.connected = false;
        this.music.playback = None;
        // Saved accounts stay idle on errors and never auto-retry in the background.
        this.settings.spotify_enabled = true;
        assert_eq!(this.music_summary().0, "Spotify (idle)");
        this.apply_music_event(MusicEvent::Error {
            message: "Fixture offline".into(),
            retry_after: Some(Duration::ZERO),
        });
        assert!(!this.poll_music() && !this.music.busy);
        anyhow::ensure!(
            this.music.status == "Fixture offline",
            "Spotify auto-retried instead of waiting for manual sync"
        );
        // Only an explicit manual sync reaches the worker.
        this.sync_music(cx);
        anyhow::ensure!(
            this.music.status.contains("isolated"),
            "manual Spotify sync did not reach the isolated backend"
        );
        // Failures that need a reconnect never auto-retry either.
        this.apply_music_event(MusicEvent::Error {
            message: "Fixture authorization rejected".into(),
            retry_after: None,
        });
        assert!(!this.poll_music() && !this.music.busy);
        anyhow::ensure!(
            this.music.status == "Fixture authorization rejected",
            "Spotify retried a failure that needs reconnecting"
        );
        // Cancellation wins over an in-flight successful response, including
        // when Keychain cleanup fails. A restart must stay opted out.
        this.music.connected = true;
        this.begin_music_disconnect();
        this.apply_music_event(MusicEvent::Connected);
        this.apply_music_event(MusicEvent::Playback(Some(spotify::Playback {
            title: "Cancelled connection".into(),
            artist: String::new(),
            playing: true,
            progress_ms: 0,
            duration_ms: 1,
            volume: None,
            device: "Fixture only".into(),
            can_control: true,
            track_url: None,
        })));
        this.apply_music_event(MusicEvent::SearchResults {
            query: "coffee".into(),
            tracks: vec![],
        });
        anyhow::ensure!(
            this.music.search.is_none() && this.music.query.is_empty(),
            "disconnect retained search results"
        );
        this.apply_music_event(MusicEvent::Stopped);
        this.apply_music_event(MusicEvent::Error {
            message: "Fixture Keychain deletion failed".into(),
            retry_after: Some(Duration::from_secs(30)),
        });
        this.poll_music();
        anyhow::ensure!(
            this.music.disconnect_pending
                && !this.music.connected
                && this.music.playback.is_none()
                && !Settings::load()?.spotify_enabled
                && this.music.retry.is_none()
                && this.music.status == "Fixture Keychain deletion failed",
            "failed credential deletion restored playback or startup opt-in"
        );
        this.apply_music_event(MusicEvent::Disconnected { removed: true });
        anyhow::ensure!(
            !this.music.disconnect_pending,
            "successful cleanup left Disconnect pending"
        );

        // A failed query must never leave results from the previous query selectable.
        let broken_path = settings::data_dir()?.join("broken-history.sqlite3");
        let broken = History::open(&broken_path)?;
        rusqlite::Connection::open(&broken_path)?.execute_batch("DROP TABLE commands")?;
        let history = std::mem::replace(&mut this.history, broken);
        this.search.history_rows = history.recent("")?;
        anyhow::ensure!(
            !this.search.history_rows.is_empty(),
            "missing history failure fixture"
        );
        this.open_search(SearchFilter::History, window, cx);
        anyhow::ensure!(
            this.search.history_rows.is_empty()
                && this
                    .search
                    .notice
                    .as_deref()
                    .is_some_and(|n| n.starts_with("History:")),
            "failed query left stale history results or no visible error"
        );
        this.history = history;
        this.close_drawer(window, cx);
        this.music.error = false;
        this.settings.music_visible = false;
        this.music.status = "Connect your Spotify Premium account.".into();
        window.resize(size(px(1240.), px(780.)));
        cx.notify();
        Ok(())
    })??;
    smoke_key(cx, "escape", None)?;
    smoke_key(cx, "cmd-k", None)?;
    #[cfg(feature = "visual-check")]
    cx.update(|window, _| -> Result<()> {
        window
            .render_to_image()?
            .save(settings::data_dir()?.join("ui-palette.png"))?;
        Ok(())
    })??;
    smoke_key(cx, "escape", None)?;
    Ok(())
}

async fn smoke_ports(view: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext) -> Result<()> {
    smoke_key(cx, "cmd-k", None)?;
    for ch in "port doctor".chars() {
        smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?;
    }
    smoke_key(cx, "enter", Some("\n"))?;
    view.update_in(cx, |this, _, cx| -> Result<()> {
        anyhow::ensure!(
            this.drawer == Some(Drawer::Ports) && !this.port_doctor.busy(),
            "palette did not open offline Port Doctor"
        );
        let roots = this.port_roots();
        anyhow::ensure!(
            roots.len() == this.sessions.len(),
            "shell PID identity was not associated with its tab: roots={roots:?}, sessions={:?}",
            this.sessions
                .iter()
                .map(|s| (&s.id, s.exited, s.bridge.process_stamp(), s.process))
                .collect::<Vec<_>>()
        );
        let root = &roots[0];
        this.port_doctor.rows = vec![
            crate::ports::Listener {
                identity: root.identity,
                name: "node".into(),
                address: "127.0.0.1:3000".into(),
                port: 3000,
                ipv6: false,
                cwd: Some("/work/demo-app".into()),
                tab: Some(root.tab.clone()),
                stoppable: true,
            },
            crate::ports::Listener {
                identity: root.identity,
                name: "postgres".into(),
                address: "[::1]:5432".into(),
                port: 5432,
                ipv6: true,
                cwd: None,
                tab: None,
                stoppable: false,
            },
        ];
        this.port_doctor.has_snapshot = true;
        this.port_doctor.message = "2 TCP listeners · offline fixture snapshot".into();
        cx.notify();
        Ok(())
    })??;
    for ch in "3000".chars() {
        smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?;
    }
    view.update_in(cx, |this, _, _| -> Result<()> {
        anyhow::ensure!(
            this.search.query == "3000"
                && this
                    .port_doctor
                    .rows
                    .iter()
                    .filter(|r| r.matches(&this.search.query))
                    .count()
                    == 1,
            "port filter did not use drawer input"
        );
        Ok(())
    })??;
    smoke_key(cx, "cmd-a", None)?;
    cx.background_executor()
        .timer(Duration::from_millis(150))
        .await;
    view.update_in(cx, |_, window, _| -> Result<()> {
        #[cfg(feature = "visual-check")]
        window
            .render_to_image()?
            .save(settings::data_dir()?.join("ui-port-doctor.png"))?;
        let _ = window;
        Ok(())
    })??;

    let inspect = cx.update(|w, _| point(w.viewport_size().width - px(45.), px(235.)))?;
    smoke_click(cx, inspect)?;
    view.update_in(cx, |this, window, _| -> Result<()> {
        anyhow::ensure!(
            this.port_doctor.inspected.is_some(),
            "Inspect did not expand process details"
        );
        #[cfg(feature = "visual-check")]
        window
            .render_to_image()?
            .save(settings::data_dir()?.join("ui-port-details.png"))?;
        let _ = window;
        Ok(())
    })??;
    smoke_click(cx, inspect)?;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| this.port_doctor.inspected.is_none())?,
        "Less did not collapse details"
    );

    let answer = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = std::rc::Rc::new(std::cell::Cell::new(0));
    let response = answer.clone();
    let prompts = count.clone();
    cx.update(|_, cx| {
        cx.set_prompt_builder(move |_, _, _, _, handle, window, cx| {
            prompts.set(prompts.get() + 1);
            let prompt = cx.new(|cx| SmokePrompt(cx.focus_handle()));
            let result = handle.with_view(prompt.clone(), window, cx);
            let answer = response.get();
            cx.defer(move |cx| prompt.update(cx, |_, cx| cx.emit(PromptResponse(answer))));
            result
        })
    })?;
    let external_stop = cx.update(|w, _| point(w.viewport_size().width - px(198.), px(452.)))?;
    smoke_click(cx, external_stop)?;
    anyhow::ensure!(count.get() == 0, "external process Stop was enabled");
    let stop = cx.update(|w, _| point(w.viewport_size().width - px(122.), px(315.)))?;
    for value in [0, 1] {
        answer.set(value);
        smoke_click(cx, stop)?;
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
        view.update_in(cx, |this, _, _| -> Result<()> {
            anyhow::ensure!(
                !this.port_doctor.confirming && !this.port_doctor.busy(),
                "stop confirmation or offline guard failed"
            );
            if value == 1 {
                anyhow::ensure!(
                    this.port_doctor.message.contains("no signal sent"),
                    "isolated Stop escaped its guard"
                );
            }
            Ok(())
        })??;
        anyhow::ensure!(
            count.get() == value + 1,
            "Stop did not ask for confirmation"
        );
    }
    cx.update(|_, cx| cx.reset_prompt_builder())?;
    // Restore the one-line fixture status so hit targets remain deterministic.
    view.update_in(cx, |this, _, cx| {
        this.port_doctor.message = "2 TCP listeners · offline fixture snapshot".into();
        cx.notify();
    })?;
    let go_tab = cx.update(|w, _| point(w.viewport_size().width - px(190.), px(315.)))?;
    smoke_click(cx, go_tab)?;
    view.update_in(cx, |this, window, cx| -> Result<()> {
        anyhow::ensure!(
            this.drawer.is_none()
                && this.sessions[this.target]
                    .terminal
                    .read(cx)
                    .is_focused(window),
            "Go to tab did not restore terminal focus"
        );
        Ok(())
    })??;
    smoke_key(cx, "cmd-,", None)?;
    let settings_entry = cx.update(|w, _| point(w.viewport_size().width - px(170.), px(112.)))?;
    smoke_click(cx, settings_entry)?;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| this.drawer == Some(Drawer::Ports))?,
        "Settings Port Doctor entry did not open"
    );
    view.update_in(cx, |this, _, cx| {
        this.port_doctor.message.clear();
        cx.notify();
    })?;
    let refresh = cx.update(|w, _| point(w.viewport_size().width - px(50.), px(160.)))?;
    smoke_click(cx, refresh)?;
    view.update_in(cx, |this, _, _| -> Result<()> {
        anyhow::ensure!(
            this.port_doctor.message.contains("live scanning disabled") && !this.port_doctor.busy(),
            "Refresh did not respect smoke isolation"
        );
        Ok(())
    })??;
    smoke_key(cx, "escape", None)?;
    Ok(())
}

async fn smoke_developer_tools(
    view: &WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    // Open a second tab so we can verify Cmd+1..8 tab jumping and passive
    // unfocused failure indicators.
    smoke_key(cx, "cmd-t", None)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let ready = view.update_in(cx, |this, _, _| {
            this.sessions.len() == 2 && !this.sessions[1].aliases.is_empty()
        })?;
        if ready {
            break;
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "second tab did not reach prompt for developer-tools smoke"
        );
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }

    // Run a failing command in tab 0 while tab 1 stays focused.
    let history_before = view.update_in(cx, |this, _, cx| -> Result<usize> {
        anyhow::ensure!(this.target == 1, "new tab was not focused");
        let count = this.history.recent("")?.len();
        this.sessions[0]
            .terminal
            .update(cx, |t, _| {
                t.insert_text("false")?;
                t.send_enter();
                Ok::<_, String>(())
            })
            .map_err(anyhow::Error::msg)?;
        Ok(count)
    })??;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let flagged =
            view.update_in(cx, |this, _, _| this.sessions[0].unseen_failure == Some(1))?;
        if flagged {
            break;
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "unfocused non-zero exit did not flag background failure"
        );
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }

    smoke_key(cx, "cmd-1", None)?;
    view.update_in(cx, |this, _, _| -> Result<()> {
        anyhow::ensure!(
            this.target == 0 && this.sessions[0].unseen_failure.is_none(),
            "Cmd+1 did not switch to tab 1 or clear unseen_failure"
        );
        Ok(())
    })??;
    smoke_key(cx, "cmd-2", None)?;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| this.target == 1)?,
        "Cmd+2 did not jump to tab 2"
    );
    smoke_key(cx, "cmd-1", None)?;

    // Pinned runbooks + folder-scoped history + Command Palette insertion.
    let cwd0 = view.update_in(cx, |this, _, cx| {
        let cwd = this.sessions[0].cwd.clone();
        this.toggle_pin("echo pinned-smoke", &cwd, cx);
        cwd
    })?;
    smoke_key(cx, "cmd-shift-h", None)?;
    view.update_in(cx, |this, _, _| -> Result<()> {
        anyhow::ensure!(
            this.drawer == Some(Drawer::Search)
                && this.search.filter == SearchFilter::History
                && this.search.scope == HistoryScope::AllFolders,
            "History drawer did not start at AllFolders scope"
        );
        Ok(())
    })??;
    smoke_key(cx, "tab", None)?;
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| this.search.scope
            == HistoryScope::ThisFolder)?,
        "Tab did not switch History scope to ThisFolder"
    );
    smoke_key(cx, "tab", None)?;
    view.update_in(cx, |this, _, _| -> Result<()> {
        anyhow::ensure!(
            this.search.scope == HistoryScope::Pinned
                && this
                    .search_entries()
                    .iter()
                    .any(|e| e.label == "echo pinned-smoke"),
            "Pinned scope did not show pinned command"
        );
        Ok(())
    })??;
    smoke_key(cx, "escape", None)?;

    smoke_key(cx, "cmd-k", None)?;
    for ch in "pinned-smoke".chars() {
        smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?;
    }
    view.update_in(cx, |this, _, _| -> Result<()> {
        anyhow::ensure!(
            this.palette_entries()
                .iter()
                .any(|e| e.label == "echo pinned-smoke"),
            "active-folder pinned runbook missing from Cmd+K palette"
        );
        Ok(())
    })??;
    smoke_key(cx, "enter", Some("\n"))?;
    cx.background_executor()
        .timer(Duration::from_millis(150))
        .await;
    view.update_in(cx, |this, _, cx| -> Result<()> {
        anyhow::ensure!(
            this.drawer.is_none()
                && this.sessions[0].running.is_none()
                && this.history.recent("")?.len() == history_before + 1,
            "pinned command from palette executed instead of inserting"
        );
        this.toggle_pin("echo pinned-smoke", &cwd0, cx);
        Ok(())
    })??;
    smoke_key(cx, "ctrl-u", None)?;

    // Git & Projects drawer: isolated guard, fixture filtering, safe path insert,
    // switching to an open project tab, and opening a new tab in a fixture folder.
    let project_dir = settings::data_dir()?.join("proj 'dir");
    fs::create_dir_all(project_dir.join("src"))?;
    fs::write(project_dir.join("src/hello world.rs"), "fn main() {}\n")?;
    fs::write(project_dir.join("TODO.org"), "* TODO Project task\n")?;

    smoke_key(cx, "cmd-p", None)?;
    view.update_in(cx, |this, _, cx| -> Result<()> {
        anyhow::ensure!(
            this.drawer == Some(Drawer::Git)
                && !this.git_doctor.busy()
                && this.git_doctor.message.contains("live scanning disabled"),
            "Cmd+P did not open offline-guarded Git & Projects drawer"
        );
        this.git_doctor.snapshot = Some(crate::git::Snapshot {
            repo_root: Some(project_dir.clone()),
            branch: Some("feat/smoke".into()),
            ahead: 1,
            behind: 0,
            files: vec![crate::git::ChangedFile {
                status: "M".into(),
                rel_path: "src/hello world.rs".into(),
                abs_path: project_dir.join("src/hello world.rs"),
            }],
            projects: vec![
                crate::git::ProjectEntry {
                    name: "home".into(),
                    path: PathBuf::from(&cwd0),
                    branch: None,
                    is_worktree: false,
                    org_candidate: None,
                },
                crate::git::ProjectEntry {
                    name: "proj 'dir".into(),
                    path: project_dir.clone(),
                    branch: Some("feat/smoke".into()),
                    is_worktree: true,
                    org_candidate: Some(project_dir.join("TODO.org")),
                },
            ],
        });
        this.git_doctor.has_snapshot = true;
        this.git_doctor.message = "feat/smoke · 1 changed".into();
        cx.notify();
        Ok(())
    })??;

    for ch in "hello".chars() {
        smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?;
    }
    anyhow::ensure!(
        view.update_in(cx, |this, _, _| this.git_items().len() == 1)?,
        "Git & Projects filter did not narrow fixture items"
    );
    smoke_key(cx, "cmd-a", None)?;
    #[cfg(feature = "visual-check")]
    cx.update(|window, cx| -> Result<()> {
        window.draw(cx).clear(cx);
        window
            .render_to_image()?
            .save(settings::data_dir()?.join("ui-git-projects.png"))?;
        Ok(())
    })??;

    view.update_in(cx, |this, window, cx| -> Result<()> {
        this.insert(&crate::shell::quote("src/hello world.rs"), window, cx);
        anyhow::ensure!(
            this.drawer.is_none() && this.sessions[0].running.is_none(),
            "Git path insertion executed or kept drawer open"
        );
        this.open_project_tab(&project_dir, window, cx);
        anyhow::ensure!(
            this.sessions.len() == 3 && this.target == 2,
            "open_project_tab did not create a new project tab"
        );
        this.open_project_tab(std::path::Path::new(&cwd0), window, cx);
        anyhow::ensure!(
            this.sessions.len() == 3 && this.target == 0,
            "open_project_tab duplicated an already-open folder tab"
        );
        Ok(())
    })??;
    smoke_key(cx, "ctrl-u", None)?;

    // Wait for the new project tab's shell to reach its prompt before exiting it.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let ready = view.update_in(cx, |this, _, _| {
            this.sessions.len() == 3 && !this.sessions[2].aliases.is_empty()
        })?;
        if ready {
            break;
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "project tab did not reach its prompt"
        );
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }

    // Cleanly exit the two temporary tabs created by this check so downstream
    // smoke steps start from the single baseline session.
    let baseline_id = view.update_in(cx, |this, _, _| this.sessions[0].id.clone())?;
    smoke_tab_groups_and_rearrange(view, cx).await?;

    let extra_ids: Vec<String> = view.update_in(cx, |this, _, cx| {
        let ids = this
            .sessions
            .iter()
            .filter(|s| s.id != baseline_id)
            .map(|s| s.id.clone())
            .collect();
        for s in &this.sessions {
            if s.id != baseline_id {
                s.terminal.update(cx, |t, _| {
                    let _ = t.insert_text("exit");
                    t.send_enter();
                });
            }
        }
        ids
    })?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let remaining = view.update_in(cx, |this, _, _| {
            this.sessions.iter().any(|s| extra_ids.contains(&s.id))
        })?;
        if !remaining {
            break;
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "temporary developer-tools smoke tabs did not exit"
        );
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    view.update_in(cx, |this, _, _| {
        this.git_doctor.snapshot = None;
        this.git_doctor.has_snapshot = false;
        this.git_doctor.message.clear();
        this.search.scope = HistoryScope::AllFolders;
    })?;
    eprintln!(
        "PASS: Cmd+1..8 tab jumping, background failure dots, pinned/folder-scoped history, and Git & Projects drawer"
    );
    Ok(())
}

async fn smoke_tab_groups_and_rearrange(
    view: &WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    let (id0, id1, id2) = view.update_in(cx, |this, _, _| {
        anyhow::ensure!(
            this.sessions.len() == 3,
            "expected 3 open tabs for tab groups check"
        );
        Ok::<_, anyhow::Error>((
            this.sessions[0].id.clone(),
            this.sessions[1].id.clone(),
            this.sessions[2].id.clone(),
        ))
    })??;

    smoke_key(cx, "cmd-shift-g", None)?;
    view.update_in(cx, |this, _, cx| -> Result<()> {
        anyhow::ensure!(
            this.drawer == Some(Drawer::TabGroups),
            "Cmd+Shift+G did not open Tab groups & reorder drawer"
        );
        this.tab_groups.selected_tabs.clear();
        this.tab_groups.selected_tabs.insert(id0.clone());
        this.tab_groups.selected_tabs.insert(id1.clone());
        cx.notify();
        Ok(())
    })??;
    for ch in "API".chars() {
        smoke_key(cx, &ch.to_string(), Some(&ch.to_string()))?;
    }
    smoke_key(cx, "enter", Some("\n"))?;

    let group_id = view.update_in(cx, |this, _, _| -> Result<u64> {
        anyhow::ensure!(
            this.tab_groups.groups.len() == 1 && this.tab_groups.groups[0].name == "API",
            "multi-tab group was not created"
        );
        let gid = this.tab_groups.groups[0].id;
        anyhow::ensure!(
            this.sessions[0].group_id == Some(gid)
                && this.sessions[1].group_id == Some(gid)
                && this.sessions[2].group_id.is_none(),
            "selected tabs did not join the new group contiguously"
        );
        Ok(gid)
    })??;

    #[cfg(feature = "visual-check")]
    cx.update(|window, cx| -> Result<()> {
        window.draw(cx).clear(cx);
        window
            .render_to_image()?
            .save(settings::data_dir()?.join("ui-tab-groups.png"))?;
        Ok(())
    })??;

    // Select tab 2 outside the group, collapse the group, then Cmd+1 back into
    // it to confirm auto-expand and visual strip indexing.
    smoke_key(cx, "cmd-3", None)?;
    view.update_in(cx, |this, _, cx| -> Result<()> {
        this.toggle_group_collapsed(group_id, cx);
        anyhow::ensure!(
            this.tab_groups.groups[0].collapsed,
            "tab group did not collapse"
        );
        anyhow::ensure!(
            this.tab_strip_index(2) == Some(1),
            "collapsed group did not fold tab strip indices cleanly"
        );
        Ok(())
    })??;
    smoke_key(cx, "cmd-1", None)?;
    view.update_in(cx, |this, _, _| -> Result<()> {
        anyhow::ensure!(
            !this.tab_groups.groups[0].collapsed && this.sessions[this.target].id == id0,
            "Cmd+1 did not focus and auto-expand collapsed group member"
        );
        Ok(())
    })??;

    // Rearrange tabs inside the group via Ctrl+Cmd+Right, then drag/drop tab 2
    // into the group via drop_tab_on_tab, and ungroup safely without closing shells.
    smoke_key(cx, "ctrl-cmd-right", None)?;
    view.update_in(cx, |this, window, cx| -> Result<()> {
        anyhow::ensure!(
            this.sessions[0].id == id1
                && this.sessions[1].id == id0
                && this.sessions[this.target].id == id0,
            "Ctrl+Cmd+Right did not reorder active tab while preserving identity"
        );
        this.drop_tab_on_tab(&id2, &id0, window, cx);
        anyhow::ensure!(
            this.sessions.iter().all(|s| s.group_id == Some(group_id)),
            "drop_tab_on_tab did not adopt destination group"
        );
        this.dissolve_group(group_id, cx);
        anyhow::ensure!(
            this.tab_groups.groups.is_empty()
                && this.sessions.len() == 3
                && this.sessions.iter().all(|s| s.terminal.read(cx).is_alive()),
            "ungrouping closed or lost terminal sessions"
        );
        Ok(())
    })??;
    smoke_key(cx, "escape", None)?;

    // Zoom in / out / reset must stay synchronized in app settings and Ghostty.
    let before_frames = view.update_in(cx, |this, _, cx| {
        this.sessions[this.target]
            .terminal
            .update(cx, |t, _| t.rendered_frames())
    })?;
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
    cx.background_executor()
        .timer(Duration::from_millis(150))
        .await;
    let after_frames = view.update_in(cx, |this, _, cx| {
        this.sessions[this.target]
            .terminal
            .update(cx, |t, _| t.rendered_frames())
    })?;
    anyhow::ensure!(
        after_frames >= before_frames,
        "terminal stopped rendering after zoom changes"
    );
    Ok(())
}
