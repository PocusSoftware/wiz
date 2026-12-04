//! The parts of the host form only SSH hosts have: startup command, forwarding and how
//! the host logs in.

use gpui::{ClickEvent, Context, div, prelude::*};
use wiz_core::secrets;

use super::{HostForm, Mode, choice, field};
use crate::theme::*;
use crate::widgets::{button, checkbox};

impl HostForm {
    pub(super) fn ssh_fields(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mode = self.mode;
        let mode_tab = |id: &'static str, text: &str, to: Mode| {
            choice(id, text, mode == to).on_click(cx.listener(move |t, _: &ClickEvent, _, cx| {
                t.mode = to;
                cx.notify();
            }))
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(field("Startup command", &self.startup))
            .child(field("Port forwarding", &self.forwards))
            .child(
                checkbox("forward-agent", self.forward_agent, "Forward SSH agent").on_click(
                    cx.listener(|t, _, _, cx| {
                        t.forward_agent = !t.forward_agent;
                        cx.notify();
                    }),
                ),
            )
            .when(self.forward_agent, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(c(palette().muted))
                        .child("Programs on the server can use your keys while connected."),
                )
            })
            .child(
                checkbox("forward-x11", self.forward_x11, "Forward X11").on_click(cx.listener(
                    |t, _, _, cx| {
                        t.forward_x11 = !t.forward_x11;
                        cx.notify();
                    },
                )),
            )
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
                    .child(mode_tab("auth-agent", "SSH agent", Mode::Agent)),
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
