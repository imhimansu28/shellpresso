// Adapted from gpui-libghostty 0.3.1 (MIT). See THIRD_PARTY_NOTICES.md.
// Local additions: app config reload, safe insertion, dropped paths and focus access.
use gpui::{
    AppContext as _, Bounds, ClipboardItem, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, KeyUpEvent, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, Pixels, Render, ScrollDelta, ScrollWheelEvent, Styled as _, Subscription,
    Task, Window, canvas, div,
};

use gpui_libghostty::__private::{KeyAction, Modifiers, MouseButton, MouseState, NativeSurface};
use gpui_libghostty::TerminalOptions;
/// A GPUI entity backed by Ghostty's native Metal or Wayland/OpenGL surface.
pub struct Terminal {
    surface: NativeSurface,
    _theme: gpui_libghostty::__private::TerminalThemeState,
    focus: FocusHandle,
    bounds: Bounds<Pixels>,
    tick_task: Option<Task<()>>,
    visible: bool,
    window_focused: bool,
    /// Buttons pressed inside the terminal and not yet released.
    pressed: Vec<gpui::MouseButton>,
    _subscriptions: Vec<Subscription>,
}

impl Terminal {
    /// Spawns the configured command and attaches its native surface to `window`.
    pub fn spawn<T: 'static>(
        options: TerminalOptions,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Result<Entity<Self>, String> {
        let focus_on_spawn = options.focus_on_spawn;
        // SAFETY: GPUI owns the parent window; this entity services and drops
        // its native child on the window's UI thread, as in the native adapter.
        let (surface, theme) = unsafe {
            gpui_libghostty::__private::spawn_surface(
                options,
                window,
                f64::from(window.scale_factor()),
            )?
        };
        let focus = cx.focus_handle();
        if focus_on_spawn {
            focus.focus(window, cx);
        }
        Ok(cx.new(|cx| {
            let subscriptions = vec![
                cx.on_focus(&focus, window, |terminal: &mut Self, window, _| {
                    terminal.sync_focus(window)
                }),
                cx.on_blur(&focus, window, |terminal: &mut Self, window, _| {
                    terminal.sync_focus(window)
                }),
                cx.observe_window_activation(window, |terminal: &mut Self, window, _| {
                    terminal.sync_focus(window)
                }),
            ];
            let mut terminal = Self {
                surface,
                _theme: theme,
                focus,
                bounds: Bounds::default(),
                tick_task: None,
                visible: true,
                window_focused: false,
                pressed: Vec::new(),
                _subscriptions: subscriptions,
            };
            terminal.sync_focus(window);
            // Start servicing Ghostty wakeups on spawn so background tabs
            // opened and switched away before first paint still detect exit.
            terminal.start_ticking(cx);
            terminal
        }))
    }

    pub fn apply_config(&mut self, path: &std::path::Path) -> Result<(), String> {
        let path =
            std::ffi::CString::new(path.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
        if self.surface.update_theme(false, Some(&path)) {
            Ok(())
        } else {
            Err("Ghostty configuration could not be applied".into())
        }
    }
    pub fn insert_text(&mut self, text: &str) -> Result<(), String> {
        // App actions insert a single logical line, never an Enter/escape sequence.
        // Multiline/control-containing history stays copy-only.
        if text.chars().any(|c| c.is_control()) {
            return Err(
                "Contains control characters or multiple lines. Copy and review before pasting."
                    .into(),
            );
        }
        let text = std::ffi::CString::new(text).map_err(|e| e.to_string())?;
        self.surface.text(&text);
        Ok(())
    }
    pub fn action(&mut self, action: &str) -> bool {
        std::ffi::CString::new(action).is_ok_and(|action| self.surface.binding_action(&action))
    }
    pub fn is_focused(&self, window: &Window) -> bool {
        self.visible && self.focus.is_focused(window)
    }
    pub fn search_status(&self) -> (Option<usize>, Option<usize>) {
        self.surface.search_status()
    }
    #[cfg(feature = "smoke-test")]
    pub fn rendered_frames(&mut self) -> u64 {
        self.surface.frame_count()
    }
    /// Capture only this test terminal's native Metal surface, never the desktop.
    #[cfg(feature = "visual-check")]
    pub fn save_frame(&mut self, path: &std::path::Path) -> anyhow::Result<()> {
        let mut image = self
            .surface
            .snapshot_frame()
            .map_err(anyhow::Error::msg)?
            .into_buffer();
        // The upstream snapshot stores native BGRA bytes in an RGBA container.
        for pixel in image.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        image.save(path)?;
        Ok(())
    }

    #[cfg(feature = "smoke-test")]
    pub fn send_enter(&mut self) {
        self.surface
            .send_key(KeyAction::Press, "enter", None, Modifiers::empty());
        self.surface
            .send_key(KeyAction::Release, "enter", None, Modifiers::empty());
    }
    pub fn is_alive(&self) -> bool {
        self.surface.is_alive()
    }

    pub fn focus<T>(&mut self, window: &mut Window, cx: &mut Context<T>) {
        self.set_visible(true);
        self.focus.focus(window, cx);
        self.sync_focus(window);
    }

    /// Shows or hides the native child without changing GPUI keyboard focus.
    /// Hidden surfaces remain hidden across layout, resize, and scale changes.
    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        self.surface.set_visible(visible);
        self.surface.set_focus(self.visible && self.window_focused);
    }

