//! A remote desktop tab: the user's VNC desktop on a Linux server or an RDP server
//! (`wiz_core::desktop`), sized to the tab, with keyboard, mouse and clipboard text passed
//! through.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gpui::{
    Bounds, ClipboardItem, Context, Corners, FocusHandle, Focusable, IntoElement, KeyDownEvent,
    KeyUpEvent, Modifiers, ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Render, RenderImage, ScrollEvent, SharedString, Window, canvas,
    div, prelude::*, px, size,
};
use tokio::sync::mpsc;
use wiz_core::config::Host;
use wiz_core::desktop::{self, CertVerifier, Event, Frame, Input, Quality};
use wiz_core::secrets::{self, Kind};
use wiz_core::session::Connection;

use crate::privacy;
use crate::runtime;
use crate::theme::*;
use crate::widgets::{icon, primary_button};

/// Scrolled distance that counts as one wheel click.
const WHEEL_STEP: f32 = 24.;
/// Below this the tab is too small to be worth resizing the desktop to.
const MIN_SIZE: (u16, u16) = (320, 200);
/// Two presses of Escape this close together leave full screen.
const DOUBLE_ESCAPE: Duration = Duration::from_millis(500);

/// Where the desktop comes from.
#[derive(Clone)]
pub enum Source {
    /// The user's Xvnc desktop on the SSH server.
    Xvnc(Arc<Connection>),
    /// An RDP server, reached directly or through its last jump host.
    Rdp {
        host: Box<Host>,
        via: Option<Arc<Connection>>,
        certs: CertVerifier,
    },
}

enum State {
    /// Waiting for the tab's size, to start the desktop at it.
    Waiting,
    Starting,
    Shown {
        frame: Arc<Mutex<Frame>>,
        input: mpsc::Sender<Input>,
    },
    Ended(SharedString),
}

pub struct DesktopView {
    source: Source,
    state: State,
    focus: FocusHandle,
    /// The frame as an image, with the serial it was made from.
    image: Option<(u64, Arc<RenderImage>)>,
    /// Images replaced since the last paint, to free on the GPU.
    stale: Rc<RefCell<Vec<Arc<RenderImage>>>>,
    /// Where the frame was drawn and at what scale, to map the mouse onto it.
    area: Rc<Cell<Bounds<Pixels>>>,
    scale: Rc<Cell<f32>>,
    /// The size last asked of the server.
    asked: Option<(u16, u16)>,
    buttons: u8,
    /// Keys held down, by name, with the keysym sent for them.
    pressed: HashMap<String, u32>,
    mods: Modifiers,
    wheel: f32,
    /// Clipboard text last passed either way, so it isn't sent back.
    clipboard: Option<String>,
    /// When Escape was last pressed in full screen, unless that press left it.
    escaped: Option<Instant>,
    /// A shown desktop ended: the next frame leaves full screen, which has nothing left to show.
    leave_full_screen: bool,
}

impl DesktopView {
    pub fn new(source: Source, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        cx.on_focus_in(&focus, window, |this, _, cx| this.send_clipboard(cx))
            .detach();
        cx.on_blur(&focus, window, |this, _, _| this.release_all())
            .detach();
        Self {
            source,
            state: State::Waiting,
            focus,
            image: None,
            stale: Rc::default(),
            area: Rc::default(),
            scale: Rc::new(Cell::new(0.)),
            asked: None,
            buttons: 0,
            pressed: HashMap::new(),
            mods: Modifiers::default(),
            wheel: 0.,
            clipboard: None,
            escaped: None,
            leave_full_screen: false,
        }
    }

    /// Only an Xvnc desktop keeps running on the server after its tab closes.
    pub fn can_stop(&self) -> bool {
        matches!(self.source, Source::Xvnc(_))
    }

    #[cfg(test)]
    pub fn is_shown(&self) -> bool {
        matches!(self.state, State::Shown { .. })
    }

