//! Modal dialogs over the window: host key trust, host form, quick connect, master password,
//! and the close, delete and quit questions. A click outside closes all but host key trust,
//! which needs an answer.

use gpui::{MouseButton, MouseDownEvent};
use wiz_core::config::WindowControls;

use crate::dialogs::import::ImportEvent;
use crate::dialogs::snippets::SnippetEvent;

use super::*;

/// What a click outside a dialog does.
type Dismiss = Box<dyn Fn(&MouseDownEvent, &mut Window, &mut App)>;

impl Workspace {
    /// Answer the host key question in front, then give focus back once none is left.
    pub(super) fn answer_trust(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = self.trust.pop_front() {
            let _ = r.reply.send(yes);
        }
        if self.modal_open() {
            cx.notify();
        } else if self.page == Page::Tab {
            self.select_tab(self.active, window, cx);
        } else {
            self.show_page(self.page, window, cx);
        }
    }

    /// The open dialogs, bottom to top.
    pub(super) fn overlays(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let controls_left = crate::prefs::get().window_controls() == WindowControls::Left;
        // `dismiss` runs on a click outside the dialog, for dialogs that may close that way.
        let drag_strip = || {
            crate::platform::title_bar(
                div()
                    .id("modal-drag")
                    .absolute()
                    .top_0()
                    .left(px(if controls_left { CONTROLS_W } else { 0. }))
                    .right(px(if controls_left { 0. } else { CONTROLS_W }))
                    .h(px(TITLEBAR_H))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
            )
        };
        let make = |id: &'static str,
                    child: AnyElement,
                    dismiss: Option<Dismiss>,
                    scroll: Option<gpui::ScrollHandle>| {
            fade_in(
                div()
                    .absolute()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_2()
                    .bg(scrim())
                    // Clicks, hovers and scrolls stop here, not on the window behind.
                    .occlude()
                    .when_some(dismiss, |d, f| d.on_mouse_down(MouseButton::Left, f))
                    // The window still moves by its top edge. The strip leaves out the window
                    // buttons: Windows' hit test would take them for title bar otherwise.
                    .child(drag_strip())
                    .child(pop_in(
                        // A dialog taller than the window, as on a phone, scrolls.
                        div()
                            .id((id, 2usize))
                            .max_w_full()
                            .max_h_full()
                            .overflow_y_scroll()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(child)
                            .when_some(scroll, |d, scroll| {
                                d.track_scroll(&scroll).child(reveal_focused(scroll))
                            }),
                        (id, 1usize),
                    )),
                (id, 0usize),
            )
            .into_any_element()
        };
        // Dialogs that can show over another one keep their own scrolling.
        let plain = |id, child, dismiss| make(id, child, dismiss, None);
        let overlay =
            |id, child, dismiss| make(id, child, dismiss, Some(self.overlay_scroll.clone()));
        let trust_dialog =
            self.trust.front().map(|req| {
                plain(
                    "trust",
                    div()
                        .w(px(380.))
                        .max_w_full()
                        .p_3()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .rounded(px(3.))
                        .bg(c(palette().elevated))
                        .border_1()
                        .border_color(c(palette().border))
                        .child(div().text_sm().child(trust_title(
                            // Name the saved host: with hiding on, addresses alone all look alike.
                            self.pending
                                .iter()
                                .find(|p| p.host == req.host && p.port == req.port)
                                .map(|p| &p.name)
                                .or_else(|| {
                                    self.cfg
                                        .hosts
                                        .iter()
                                        .find(|h| h.host == req.host && h.port == req.port)
                                        .map(|h| &h.name)
                                }),
                            req,
                        )))
                        .child(
                            div().child(
                                privacy::redact(&format!(
                                    "{}:{} {}",
                                    req.host,
                                    privacy::port(req.port),
                                    match (req.previous.is_some(), req.proof) {
                                        (true, Proof::HostKey) => "presented a different key than before. This can be a reinstalled server, or someone intercepting the connection.",
                                        (true, Proof::Certificate) => "presented a different certificate than before. This can be a renewed certificate, or someone intercepting the connection.",
                                        (false, _) => "has not been seen before.",
                                    }
                                ))
                                .into_owned(),
                            ),
                        )
                        .children(req.previous.clone().map(|p| fingerprint("Previous fingerprint (SHA256)", p)))
                        .child(fingerprint(
                            if req.previous.is_some() { "New fingerprint (SHA256)" } else { "Fingerprint (SHA256)" },
                            req.fingerprint.clone(),
                        ))
                        .child({
                            let no = cx.listener(|t, _, w, cx| t.answer_trust(false, w, cx));
                            let yes = cx.listener(|t, _, w, cx| t.answer_trust(true, w, cx));
                            // A changed key is more likely an attack than a new one, so there
                            // the safe answer is the primary button.
                            let (no, yes) = if req.previous.is_some() {
                                (
                                    primary_button("trust-no", "Cancel").on_click(no),
                                    button(
                                        "trust-yes",
                                        match req.proof {
                                            Proof::HostKey => "Replace key and connect",
                                            Proof::Certificate => "Replace certificate and connect",
                                        },
                                    )
                                    .on_click(yes),
                                )
                            } else {
                                (
                                    button("trust-no", "Cancel").on_click(no),
                                    primary_button("trust-yes", "Trust and connect").on_click(yes),
                                )
                            };
                            div().flex().justify_end().gap_2().child(no).child(yes)
                        })
                        .into_any_element(),
                    None,
                )
            });
        let top = self.overlay.as_ref().and_then(|o| match o {
            Overlay::Form(f) => {
                let cancel = f.clone();
                Some(overlay(
                    "form",
                    f.clone().into_any_element(),
                    Some(Box::new(cx.listener(move |_, _, _, cx| {
                        cancel.update(cx, |_, cx| cx.emit(FormEvent::Cancelled))
                    }))),
                ))
            }
            Overlay::Quick(f) => {
                let cancel = f.clone();
                Some(overlay(
                    "quick",
                    f.clone().into_any_element(),
                    Some(Box::new(cx.listener(move |_, _, _, cx| {
                        cancel.update(cx, |_, cx| cx.emit(QuickEvent::Cancelled))
                    }))),
                ))
            }
            Overlay::Import(f) => {
                let cancel = f.clone();
                Some(overlay(
                    "import",
                    f.clone().into_any_element(),
                    Some(Box::new(cx.listener(move |_, _, _, cx| {
                        cancel.update(cx, |_, cx| cx.emit(ImportEvent::Cancelled))
                    }))),
                ))
            }
            Overlay::Snippets(f) => {
                let cancel = f.clone();
                Some(overlay(
                    "snippets",
                    f.clone().into_any_element(),
                    Some(Box::new(cx.listener(move |_, _, _, cx| {
                        cancel.update(cx, |_, cx| cx.emit(SnippetEvent::Cancelled))
                    }))),
                ))
            }
            Overlay::Unlock(f) => {
                let cancel = f.clone();
                Some(overlay(
                    "unlock",
                    f.clone().into_any_element(),
                    Some(Box::new(cx.listener(move |_, _, _, cx| {
                        cancel.update(cx, |_, cx| cx.emit(UnlockEvent::Cancelled))
                    }))),
                ))
            }
            &Overlay::ConfirmDelete(ix) => {
                let h = self.cfg.hosts.get(ix)?;
                Some(overlay(
                    "confirm-delete",
                    div()
                        .w(px(340.))
                        .p_3()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .rounded(px(3.))
                        .bg(c(palette().elevated))
                        .border_1()
                        .border_color(c(palette().border))
                        .child(
                            div()
                                .text_sm()
                                .child(format!("Delete {}?", privacy::redact(&h.name))),
                        )
                        .child(
                            div()
                                .text_color(c(palette().muted))
                                .child("This removes the host and its saved passwords."),
                        )
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap_2()
                                .child(button("del-no", "Cancel").on_click(
                                    cx.listener(|t, _, w, cx| t.answer_delete_host(false, w, cx)),
                                ))
                                .child(primary_button("del-yes", "Delete").on_click(
                                    cx.listener(|t, _, w, cx| t.answer_delete_host(true, w, cx)),
                                )),
                        )
                        .into_any_element(),
                    Some(Box::new(
                        cx.listener(|t, _, w, cx| t.answer_delete_host(false, w, cx)),
                    )),
                ))
            }
            &Overlay::ConfirmStopDesktop(id) => {
                let tab = self.tabs.iter().find(|t| t.id == id)?;
                Some(overlay(
                    "confirm-stop-desktop",
                    div()
                        .w(px(340.))
                        .p_3()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .rounded(px(3.))
                        .bg(c(palette().elevated))
                        .border_1()
                        .border_color(c(palette().border))
                        .child(div().text_sm().child(format!(
                            "Stop {}?",
                            privacy::redact(tab.name.as_ref().unwrap_or(&tab.label))
                        )))
                        .child(div().text_color(c(palette().muted)).child(
                            "Every program open on the desktop closes. Closing the tab instead \
                             keeps it running.",
                        ))
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap_2()
                                .child(button("stop-desk-no", "Cancel").on_click(
                                    cx.listener(|t, _, w, cx| t.answer_stop_desktop(false, w, cx)),
                                ))
                                .child(primary_button("stop-desk-yes", "Stop").on_click(
                                    cx.listener(|t, _, w, cx| t.answer_stop_desktop(true, w, cx)),
                                )),
                        )
                        .into_any_element(),
                    Some(Box::new(
                        cx.listener(|t, _, w, cx| t.answer_stop_desktop(false, w, cx)),
                    )),
                ))
            }
            &Overlay::ConfirmClose(id, pane, dont_ask) => {
                let tab = self.tabs.iter().find(|t| t.id == id)?;
                let body = match (pane, tab.single_view()) {
                    (Some(_), _) => "Closing this terminal pane ends its session.",
                    (None, Some(ViewKind::Desktop(_))) => {
                        "Closing this tab disconnects. The desktop keeps running on the server \
                         until you stop it from the tab menu."
                    }
                    (None, _) => "Closing this tab ends its session.",
                };
                Some(overlay(
                    "confirm",
                    div()
                        .w(px(340.))
                        .p_3()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .rounded(px(3.))
                        .bg(c(palette().elevated))
                        .border_1()
                        .border_color(c(palette().border))
                        .child(
                            div()
                                .text_sm()
                                .child(format!("Close {}?", privacy::redact(&tab.label))),
                        )
                        .child(div().text_color(c(palette().muted)).child(body))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    checkbox("close-dont-ask", dont_ask, "Don't ask again")
                                        .on_click(cx.listener(|t, _, _, cx| {
                                            if let Some(Overlay::ConfirmClose(_, _, d)) =
                                                &mut t.overlay
                                            {
                                                *d = !*d;
                                                cx.notify();
                                            }
                                        })),
                                )
                                .child(div().flex_1())
                                .child(button("close-no", "Cancel").on_click(
                                    cx.listener(|t, _, w, cx| t.answer_close(false, w, cx)),
                                ))
                                .child(primary_button("close-yes", "Close").on_click(
                                    cx.listener(|t, _, w, cx| t.answer_close(true, w, cx)),
                                )),
                        )
                        .into_any_element(),
                    Some(Box::new(
                        cx.listener(|t, _, w, cx| t.answer_close(false, w, cx)),
                    )),
                ))
            }
            Overlay::Help => Some(overlay(
                "help",
                self.help_view(cx),
                Some(Box::new(cx.listener(|t, _, w, cx| t.close_help(w, cx)))),
            )),
            Overlay::Update { busy, error } => Some(overlay(
                "update",
                self.update_view(*busy, error.clone(), cx),
                Some(Box::new(cx.listener(|t, _, _, cx| t.close_update(cx)))),
            )),
            Overlay::Welcome { step, back, look } => Some(
                fade_in(self.welcome_view(*step, *back, look, cx), "welcome").into_any_element(),
            ),
            Overlay::WhatsNew { version, notes } => Some(overlay(
                "whats-new",
                self.whats_new_view(version, notes, cx),
                Some(Box::new(cx.listener(|t, _, w, cx| t.close_intro(w, cx)))),
            )),
        });
        // No dismissing by a click outside: that would cancel the login by accident.
        let code = self
            .code
            .clone()
            .map(|d| plain("code", d.into_any_element(), None));
        let quit_dialog = self.quit_notice.map(|n| {
            plain(
                "quit-notice",
                div()
                    .w(px(340.))
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .rounded(px(3.))
                    .bg(c(palette().elevated))
                    .border_1()
                    .border_color(c(palette().border))
                    .child(div().text_sm().child("Can't quit yet"))
                    .child(div().text_color(c(palette().muted)).child(format!(
                        "{} open. Close {} first, or allow quitting in Settings.",
                        if n == 1 {
                            "1 session is".to_string()
                        } else {
                            format!("{n} sessions are")
                        },
                        if n == 1 { "it" } else { "them" },
                    )))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                button("quit-all", "Close all and quit")
                                    .on_click(cx.listener(|t, _, _, cx| t.close_all_and_quit(cx))),
                            )
                            .child(
                                primary_button("quit-ok", "OK").on_click(
                                    cx.listener(|t, _, w, cx| t.dismiss_quit_notice(w, cx)),
                                ),
                            ),
                    )
                    .into_any_element(),
                Some(Box::new(
                    cx.listener(|t, _, w, cx| t.dismiss_quit_notice(w, cx)),
                )),
            )
        });
        let under = match &self.under {
            Some(Overlay::Welcome { step, back, look }) => {
                Some(self.welcome_view(*step, *back, look, cx))
            }
            _ => None,
        };
        let mut open: Vec<AnyElement> = [
            trust_dialog.map(IntoElement::into_any_element),
            under.map(IntoElement::into_any_element),
            top.map(IntoElement::into_any_element),
            code.map(IntoElement::into_any_element),
            quit_dialog.map(IntoElement::into_any_element),
        ]
        .into_iter()
        .flatten()
        .collect();
        // Tab stays inside the top one (`move_focus`). An open menu is above them all
        // and takes the handle instead.
        if self.menu.is_none()
            && let Some(top) = open.pop()
        {
            open.push(
                div()
                    .absolute()
                    .size_full()
                    .track_focus(&self.modal_focus)
                    .child(top)
                    .into_any_element(),
            );
        }
        open
    }
}

