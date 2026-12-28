//! Keyboard, pointer and clipboard input for a remote desktop.

use super::*;

/// Scrolled distance that counts as one wheel click.
const WHEEL_STEP: f32 = 24.;
/// Two presses of Escape this close together leave full screen.
const DOUBLE_ESCAPE: Duration = Duration::from_millis(500);

impl DesktopView {
    pub(super) fn key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &ev.keystroke;
        if ks.key == "escape" && ks.modifiers == Modifiers::none() && window.is_fullscreen() {
            let now = Instant::now();
            if self
                .escaped
                .take()
                .is_some_and(|at| now - at < DOUBLE_ESCAPE)
            {
                window.toggle_fullscreen();
                cx.stop_propagation();
                return;
            }
            self.escaped = Some(now);
        }
        if !matches!(self.state, State::Shown { .. }) {
            return;
        }
        if crate::platform::terminal_chord(ks.modifiers) == Some(false) && ks.key == "v" {
            self.paste(cx);
            cx.stop_propagation();
            return;
        }
        // A Mac shortcut, as Windows has it, unless Wiz uses those keys itself.
        if matches!(self.source, Source::Rdp { .. })
            && let Some(keys) = crate::platform::remote_shortcut(ks.modifiers, &ks.key)
            && crate::shortcuts::taken_by(&ks.unparse(crate::platform::OS), "").is_none()
        {
            self.chord(&keys);
            cx.stop_propagation();
            return;
        }
        // The platform key (Cmd) stays with Wiz's own shortcuts.
        if ks.modifiers.platform {
            return;
        }
        // With Control or Alt held the typed character is a stand-in; the key counts.
        let typed = (!ks.modifiers.control && !ks.modifiers.alt)
            .then_some(ks.key_char.as_deref())
            .flatten();
        let Some(sym) = desktop::keysym(&ks.key, typed) else {
            return;
        };
        self.pressed.insert(ks.key.clone(), sym);
        self.send(Input::Key {
            keysym: sym,
            down: true,
        });
        cx.stop_propagation();
    }

    pub(super) fn key_up(&mut self, ev: &KeyUpEvent) {
        if let Some(sym) = self.pressed.remove(&ev.keystroke.key) {
            self.send(Input::Key {
                keysym: sym,
                down: false,
            });
        }
    }

    pub(super) fn modifiers(&mut self, m: Modifiers) {
        for (was, now, key) in [
            (self.mods.shift, m.shift, "shift"),
            (self.mods.control, m.control, "control"),
            (self.mods.alt, m.alt, "alt"),
        ] {
            if was != now
                && let Some(sym) = desktop::keysym(key, None)
            {
                self.send(Input::Key {
                    keysym: sym,
                    down: now,
                });
            }
        }
        self.mods = m;
    }

    /// Wiz's paste shortcut: hand the local clipboard to the desktop, then paste there:
    /// Ctrl+V on RDP, Shift+Insert on VNC, which pastes in nearly every X program (xterm
    /// included, unlike Ctrl+V).
    fn paste(&mut self, cx: &mut Context<Self>) {
        self.clipboard = None;
        self.send_clipboard(cx);
        self.chord(match self.source {
            Source::Xvnc(_) => &["shift", "insert"],
            Source::Rdp { .. } => &["control", "v"],
        });
    }

    /// Press `keys` together on the server and let go. Modifiers held here that aren't
    /// among them are let go around it, so the chord stays the one it says.
    fn chord(&self, keys: &[&str]) {
        let held = [
            ("shift", self.mods.shift),
            ("control", self.mods.control),
            ("alt", self.mods.alt),
        ];
        let is_held = |name: &str| held.iter().any(|&(n, on)| on && n == name);
        let press = |name: &str, down: bool| {
            if let Some(keysym) = desktop::keysym(name, None) {
                self.send(Input::Key { keysym, down });
            }
        };
        let lifted: Vec<&str> = held
            .iter()
            .filter(|&&(n, on)| on && !keys.contains(&n))
            .map(|&(n, _)| n)
            .collect();
        let pressed: Vec<&str> = keys.iter().copied().filter(|k| !is_held(k)).collect();
        for name in &lifted {
            press(name, false);
        }
        for name in &pressed {
            press(name, true);
        }
        for name in pressed.iter().rev() {
            press(name, false);
        }
        for name in &lifted {
            press(name, true);
        }
    }

    /// Let go of every key and button, so none stays stuck on the server after the tab
    /// loses focus.
    pub(super) fn release_all(&mut self) {
        for (_, sym) in std::mem::take(&mut self.pressed) {
            self.send(Input::Key {
                keysym: sym,
                down: false,
            });
        }
        self.modifiers(Modifiers::default());
        if self.buttons != 0 {
            self.buttons = 0;
            self.pointer(None);
        }
    }

    /// Move the remote pointer to `at` (window coordinates), or just report the buttons.
    pub(super) fn pointer(&mut self, at: Option<Point<Pixels>>) {
        let (area, scale) = (self.area.get(), self.scale.get());
        if scale <= 0. {
            return;
        }
        let at = at.unwrap_or(area.origin);
        let coord = |p: Pixels, origin: Pixels, len: Pixels| {
            let v = ((p - origin).max(px(0.)).min(len) / px(scale)).round();
            u16::try_from(v as i64).unwrap_or(u16::MAX)
        };
        self.send(Input::Pointer {
            x: coord(at.x, area.origin.x, area.size.width),
            y: coord(at.y, area.origin.y, area.size.height),
            buttons: self.buttons,
        });
    }

    pub(super) fn button(&mut self, b: MouseButton, down: bool, at: Point<Pixels>) {
        let bit = match b {
            MouseButton::Left => 1,
            MouseButton::Middle => 2,
            MouseButton::Right => 4,
            _ => return,
        };
        if down {
            self.buttons |= bit;
        } else {
            self.buttons &= !bit;
        }
        self.pointer(Some(at));
    }

    pub(super) fn scroll(&mut self, ev: &ScrollEvent) {
        self.wheel += ev.delta.pixel_delta(px(WHEEL_STEP)).y / px(WHEEL_STEP);
        let clicks = self.wheel.trunc();
        self.wheel -= clicks;
        let bit = if clicks > 0. { 8 } else { 16 };
        for _ in 0..(clicks.abs() as u32) {
            self.buttons |= bit;
            self.pointer(Some(ev.position));
            self.buttons &= !bit;
            self.pointer(Some(ev.position));
        }
    }

    /// Hand local clipboard text to the desktop when the tab gets focus, if it is new.
    pub(super) fn send_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return;
        };
        if self.clipboard.as_deref() != Some(&text) && matches!(self.state, State::Shown { .. }) {
            self.send(Input::Clipboard(text.clone()));
            self.clipboard = Some(text);
        }
    }
}
