//! The welcome tour on first launch, and what's new on the first start after an update.

#[cfg(test)]
mod tests;

use std::cell::Cell;
use std::rc::Rc;

use gpui::{Bounds, ObjectFit, canvas, img, linear_color_stop, linear_gradient};
use wiz_core::config::{Appearance, BLUR_DEFAULT, Contrast, Settings, TINT_DEFAULT};
use wiz_core::update::{CURRENT, is_newer};

use super::*;
use crate::widgets::accent::{AccentEvent, AccentPicker, Target};
use crate::widgets::anim::{drift_in, fade_between, letters, rise_in, slide_in, stretch};
use crate::widgets::keycap;
use crate::widgets::slider::{Slider, SliderEvent};

const STEPS: usize = 5;

pub(super) struct LookControls {
    picker: Entity<AccentPicker>,
    tint: Entity<AccentPicker>,
    blur: Entity<Slider>,
    tint_amount: Entity<Slider>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Intro {
    Welcome,
    WhatsNew,
}

pub(super) fn intro(
    seen: Option<&str>,
    has_hosts: bool,
    whats_new: bool,
    current: &str,
) -> Option<Intro> {
    match seen {
        None if !has_hosts => Some(Intro::Welcome),
        None => whats_new.then_some(Intro::WhatsNew),
        Some(v) if is_newer(current, v) => whats_new.then_some(Intro::WhatsNew),
        Some(_) => None,
    }
}

fn title(text: &str, step: usize) -> Div {
    letters(text, "welcome-title", step, 0)
        .text_size(px(34.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c(palette().text))
}

fn window_mock(dark: bool, oled: bool) -> Div {
    let (bg, bar, line) = if dark {
        (if oled { 0x000000 } else { 0x18181b }, 0x26262b, 0x3a3a40)
    } else {
        (0xf7f7f8, 0xe7e7ea, 0xd2d2d7)
    };
    div()
        .flex_1()
        .h_full()
        .bg(c(bg))
        .flex()
        .flex_col()
        .child(div().h(px(12.)).bg(c(bar)))
        .child(
            div()
                .p_2()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(div().w(px(56.)).h(px(5.)).rounded(px(2.)).bg(c(line)))
                .child(div().w(px(36.)).h(px(5.)).rounded(px(2.)).bg(c(line)))
                .child(
                    div()
                        .mt_1()
                        .w(px(26.))
                        .h(px(8.))
                        .rounded(px(2.))
                        .bg(c(accent())),
                ),
        )
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Spots {
    pub(super) eye: Option<Bounds<Pixels>>,
    pub(super) keys: Option<Bounds<Pixels>>,
}

pub(super) fn track_spot(
    el: Stateful<Div>,
    cell: &Rc<Cell<Spots>>,
    set: fn(&mut Spots, Bounds<Pixels>),
) -> Stateful<Div> {
    let cell = cell.clone();
    el.relative().child(
        canvas(
            move |b, _, _| {
                let mut s = cell.get();
                set(&mut s, b);
                cell.set(s);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full(),
    )
}

fn spot_hint(b: Bounds<Pixels>, text: &str, step: usize) -> impl IntoElement {
    let pad = px(4.);
    let ring = div()
        .absolute()
        .left(b.origin.x - pad)
        .top(b.origin.y - pad)
        .w(b.size.width + pad * 2.)
        .h(b.size.height + pad * 2.)
        .rounded(px(6.))
        .border_2()
        .border_color(c(accent()));
    let label = div()
        .absolute()
        .top(b.bottom() + px(10.))
        .left(b.right() + pad - px(240.))
        .w(px(240.))
        .flex()
        .justify_end()
        .child(
            div()
                .px_2()
                .py_1()
                .rounded(px(4.))
                .bg(c(accent()))
                .text_xs()
                .text_color(c(on_accent()))
                .child(text.to_string()),
        );
    div()
        .child(rise_in(ring, ("welcome-ring", step), 700.))
        .child(rise_in(label, ("welcome-ring-label", step), 820.))
}

fn ghost_button(id: &'static str, text: &str) -> Stateful<Div> {
    keyboard(div().id(id))
        .px_3()
        .h(px(26.))
        .flex()
        .items_center()
        .rounded(px(2.))
        .border_1()
        .border_color(gpui::transparent_black())
        .text_xs()
        .text_color(c(palette().muted))
        .cursor_pointer()
        .hover(|s| s.text_color(c(palette().text)).bg(c(palette().hover)))
        .child(text.to_string())
}

impl Workspace {
    pub fn start_intro(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let s = crate::prefs::get();
        let whats_new = s.show_whats_new() && s.check_updates();
        match intro(
            s.last_seen_version.as_deref(),
            !self.cfg.hosts.is_empty(),
            whats_new,
            CURRENT,
        ) {
            Some(Intro::Welcome) => self.show_welcome(window, cx),
            Some(Intro::WhatsNew) => self.fetch_whats_new(false, window, cx),
            None => {}
        }
    }

    pub(super) fn show_welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal_open() {
            return;
        }
        let picker = cx.new(|cx| AccentPicker::new(Target::Accent, 24., cx));
        let tint = cx.new(|cx| AccentPicker::new(Target::BlurTint, 24., cx));
        for p in [&picker, &tint] {
            cx.subscribe(p, |t, _, ev: &AccentEvent, cx| match ev {
                AccentEvent::Changed => t.settings_changed(cx),
                AccentEvent::Failed(e) => {
                    t.set_status(e.clone(), true);
                    cx.notify();
                }
            })
            .detach();
        }
        let s = crate::prefs::get();
        let blur = self.look_slider(
            s.blur_amount(),
            BLUR_DEFAULT,
            set_blur_amount,
            |s, v| s.blur_amount = Some(v),
            cx,
        );
        let tint_amount = self.look_slider(
            s.blur_tint_amount(),
            TINT_DEFAULT,
            set_blur_tint_amount,
            |s, v| s.blur_tint_amount = Some(v),
            cx,
        );
        self.overlay = Some(Overlay::Welcome {
            step: 0,
            back: false,
            look: LookControls {
                picker,
                tint,
                blur,
                tint_amount,
            },
        });
        window.focus(&self.modal_focus, cx);
        cx.notify();
    }

    fn look_slider(
        &mut self,
        value: u32,
        detent: u32,
        preview: fn(u32),
        save: fn(&mut Settings, u32),
        cx: &mut Context<Self>,
    ) -> Entity<Slider> {
        let slider = cx.new(|_| Slider::new(value, detent, 140.));
        cx.subscribe(&slider, move |t, _, ev: &SliderEvent, cx| match *ev {
            SliderEvent::Moved(v) => {
                preview(v);
                cx.refresh_windows();
            }
            SliderEvent::Released(v) => t.update_prefs(|s| save(s, v), cx),
        })
        .detach();
        slider
    }

    pub(super) fn welcome_go(&mut self, to: usize, cx: &mut Context<Self>) {
        if let Some(Overlay::Welcome { step, back, .. }) = &mut self.overlay
            && to < STEPS
            && to != *step
        {
            *back = to < *step;
            *step = to;
            cx.notify();
        }
    }

    pub(super) fn close_intro(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(
            self.overlay,
            Some(Overlay::Welcome { .. } | Overlay::WhatsNew { .. })
        ) {
            return;
        }
        self.overlay = None;
        self.update_prefs(|s| s.last_seen_version = Some(CURRENT.into()), cx);
        if let Some(v) = &self.settings {
            v.update(cx, |v, cx| v.load_inputs(cx));
        }
        if self.page == Page::Tab {
            self.select_tab(self.active, window, cx);
        } else {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn add_first_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_intro(window, cx);
        self.open_form(None, window, cx);
    }

    fn import_first_hosts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_intro(window, cx);
        self.open_import(window, cx);
    }

    pub(super) fn welcome_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(Overlay::Welcome { step, .. }) = self.overlay else {
            return false;
        };
        match key {
            "enter" | "right" if step + 1 < STEPS => self.welcome_go(step + 1, cx),
            "enter" | "escape" => self.close_intro(window, cx),
            "left" if step > 0 => self.welcome_go(step - 1, cx),
            _ => return false,
        }
        true
    }

    pub(super) fn welcome_view(
        &self,
        step: usize,
        back: bool,
        look: &LookControls,
        cx: &mut Context<Self>,
    ) -> Div {
        let body = match step {
            0 => self.welcome_hello(),
            1 => self.welcome_look(look, cx),
            2 => self.welcome_privacy(cx),
            3 => self.welcome_secrets(cx),
            _ => self.welcome_done(),
        };
        let first = self.cfg.hosts.is_empty();
        let last = step + 1 == STEPS;
        let left = if step == 0 {
            ghost_button("welcome-skip", "Skip")
                .on_click(cx.listener(|t, _, w, cx| t.close_intro(w, cx)))
        } else {
            ghost_button("welcome-back", "Back")
                .on_click(cx.listener(move |t, _, _, cx| t.welcome_go(step - 1, cx)))
        };
        let right = div()
            .flex()
            .items_center()
            .gap_2()
            .map(|d| match (last, first) {
                (false, _) => d.child(
                    primary_button(
                        "welcome-next",
                        if step == 0 { "Get started" } else { "Continue" },
                    )
                    .on_click(cx.listener(move |t, _, _, cx| t.welcome_go(step + 1, cx))),
                ),
                (true, first) => d
                    .child(
                        ghost_button("welcome-import", "Import hosts")
                            .on_click(cx.listener(|t, _, w, cx| t.import_first_hosts(w, cx))),
                    )
                    .when(first, |d| {
                        d.child(
                            ghost_button("welcome-add", "Add a host")
                                .on_click(cx.listener(|t, _, w, cx| t.add_first_host(w, cx))),
                        )
                    })
                    .child(
                        primary_button("welcome-done", "Start exploring")
                            .on_click(cx.listener(|t, _, w, cx| t.close_intro(w, cx))),
                    ),
            });
        let share = |s: usize| (s + 1) as f32 / STEPS as f32;
        let from = match (back, step) {
            (true, _) => share(step + 1),
            (false, 0) => 0.,
            (false, _) => share(step - 1),
        };
        let prev = match (back, step) {
            (true, _) => Some(step + 1),
            (false, 0) => None,
            (false, _) => Some(step - 1),
        };
        let veil = |s: Option<usize>| if s.is_some_and(|s| s > 0) { 1. } else { 0. };
        let shade = |a: f32| with_alpha(bg(), a);
        let page = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(2.))
                    .w_full()
                    .bg(c(palette().border_variant))
                    .child(stretch(
                        div().h_full().bg(c(accent())),
                        ("welcome-progress", step),
                        from,
                        share(step),
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .map(|d| {
                        if step == 0 {
                            d.pl(px(96.))
                        } else {
                            d.justify_center()
                        }
                    })
                    .child(slide_in(
                        div()
                            .flex_none()
                            .w(px(if step == 0 { 380. } else { 480. }))
                            .flex()
                            .flex_col()
                            .gap_6()
                            .child(body),
                        ("welcome-step", step),
                        back,
                    )),
            )
            .child(
                div()
                    .px_8()
                    .pb_8()
                    .flex()
                    .items_center()
                    .child(div().flex_1().flex().child(left))
                    .child(
                        div()
                            .text_xs()
                            .text_color(c(palette().placeholder))
                            .child(format!("{} of {STEPS}", step + 1)),
                    )
                    .child(div().flex_1().flex().justify_end().child(right)),
            );
        let spots = self.spots.get();
        let hint = match step {
            2 => spots.eye.map(|b| (b, "Or switch it here, any time")),
            4 => spots.keys.map(|b| (b, "Every shortcut lives here")),
            _ => None,
        };
        let layer = div()
            .absolute()
            .top(px(TITLEBAR_H))
            .left_0()
            .right_0()
            .bottom_0()
            .bg(backdrop())
            .occlude()
            .overflow_hidden()
            .child(
                div().absolute().inset_0().overflow_hidden().child(drift_in(
                    div().child(
                        img("images/welcome.png")
                            .size_full()
                            .object_fit(ObjectFit::Cover),
                    ),
                    "welcome-shot",
                )),
            )
            .child(div().absolute().inset_0().bg(linear_gradient(
                90.,
                linear_color_stop(shade(0.97), 0.3),
                linear_color_stop(shade(0.2), 0.85),
            )))
            .child(div().absolute().inset_0().bg(linear_gradient(
                0.,
                linear_color_stop(shade(0.95), 0.),
                linear_color_stop(shade(0.), 0.3),
            )))
            .child(fade_between(
                div().absolute().inset_0().bg(shade(0.9)),
                ("welcome-veil", step),
                veil(prev),
                veil(Some(step)),
            ))
            .child(page);
        div()
            .absolute()
            .size_full()
            .child(layer)
            .children(hint.map(|(b, text)| spot_hint(b, text, step)))
    }

    fn welcome_hello(&self) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(title("Welcome to Wiz", 0))
            .child(stagger_in(
                div()
                    .text_size(px(15.))
                    .text_color(c(palette().muted))
                    .child("Terminals, files and containers for all your servers."),
                "welcome-tagline",
                6,
            ))
    }

    fn welcome_look(&self, look: &LookControls, cx: &mut Context<Self>) -> Div {
        let s = crate::prefs::get();
        let oled = s.oled_black();
        let themes = [
            ("welcome-system", "System", Appearance::System),
            ("welcome-light", "Light", Appearance::Light),
            ("welcome-dark", "Dark", Appearance::Dark),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (id, name, look))| {
            let on = s.appearance() == look;
            let mock = match look {
                Appearance::System => div()
                    .size_full()
                    .flex()
                    .child(window_mock(false, oled))
                    .child(window_mock(true, oled)),
                _ => div()
                    .size_full()
                    .flex()
                    .child(window_mock(look == Appearance::Dark, oled)),
            };
            stagger_in(
                keyboard(div().id(id))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .cursor_pointer()
                    .child(
                        div()
                            .w(px(148.))
                            .h(px(92.))
                            .rounded(px(6.))
                            .overflow_hidden()
                            .border_2()
                            .border_color(c(if on { accent() } else { palette().border }))
                            .hover(|s| s.border_color(c(palette().muted)))
                            .child(mock),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(c(if on { palette().text } else { palette().muted }))
                            .child(name),
                    )
                    .on_click(cx.listener(move |t, _, _, cx| {
                        t.update_prefs(|s| s.appearance = Some(look), cx)
                    })),
                ("welcome-theme", i),
                i + 5,
            )
        });
        let blur = s.blur();
        let tinted = !s.blur_tint().is_empty();
        let labeled = |label: &'static str, control: AnyElement| {
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(div().w(px(70.)).text_color(c(palette().muted)).child(label))
                .child(control)
        };
        div()
            .flex()
            .flex_col()
            .gap_6()
            .child(title("Pick a look", 1))
            .child(div().flex().gap_3().children(themes))
            .child(stagger_in(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .gap_4()
                            .child(checkbox("welcome-oled", oled, "OLED black").on_click(
                                cx.listener(move |t, _, _, cx| {
                                    t.update_prefs(|s| s.oled_black = Some(!oled), cx)
                                }),
                            ))
                            .child(
                                checkbox("welcome-blur", blur, "Blurred background").on_click(
                                    cx.listener(move |t, _, _, cx| {
                                        t.update_prefs(|s| s.blur = Some(!blur), cx)
                                    }),
                                ),
                            )
                            .when(blur, |d| {
                                d.child(fade_in(
                                    div().child(look.blur.clone()),
                                    "welcome-blur-amount",
                                ))
                            }),
                    )
                    .when(blur, |d| {
                        d.child(fade_in(
                            labeled("Tint", look.tint.clone().into_any_element()),
                            "welcome-blur-tint",
                        ))
                    })
                    .when(blur && tinted, |d| {
                        d.child(fade_in(
                            labeled("Strength", look.tint_amount.clone().into_any_element()),
                            "welcome-blur-tint-amount",
                        ))
                    }),
                "welcome-toggles",
                8,
            ))
            .child(stagger_in(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .w(px(70.))
                            .text_color(c(palette().muted))
                            .child("Contrast"),
                    )
                    .children(
                        [
                            ("welcome-contrast-system", "System", Contrast::System),
                            ("welcome-contrast-standard", "Standard", Contrast::Standard),
                            ("welcome-contrast-high", "High", Contrast::High),
                        ]
                        .map(|(id, name, contrast)| {
                            if s.contrast() == contrast {
                                primary_button(id, name)
                            } else {
                                button(id, name)
                            }
                            .on_click(cx.listener(
                                move |t, _, _, cx| {
                                    t.update_prefs(|s| s.contrast = Some(contrast), cx)
                                },
                            ))
                        }),
                    ),
                "welcome-contrast",
                9,
            ))
            .child(stagger_in(
                div().child(look.picker.clone()),
                "welcome-accent",
                10,
            ))
    }

    fn welcome_privacy(&self, cx: &mut Context<Self>) -> Div {
        let hide = crate::prefs::get().hide_sensitive();
        let preview = format!(
            "ssh {} -p {}",
            privacy::redact("admin@10.0.4.12"),
            privacy::port(2222)
        );
        div()
            .flex()
            .flex_col()
            .gap_6()
            .child(title("Safe for screen sharing", 2))
            .child(stagger_in(
                div()
                    .px_4()
                    .py_3()
                    .rounded(px(4.))
                    .bg(c(palette().panel))
                    .border_1()
                    .border_color(c(palette().border_variant))
                    .font_family(mono())
                    .text_size(px(15.))
                    .child(letters(&preview, "welcome-preview", hide as usize, 0)),
                "welcome-preview-box",
                6,
            ))
            .child(stagger_in(
                div().child(
                    checkbox("welcome-hide", hide, "Hide sensitive information")
                        .on_click(cx.listener(|t, _, _, cx| t.toggle_hide(cx))),
                ),
                "welcome-hide-row",
                8,
            ))
    }

    fn welcome_secrets(&self, cx: &mut Context<Self>) -> Div {
        let store = secrets::store();
        let picks = div()
            .flex()
            .gap_1()
            .children(secrets::STORES.iter().enumerate().map(|(i, &s)| {
                if store == s {
                    primary_button(("welcome-store", i), s.name())
                } else {
                    button(("welcome-store", i), s.name())
                        .on_click(cx.listener(move |t, _, w, cx| t.switch_store(s, w, cx)))
                }
            }));
        let (hint, master) = match store {
            Store::File => (
                "Saved passwords go to an encrypted file, sealed with AES-256 under a key \
                 from a master password (Argon2id). It can't be recovered if you forget it.",
                Some(secrets::file_exists()),
            ),
            #[cfg(target_os = "macos")]
            Store::Keychain => ("Saved passwords go to the macOS Keychain.", None),
        };
        div()
            .flex()
            .flex_col()
            .gap_6()
            .child(title("Keep passwords safe", 3))
            .child(stagger_in(
                div().text_color(c(palette().muted)).child(hint),
                "welcome-secrets-hint",
                6,
            ))
            .child(stagger_in(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .when(secrets::STORES.len() > 1, |d| d.child(picks))
                    .map(|d| match master {
                        Some(false) => d.child(
                            primary_button("welcome-master", "Create master password").on_click(
                                cx.listener(|t, _, w, cx| t.show_unlock(UnlockMode::Create, w, cx)),
                            ),
                        ),
                        Some(true) => d.child(
                            div()
                                .text_xs()
                                .text_color(c(palette().muted))
                                .child("Master password is set"),
                        ),
                        None => d,
                    }),
                "welcome-secrets-row",
                8,
            ))
    }

    fn welcome_done(&self) -> Div {
        let tips = [
            ("quick_connect", "Connect to user@host once"),
            ("new_host", "Save a host"),
            ("split", "Split the terminal"),
            ("help", "See every shortcut"),
        ];
        let rows = tips
            .into_iter()
            .filter_map(|(id, name)| {
                let keys = crate::shortcuts::keys(id)?;
                Some((name, crate::platform::format_keys(&keys)))
            })
            .enumerate()
            .map(|(i, (name, keys))| {
                stagger_in(
                    div()
                        .py_1()
                        .flex()
                        .items_center()
                        .justify_between()
                        .border_b_1()
                        .border_color(c(palette().border_variant))
                        .child(name)
                        .child(
                            div().flex().gap_1().children(
                                crate::shortcuts::keycaps(&keys)
                                    .into_iter()
                                    .map(|k| keycap(k, false)),
                            ),
                        ),
                    ("welcome-tip", i),
                    i + 6,
                )
            });
        div()
            .flex()
            .flex_col()
            .gap_6()
            .child(title("You're all set", 4))
            .child(div().flex().flex_col().gap_1().children(rows))
    }
}