    fn protocol(&self) -> &'static str {
        match self.source {
            Source::Xvnc(_) => "VNC",
            Source::Rdp { .. } => "RDP",
        }
    }

    /// Start (or find) the desktop on the server at `width` x `height` and show it.
    fn start(&mut self, width: u16, height: u16, cx: &mut Context<Self>) {
        self.state = State::Starting;
        self.image = None;
        let source = self.source.clone();
        let quality = if crate::prefs::get().desktop_performance() {
            Quality::Fast
        } else {
            Quality::Full
        };
        cx.spawn(async move |this, cx| {
            let r = runtime::spawn(async move {
                match source {
                    Source::Xvnc(conn) => {
                        let socket = desktop::start(&conn, width, height).await?;
                        desktop::open(&conn, &socket, quality).await
                    }
                    Source::Rdp { host, via, certs } => {
                        let account = host.account();
                        // The Keychain can block on a system prompt.
                        let password = tokio::task::spawn_blocking(move || {
                            secrets::get(Kind::Password, &account)?.ok_or_else(|| {
                                wiz_core::Error::NoCredentials(format!("no password for {account}"))
                            })
                        })
                        .await
                        .map_err(|e| wiz_core::Error::Remote(e.to_string()))??;
                        desktop::connect_rdp(
                            &host,
                            via.as_deref(),
                            &password,
                            (width, height),
                            quality,
                            certs,
                        )
                        .await
                    }
                }
            })
            .await;
            let mut events = match r {
                Ok(d) => {
                    let events = d.events;
                    this.update(cx, |t, cx| {
                        t.state = State::Shown {
                            frame: d.frame,
                            input: d.input,
                        };
                        t.asked = Some((width, height));
                        cx.notify();
                    })
                    .ok()?;
                    events
                }
                Err(e) => {
                    this.update(cx, |t, cx| t.end(e.to_string(), cx)).ok()?;
                    return None;
                }
            };
            while let Some(ev) = events.recv().await {
                this.update(cx, |t, cx| t.on_event(ev, cx)).ok()?;
            }
            Some(())
        })
        .detach();
    }

    fn end(&mut self, why: String, cx: &mut Context<Self>) {
        let was_shown = matches!(self.state, State::Shown { .. });
        self.state = State::Ended(why.into());
        self.leave_full_screen = was_shown;
        self.release_all();
        cx.notify();
    }

    fn on_event(&mut self, ev: Event, cx: &mut Context<Self>) {
        match ev {
            Event::Frame => cx.notify(),
            Event::Clipboard(text) => {
                if self.clipboard.as_deref() != Some(&text) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    self.clipboard = Some(text);
                }
            }
            Event::Bell => {}
            Event::Closed(e) => {
                let protocol = self.protocol();
                let why = match e {
                    Some(e) => format!("The {protocol} connection ended: {e}"),
                    None => format!("The {protocol} connection ended."),
                };
                self.end(why, cx);
            }
        }
    }

    fn send(&self, input: Input) {
        if let State::Shown { input: tx, .. } = &self.state {
            // A full queue drops the event rather than stall the window.
            let _ = tx.try_send(input);
        }
    }

    /// The tab is `width` x `height`: start the desktop at that size, or resize it.
    fn fit(&mut self, width: u16, height: u16, cx: &mut Context<Self>) {
        if width < MIN_SIZE.0 || height < MIN_SIZE.1 || self.asked == Some((width, height)) {
            return;
        }
        match self.state {
            State::Waiting => self.start(width, height, cx),
            State::Shown { .. } => {
                self.asked = Some((width, height));
                self.send(Input::Resize { width, height });
            }
            State::Starting | State::Ended(_) => {}
        }
    }

    /// The frame as an image, made again when the server drew something new.
    fn refresh_image(&mut self) -> Option<Arc<RenderImage>> {
        let State::Shown { frame, .. } = &self.state else {
            return None;
        };
        let f = frame.lock().unwrap_or_else(PoisonError::into_inner);
        if f.width == 0 || f.height == 0 {
            return None;
        }
        if self
            .image
            .as_ref()
            .is_none_or(|(serial, _)| *serial != f.serial)
        {
            let w = u32::try_from(f.width).ok()?;
            let h = u32::try_from(f.height).ok()?;
            let buf = image::RgbaImage::from_raw(w, h, f.pixels.clone())?;
            let image = Arc::new(RenderImage::new(vec![image::Frame::new(buf)]));
            if let Some((_, old)) = self.image.replace((f.serial, image)) {
                self.stale.borrow_mut().push(old);
            }
        }
        self.image.as_ref().map(|(_, i)| i.clone())
    }

    fn key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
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

    fn key_up(&mut self, ev: &KeyUpEvent) {
        if let Some(sym) = self.pressed.remove(&ev.keystroke.key) {
            self.send(Input::Key {
                keysym: sym,
                down: false,
            });
        }
    }

    fn modifiers(&mut self, m: Modifiers) {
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
    fn release_all(&mut self) {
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
    fn pointer(&mut self, at: Option<Point<Pixels>>) {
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

    fn button(&mut self, b: MouseButton, down: bool, at: Point<Pixels>) {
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

    fn scroll(&mut self, ev: &ScrollEvent) {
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
    fn send_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return;
        };
        if self.clipboard.as_deref() != Some(&text) && matches!(self.state, State::Shown { .. }) {
            self.send(Input::Clipboard(text.clone()));
            self.clipboard = Some(text);
        }
    }

    /// End the desktop on the server, closing every program on it.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        let Source::Xvnc(conn) = &self.source else {
            return;
        };
        let conn = conn.clone();
        self.end("VNC desktop stopped.".into(), cx);
        cx.spawn(async move |this, cx| {
            let r = runtime::spawn(async move { desktop::stop(&conn).await }).await;
            if let Err(e) = r {
                this.update(cx, |t, cx| {
                    t.end(format!("Couldn't stop the desktop: {e}"), cx)
                })
                .ok();
            }
        })
        .detach();
    }

    /// What the tab shows while there is no desktop to draw: starting, or why it ended.
    fn placeholder(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let (text, ended) = match &self.state {
            State::Shown { .. } => return None,
            State::Waiting | State::Starting => (
                format!("Starting the {} desktop...", self.protocol()),
                false,
            ),
            State::Ended(why) => (privacy::redact(why).into_owned(), true),
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .gap_2()
                .items_center()
                .justify_center()
                .bg(bg_fill())
                .text_color(c(palette().placeholder))
                .child(icon("monitor", 28., palette().active))
                .child(div().max_w(px(460.)).text_center().child(text))
                .when(ended, |d| {
                    d.child(
                        div()
                            .mt_1()
                            .child(primary_button("desk-open", "Open again").on_click(
                                cx.listener(|t, _, _, cx| {
                                    t.state = State::Waiting;
                                    t.asked = None;
                                    cx.notify();
                                }),
                            )),
                    )
                }),
        )
    }
}

