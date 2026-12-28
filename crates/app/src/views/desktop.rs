//! A remote desktop tab: the user's VNC desktop on a Linux server or an RDP server
//! (`wiz_core::desktop`), sized to the tab, with keyboard, mouse and clipboard text passed
//! through.

mod input;
#[cfg(test)]
mod tests;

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

/// Below this the tab is too small to be worth resizing the desktop to.
const MIN_SIZE: (u16, u16) = (320, 200);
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
                    .map(|screen| {
                        [MouseButton::Left, MouseButton::Middle, MouseButton::Right]
                            .into_iter()
                            .fold(screen, |screen, button| {
                                screen.on_mouse_up(
                                    button,
                                    cx.listener(|t, ev: &MouseUpEvent, _, _| {
                                        t.button(ev.button, false, ev.position)
                                    }),
                                )
                            })
                    })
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