    fn sync_focus(&mut self, window: &Window) {
        self.window_focused = self.focus.is_focused(window) && window.is_window_active();
        self.surface.set_focus(self.visible && self.window_focused);
    }

    fn start_ticking(&mut self, cx: &mut Context<Self>) {
        if self.tick_task.is_some() {
            return;
        }
        self.surface.tick();
        self.service_clipboard(cx);
        let wakeup = self.surface.wakeup();
        let terminal = cx.entity().downgrade();
        self.tick_task = Some(cx.spawn(async move |_, cx| {
            loop {
                wakeup.wait().await;
                let updated = terminal.update(cx, |terminal, cx| {
                    // Ghostty draws its native child during the tick; GPUI has no
                    // terminal pixels to repaint for this wakeup.
                    terminal.surface.tick();
                    terminal.service_clipboard(cx);
                });
                if updated.is_err() {
                    break;
                }
            }
        }));
    }

    fn service_clipboard(&mut self, cx: &mut Context<Self>) {
        self.surface.service_clipboard_read(|selection| {
            let item = if selection {
                #[cfg(any(target_os = "linux", target_os = "freebsd"))]
                {
                    cx.read_from_primary()
                }
                #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
                {
                    cx.read_from_clipboard()
                }
            } else {
                cx.read_from_clipboard()
            };
            item.and_then(|item| item.text()).unwrap_or_default()
        });

        while let Some(write) = self.surface.take_clipboard_write() {
            let item = ClipboardItem::new_string(write.text);
            if write.selection {
                #[cfg(any(target_os = "linux", target_os = "freebsd"))]
                cx.write_to_primary(item);
                #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
                cx.write_to_clipboard(item);
            } else {
                cx.write_to_clipboard(item);
            }
        }
    }

    fn update_frame(&mut self, bounds: Bounds<Pixels>, scale_factor: f64) {
        self.bounds = bounds;
        self.surface.set_frame(
            f64::from(f32::from(bounds.origin.x)),
            f64::from(f32::from(bounds.origin.y)),
            f64::from(f32::from(bounds.size.width)),
            f64::from(f32::from(bounds.size.height)),
            scale_factor,
        );
    }

    fn key_down(&mut self, event: &KeyDownEvent) {
        self.send_key(
            if event.is_held {
                KeyAction::Repeat
            } else {
                KeyAction::Press
            },
            &event.keystroke,
        );
    }

    fn key_up(&mut self, event: &KeyUpEvent) {
        self.send_key(KeyAction::Release, &event.keystroke);
    }

    fn send_key(&mut self, action: KeyAction, keystroke: &gpui::Keystroke) {
        self.surface.send_key(
            action,
            &keystroke.key,
            keystroke.key_char.as_deref(),
            modifiers(keystroke.modifiers),
        );
    }

    fn mouse_position(&mut self, position: gpui::Point<Pixels>, input_modifiers: gpui::Modifiers) {
        let x = f64::from(f32::from(position.x - self.bounds.origin.x));
        let y = f64::from(f32::from(position.y - self.bounds.origin.y));
        self.surface
            .mouse_position(x, y, modifiers(input_modifiers));
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.sync_focus(window);
        self.mouse_position(event.position, event.modifiers);
        if !self.pressed.contains(&event.button) {
            self.pressed.push(event.button);
        }
        self.surface.mouse_button(
            MouseState::Press,
            mouse_button(event.button),
            modifiers(event.modifiers),
        );
    }

