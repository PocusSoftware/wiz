use wiz_core::import::{self, Candidate};

use super::*;
use crate::dialogs::import::{ImportDialog, ImportEvent};

impl Workspace {
    pub(super) fn open_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay.is_some() {
            return;
        }
        let existing = self.cfg.hosts.clone();
        let dialog = cx.new(|cx| ImportDialog::new(existing, cx));
        cx.subscribe_in(&dialog, window, |this, _, ev: &ImportEvent, window, cx| {
            this.overlay = None;
            window.focus(&this.focus, cx);
            if let ImportEvent::Import(picked) = ev {
                this.import_hosts(picked.clone(), window, cx);
            }
            cx.notify();
        })
        .detach();
        dialog.update(cx, |d, cx| d.focus_first(window, cx));
        self.overlay = Some(Overlay::Import(dialog));
        cx.notify();
    }

    fn import_hosts(
        &mut self,
        picked: Vec<Candidate>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if picked.iter().any(|c| c.secret.is_some()) {
            self.with_secrets(
                move |this, _, cx| this.finish_import(picked, cx),
                window,
                cx,
            );
        } else {
            self.finish_import(picked, cx);
        }
    }

    fn finish_import(&mut self, mut picked: Vec<Candidate>, cx: &mut Context<Self>) {
        picked.retain(|c| {
            !self
                .cfg
                .hosts
                .iter()
                .any(|h| h.account() == c.host.account())
        });
        cx.spawn(async move |this, cx| {
            let (picked, failed) = cx
                .background_spawn(async move {
                    let failed = import::store_secrets(&picked);
                    (picked, failed)
                })
                .await;
            this.update(cx, |t, cx| {
                let n = picked.len();
                import::add(
                    &mut t.cfg.hosts,
                    picked.into_iter().map(|c| c.host).collect(),
                );
                t.save_config(cx);
                let plural = if n == 1 { "host" } else { "hosts" };
                match failed {
                    0 => t.set_status(format!("Imported {n} {plural}."), false),
                    f => t.set_status(
                        format!("Imported {n} {plural}, but {f} passwords could not be saved."),
                        true,
                    ),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