impl Focusable for DesktopView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DesktopView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.leave_full_screen) && window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        let image = self.refresh_image();
        let (view, stale, area, scale) = (
            cx.entity(),
            self.stale.clone(),
            self.area.clone(),
            self.scale.clone(),
        );
        let screen = canvas(
            move |bounds, _, cx| {
                let w = u16::try_from(f32::from(bounds.size.width) as i64).unwrap_or(u16::MAX);
                let h = u16::try_from(f32::from(bounds.size.height) as i64).unwrap_or(u16::MAX);
                view.update(cx, |v, cx| v.fit(w, h, cx));
            },
            move |bounds, _, window, _| {
                for old in stale.borrow_mut().drain(..) {
                    let _ = window.drop_image(old);
                }
                let Some(image) = image else {
                    return;
                };
                let px_size = image.size(0);
                let (fw, fh) = (px_size.width.0 as f32, px_size.height.0 as f32);
                let s = (bounds.size.width / px(fw))
                    .min(bounds.size.height / px(fh))
                    .min(1.);
                let at = Bounds::new(bounds.origin, size(px(fw * s), px(fh * s)));
                area.set(at);
                scale.set(s);
                let _ = window.paint_image(at, at, Corners::default(), image, 0, false);
            },
        )
        .size_full();
        div()
            .id("desktop")
            .track_focus(&self.focus)
            .key_context("Desktop")
            .on_key_down(cx.listener(|t, ev: &KeyDownEvent, w, cx| t.key_down(ev, w, cx)))
            .on_key_up(cx.listener(|t, ev: &KeyUpEvent, _, _| t.key_up(ev)))
            .on_modifiers_changed(
                cx.listener(|t, ev: &ModifiersChangedEvent, _, _| t.modifiers(ev.modifiers)),
            )
            .size_full()
            .relative()
            .bg(bg_fill())
            .child(
                div()
                    .id("desktop-screen")
                    .size_full()
                    .overflow_hidden()
                    .on_any_mouse_down(cx.listener(|t, ev: &MouseDownEvent, window, cx| {
                        window.focus(&t.focus, cx);
                        t.button(ev.button, true, ev.position);
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|t, ev: &MouseUpEvent, _, _| {
                            t.button(ev.button, false, ev.position)
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Middle,
                        cx.listener(|t, ev: &MouseUpEvent, _, _| {
                            t.button(ev.button, false, ev.position)
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Right,
                        cx.listener(|t, ev: &MouseUpEvent, _, _| {
                            t.button(ev.button, false, ev.position)
                        }),
                    )
                    .on_mouse_move(cx.listener(|t, ev: &MouseMoveEvent, _, _| {
                        // A button let go outside the tab never sent its release.
                        if ev.pressed_button.is_none() {
                            t.buttons = 0;
                        }
                        t.pointer(Some(ev.position));
                    }))
                    .on_scroll(cx.listener(|t, ev: &ScrollEvent, _, _| t.scroll(ev)))
                    .child(screen),
            )
            .children(self.placeholder(cx))
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Entity, TestAppContext, VisualTestContext};
    use wiz_core::config::{AuthMethod, Host, Protocol};
    use wiz_core::hostkey::{HostKeyVerifier, TrustPrompt};
    use wiz_core::session::Credentials;

    use super::*;

    struct TrustAll;
    impl TrustPrompt for TrustAll {
        fn trust_new_host(&self, _: &str, _: u16, _: &str) -> bool {
            true
        }
    }

    /// The docker key server (`docker/`).
    fn connect_host() -> Host {
        Host {
            name: "t".into(),
            host: "127.0.0.1".into(),
            port: 2223,
            user: "tester".into(),
            group: None,
            pinned: false,
            jump: None,
            os: None,
            logo: None,
            tags: Vec::new(),
            startup: None,
            forward_agent: false,
            forward_x11: false,
            forwards: Vec::new(),
            protocol: Protocol::Ssh,
            domain: None,
            auth: AuthMethod::Agent,
        }
    }

    /// A connection to the docker key server.
    fn connect(dir: &tempfile::TempDir) -> Arc<Connection> {
        let host = connect_host();
        let creds = Credentials::Key {
            path: std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../docker/keys/ed25519"),
            passphrase: None,
        };
        let verifier = HostKeyVerifier {
            known_hosts: dir.path().join("host_keys"),
            prompt: Arc::new(TrustAll),
            names: secrets::DataKey::generate().unwrap(),
        };
        let conn = runtime::rt()
            .block_on(Connection::connect(&host, &creds, verifier))
            .unwrap();
        Arc::new(conn)
    }

    fn docker() -> bool {
        let on = std::env::var("WIZ_DOCKER_TESTS").is_ok();
        if !on {
            eprintln!("skipped (set WIZ_DOCKER_TESTS=1)");
        }
        on
    }

    /// An RDP tab showing a desktop, and what it sends the server.
    fn rdp_view(cx: &mut TestAppContext) -> (&mut VisualTestContext, mpsc::Receiver<Input>) {
        let dir = tempfile::tempdir().unwrap();
        let source = Source::Rdp {
            host: Box::new(Host {
                port: 3389,
                protocol: Protocol::Rdp,
                ..connect_host()
            }),
            via: None,
            certs: CertVerifier {
                path: dir.path().join("rdp_certificates"),
                prompt: Arc::new(TrustAll),
                names: secrets::DataKey::generate().unwrap(),
            },
        };
        let (tx, rx) = mpsc::channel(64);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut v = DesktopView::new(source, window, cx);
            v.state = State::Shown {
                frame: Arc::default(),
                input: tx,
            };
            v
        });
        view.update_in(cx, |v, window, cx| window.focus(&v.focus, cx));
        cx.run_until_parked();
        (cx, rx)
    }

    /// Key presses sent, by keysym name, `+` for down and `-` for up.
    fn keys_sent(rx: &mut mpsc::Receiver<Input>) -> Vec<String> {
        let names = [
            "shift", "control", "alt", "home", "left", "v", "c", "k", "escape",
        ];
        std::iter::from_fn(|| rx.try_recv().ok())
            .filter_map(|i| match i {
                Input::Key { keysym, down } => {
                    let name = names
                        .into_iter()
                        .find(|n| desktop::keysym(n, None) == Some(keysym))?;
                    Some(format!("{}{name}", if down { "+" } else { "-" }))
                }
                Input::Clipboard(text) => Some(format!("clipboard {text}")),
                _ => None,
            })
            .collect()
    }

    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn mac_shortcuts_reach_an_rdp_desktop_as_windows_ones(cx: &mut TestAppContext) {
        let _g = crate::testing::GLOBALS
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (cx, mut rx) = rdp_view(cx);
        cx.simulate_keystrokes("cmd-c");
        assert_eq!(keys_sent(&mut rx), ["+control", "+c", "-c", "-control"]);
        // Option is Alt on the server, let go around the word jump.
        cx.simulate_modifiers_change(Modifiers::alt());
        cx.simulate_keystrokes("alt-left");
        cx.simulate_modifiers_change(Modifiers::default());
        let sent = keys_sent(&mut rx);
        let jump = [
            "+alt", "-alt", "+control", "+left", "-left", "-control", "+alt", "-alt",
        ];
        assert_eq!(sent, jump);
        // Shift held selects to the line start: it stays down.
        cx.simulate_modifiers_change(Modifiers::command_shift());
        cx.simulate_keystrokes("cmd-shift-left");
        cx.simulate_modifiers_change(Modifiers::default());
        assert_eq!(keys_sent(&mut rx), ["+shift", "+home", "-home", "-shift"]);
        // Wiz's own shortcut stays Wiz's.
        cx.simulate_keystrokes("cmd-k");
        assert!(keys_sent(&mut rx).is_empty());
        cx.write_to_clipboard(ClipboardItem::new_string("hi".into()));
        cx.simulate_keystrokes("cmd-v");
        assert_eq!(
            keys_sent(&mut rx),
            ["clipboard hi", "+control", "+v", "-v", "-control"]
        );
    }

    #[gpui::test]
    fn escape_twice_leaves_full_screen(cx: &mut TestAppContext) {
        let _g = crate::testing::GLOBALS
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (cx, mut rx) = rdp_view(cx);
        cx.simulate_keystrokes("escape escape");
        assert_eq!(keys_sent(&mut rx), ["+escape", "+escape"]);
        cx.update(|w, _| w.toggle_fullscreen());
        cx.simulate_keystrokes("escape");
        assert!(cx.update(|w, _| w.is_fullscreen()));
        assert_eq!(keys_sent(&mut rx), ["+escape"]);
        cx.simulate_keystrokes("escape");
        assert!(!cx.update(|w, _| w.is_fullscreen()));
        assert!(keys_sent(&mut rx).is_empty());
    }

    #[gpui::test]
    fn a_disconnect_leaves_full_screen(cx: &mut TestAppContext) {
        let _g = crate::testing::GLOBALS
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (cx, _rx) = rdp_view(cx);
        let view = cx.update(|w, _| w.root::<DesktopView>().flatten()).unwrap();
        cx.update(|w, _| w.toggle_fullscreen());
        view.update(cx, |v, cx| v.on_event(Event::Closed(None), cx));
        cx.run_until_parked();
        assert!(!cx.update(|w, _| w.is_fullscreen()));
    }

    #[gpui::test]
    fn keys_reach_the_desktop(cx: &mut TestAppContext) {
        if !docker() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let conn = connect(&dir);
        let (tx, mut rx) = mpsc::channel(64);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut v = DesktopView::new(Source::Xvnc(conn), window, cx);
            v.state = State::Shown {
                frame: Arc::default(),
                input: tx,
            };
            v
        });
        view.update_in(cx, |v, window, cx| window.focus(&v.focus, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("a");
        let got: Vec<Input> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert!(
            got.contains(&Input::Key {
                keysym: 0x61,
                down: true
            }),
            "{got:?}"
        );
    }

    #[gpui::test]
    fn the_paste_shortcut_hands_over_the_clipboard_and_presses_shift_insert(
        cx: &mut TestAppContext,
    ) {
        if !docker() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let conn = connect(&dir);
        let (tx, mut rx) = mpsc::channel(64);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut v = DesktopView::new(Source::Xvnc(conn), window, cx);
            v.state = State::Shown {
                frame: Arc::default(),
                input: tx,
            };
            v
        });
        view.update_in(cx, |v, window, cx| window.focus(&v.focus, cx));
        cx.run_until_parked();
        while rx.try_recv().is_ok() {}
        cx.write_to_clipboard(ClipboardItem::new_string("echo hi".into()));
        #[cfg(target_os = "macos")]
        cx.simulate_keystrokes("cmd-v");
        #[cfg(not(target_os = "macos"))]
        cx.simulate_keystrokes("ctrl-shift-v");
        let got: Vec<Input> = std::iter::from_fn(|| rx.try_recv().ok())
            .filter(|i| !matches!(i, Input::Resize { .. }))
            .collect();
        let key = |name: &str, down: bool| Input::Key {
            keysym: desktop::keysym(name, None).unwrap(),
            down,
        };
        let at = |i: &Input| got.iter().position(|g| g == i).unwrap_or(usize::MAX);
        assert!(
            at(&Input::Clipboard("echo hi".into())) < at(&key("insert", true)),
            "{got:?}"
        );
        assert!(got.contains(&key("insert", false)), "{got:?}");
        assert!(
            !got.contains(&Input::Key {
                keysym: 0x76,
                down: true
            }),
            "{got:?}"
        );
        // Control never stays down around Insert.
        let last_ctrl = got.iter().rposition(|g| {
            matches!(g, Input::Key { keysym, .. } if *keysym == desktop::keysym("control", None).unwrap())
        });
        if let Some(i) = last_ctrl {
            assert!(i < at(&key("insert", true)) || i > at(&key("insert", false)));
        }
    }

    #[gpui::test]
    fn the_desktop_shows_at_the_size_of_the_tab(cx: &mut TestAppContext) {
        if !docker() {
            return;
        }
        cx.executor().allow_parking();
        let dir = tempfile::tempdir().unwrap();
        let conn = connect(&dir);
        // A desktop left running would keep its old size.
        runtime::rt().block_on(desktop::stop(&conn)).unwrap();
        let (view, cx) = cx
            .add_window_view(|window, cx| DesktopView::new(Source::Xvnc(conn.clone()), window, cx));
        cx.simulate_resize(size(px(900.), px(630.)));
        let shown = |view: &Entity<DesktopView>, cx: &mut VisualTestContext| {
            view.read_with(cx, |v, _| match &v.state {
                State::Shown { frame, .. } => {
                    let f = frame.lock().unwrap_or_else(PoisonError::into_inner);
                    Some((f.width, f.height, f.pixels.chunks(4).all(|p| p[3] == 255)))
                }
                State::Ended(why) => panic!("{why}"),
                _ => None,
            })
        };
        let mut last = None;
        for _ in 0..300 {
            cx.run_until_parked();
            last = shown(&view, cx);
            if last == Some((900, 630, true)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        assert_eq!(last, Some((900, 630, true)));
        assert!(view.read_with(cx, |v, _| v.image.is_some()));
        runtime::rt().block_on(desktop::stop(&conn)).unwrap();
    }
}