    fn mouse_up(&mut self, event: &MouseUpEvent) {
        self.pressed.retain(|button| *button != event.button);
        self.mouse_position(event.position, event.modifiers);
        self.surface.mouse_button(
            MouseState::Release,
            mouse_button(event.button),
            modifiers(event.modifiers),
        );
    }

    fn scroll(&mut self, event: &ScrollWheelEvent) {
        self.mouse_position(event.position, event.modifiers);
        let (x, y, precision) = match event.delta {
            ScrollDelta::Pixels(delta) => (
                f64::from(f32::from(delta.x)),
                f64::from(f32::from(delta.y)),
                true,
            ),
            ScrollDelta::Lines(delta) => (f64::from(delta.x), f64::from(delta.y), false),
        };
        self.surface.mouse_scroll(x, y, precision);
    }
}

impl Render for Terminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_focus(window);
        self.start_ticking(cx);
        let terminal = cx.entity().downgrade();
        let mut element = div()
            .on_drop(
                cx.listener(|terminal, paths: &gpui::ExternalPaths, window, cx| {
                    // Paths with control characters can't be inserted safely;
                    // skip only those instead of silently dropping the batch.
                    let text = paths
                        .0
                        .iter()
                        .map(|p| p.to_string_lossy())
                        .filter(|p| !p.chars().any(char::is_control))
                        .map(|p| crate::shell::quote(&p))
                        .collect::<Vec<_>>()
                        .join(" ");
                    if !text.is_empty() {
                        let _ = terminal.insert_text(&format!("{text} "));
                    }
                    terminal.focus(window, cx);
                }),
            )
            .key_context("Terminal")
            .track_focus(&self.focus)
            .size_full()
            .min_h_0()
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let scale_factor = f64::from(window.scale_factor());
                        let _ = terminal.update(cx, |terminal, _| {
                            terminal.update_frame(bounds, scale_factor);
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .on_key_down(cx.listener(|terminal, event, _, _| terminal.key_down(event)))
            .on_key_up(cx.listener(|terminal, event, _, _| terminal.key_up(event)))
            .on_mouse_move(cx.listener(|terminal, event: &MouseMoveEvent, _, _| {
                terminal.mouse_position(event.position, event.modifiers);
            }));
        for button in [
            gpui::MouseButton::Left,
            gpui::MouseButton::Middle,
            gpui::MouseButton::Right,
        ] {
            element = element
                .on_mouse_down(
                    button,
                    cx.listener(|terminal, event, window, cx| {
                        terminal.mouse_down(event, window, cx)
                    }),
                )
                .on_mouse_up(
                    button,
                    cx.listener(|terminal, event, _, _| terminal.mouse_up(event)),
                )
                // A drag released over the sidebar, header or outside the window
                // must still release the button, or Ghostty keeps selecting.
                .on_mouse_up_out(
                    button,
                    cx.listener(|terminal, event: &MouseUpEvent, _, _| {
                        if terminal.pressed.contains(&event.button) {
                            terminal.mouse_up(event);
                        }
                    }),
                );
        }
        element.on_scroll_wheel(cx.listener(|terminal, event, _, _| terminal.scroll(event)))
    }
}

fn modifiers(value: gpui::Modifiers) -> Modifiers {
    let mut result = Modifiers::empty();
    if value.shift {
        result.insert(Modifiers::SHIFT);
    }
    if value.control {
        result.insert(Modifiers::CONTROL);
    }
    if value.alt {
        result.insert(Modifiers::ALT);
    }
    if value.platform {
        result.insert(Modifiers::SUPER);
    }
    result
}

fn mouse_button(value: gpui::MouseButton) -> MouseButton {
    match value {
        gpui::MouseButton::Left => MouseButton::Left,
        gpui::MouseButton::Right => MouseButton::Right,
        gpui::MouseButton::Middle => MouseButton::Middle,
        _ => MouseButton::Unknown,
    }
}

/// The shim calls this on a later main-queue turn, outside GPUI's event and
/// tick handlers, so the native modal can't re-enter borrowed app state.
/// OSC clipboard reads/writes are not approved by this function.
pub fn approve_paste(text: &str) -> bool {
    unsafe extern "C" {
        fn gpui_ghostty_confirm_paste(text: *const std::ffi::c_char) -> bool;
    }
    std::ffi::CString::new(text).is_ok_and(|text| {
        // SAFETY: the shim checks the main thread and borrows the NUL-terminated string.
        unsafe { gpui_ghostty_confirm_paste(text.as_ptr()) }
    })
}