/// The host key question's title, naming the saved host `name` when there is one.
pub(super) fn trust_title(name: Option<&String>, req: &TrustRequest) -> String {
    let what = match req.proof {
        Proof::HostKey => "Host key",
        Proof::Certificate => "Certificate",
    };
    match (name, req.previous.is_some()) {
        (Some(n), false) => format!("Trust {}?", privacy::redact(n)),
        (Some(n), true) => format!("{what} of {} changed", privacy::redact(n)),
        (None, false) => "Trust this host?".to_string(),
        (None, true) => format!("{what} changed"),
    }
}

/// A labeled SHA256 fingerprint in the host key question.
fn fingerprint(label: &'static str, value: String) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().text_xs().text_color(c(palette().muted)).child(label))
        .child(div().text_xs().font_family(mono()).child(value))
}

/// Scrolls a dialog just enough to show the field a text input asked to reveal (see
/// `TextInput`), for one that gets focus below the fold or behind an on-screen keyboard.
/// Placed after the dialog, so the input has asked by the time this runs.
fn reveal_focused(scroll: gpui::ScrollHandle) -> impl IntoElement {
    const ROOM: Pixels = px(8.);
    gpui::canvas(
        move |_, window, _| {
            let Some(field) = window.take_autoscroll() else {
                return;
            };
            let view = scroll.bounds();
            let shift = if field.bottom() + ROOM > view.bottom() {
                view.bottom() - field.bottom() - ROOM
            } else if field.top() - ROOM < view.top() {
                view.top() - field.top() + ROOM
            } else {
                return;
            };
            let at = scroll.offset();
            let y = (at.y + shift).clamp(-scroll.max_offset().y, px(0.));
            scroll.set_offset(gpui::point(at.x, y));
            // A refresh asked for while drawing is lost on iOS, so it waits a frame.
            window.on_next_frame(|window, _| window.refresh());
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}
