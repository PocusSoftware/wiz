//! The parts of the host form only SSH hosts have: startup command, forwarding and how
//! the host logs in.

use gpui::{ClickEvent, ClipboardItem, Context, div, prelude::*};
use wiz_core::secrets;

use super::{HostForm, Mode, choice, field};
use crate::prefs;
use crate::theme::*;
use crate::widgets::{button, checkbox};

const NEW_KEY_COMMAND: &str = "ssh-keygen -t ecdsa -b 384";

impl HostForm {
    pub(super) fn check_key(&mut self, cx: &mut Context<Self>) {
        let typed = self.key_path.read(cx).value().trim().to_string();
        let path = wiz_core::config::expand_home(&typed);
        let task = cx.background_spawn(async move { wiz_core::session::is_ed25519_key(&path) });
        cx.spawn(async move |this, cx| {
            let ed25519 = task.await;
            this.update(cx, |t, cx| {
                if t.key_path.read(cx).value().trim() == typed {
                    t.ed25519_key = ed25519;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn key_hint(&self, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_xs().text_color(c(palette().muted)).child(
                "OpenSSH now makes ECDSA P-384 keys by default. This Ed25519 key still \
                 works. To switch, run the copied command, then add the new id_ecdsa.pub \
                 to the server's authorized_keys.",
            ))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        button("key-hint-copy", "Copy command")
                            .tab_index(1)
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    NEW_KEY_COMMAND.into(),
                                ));
                            })),
                    )
                    .child(
                        button("key-hint-hide", "Don't show again")
                            .tab_index(1)
                            .on_click(cx.listener(|t, _, _, cx| {
                                if let Err(e) = prefs::update(|s| s.key_type_hint = Some(false)) {
                                    t.error = Some(e.to_string().into());
                                }
                                cx.notify();
                            })),
                    ),
            )
    }

    pub(super) fn ssh_fields(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mode = self.mode;
        let mode_tab = |id: &'static str, text: &str, to: Mode| {
            choice(id, text, mode == to).on_click(cx.listener(move |t, _: &ClickEvent, _, cx| {
                t.mode = to;
                cx.notify();
            }))
        };
        // Without local programs there is no agent or X server to forward to. A host synced
        // from a desktop keeps the option shown while it is on, so it can be turned off.
        let local = crate::platform::LOCAL_SHELL;
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(field("Startup command", &self.startup))
            .child(field("Port forwarding", &self.forwards))
            .when(local || self.forward_agent, |d| {
                d.child(
                    checkbox("forward-agent", self.forward_agent, "Forward SSH agent").on_click(
                        cx.listener(|t, _, _, cx| {
                            t.forward_agent = !t.forward_agent;
                            cx.notify();
                        }),
                    ),
                )
            })
            .when(self.forward_agent, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(c(palette().muted))
                        .child("Programs on the server can use your keys while connected."),
                )
            })
            .when(local || self.forward_x11, |d| {
                d.child(
                    checkbox("forward-x11", self.forward_x11, "Forward X11").on_click(cx.listener(
                        |t, _, _, cx| {
                            t.forward_x11 = !t.forward_x11;
                            cx.notify();
                        },
                    )),
                )
            })
            .when(self.forward_x11, |d| {
                d.child(div().text_xs().text_color(c(palette().muted)).child(
                    "Graphical programs on the server open here. Needs an X server on \
                         this computer, like XQuartz or VcXsrv.",
                ))
            })
            .child(self.logo_field(cx))
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(mode_tab("auth-pw", "Password", Mode::Password))
                    .child(mode_tab("auth-key", "SSH key", Mode::Key))
                    .when(local || mode == Mode::Agent, |d| {
                        d.child(mode_tab("auth-agent", "SSH agent", Mode::Agent))
                    }),
            )
            .when(mode == Mode::Password, |d| {
                d.child(field(
                    &format!("Password (stored in the {})", secrets::store().label()),
                    &self.password,
                ))
            })
            .when(mode == Mode::Agent, |d| {
                d.child(div().text_xs().text_color(c(palette().muted)).child(
                    "Logs in with the keys in your SSH agent (1Password, \
                 Secretive, ssh-add). Set another agent under Settings, \
                 Passwords.",
                ))
            })
            .when(mode == Mode::Key, |d| {
                d.child(
                    div()
                        .flex()
                        .gap_2()
                        .items_end()
                        .child(field("Private key", &self.key_path).flex_1().min_w_0())
                        .child(
                            button("browse", "Browse")
                                .flex_shrink_0()
                                .tab_index(1)
                                .on_click(cx.listener(|t, _, _, cx| t.browse(cx))),
                        ),
                )
                .when(self.ed25519_key && prefs::get().key_type_hint(), |d| {
                    d.child(self.key_hint(cx))
                })
                .child(field(
                    &format!(
                        "Key passphrase (stored in the {})",
                        secrets::store().label()
                    ),
                    &self.passphrase,
                ))
            })
    }
}
