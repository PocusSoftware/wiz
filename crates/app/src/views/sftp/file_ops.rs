//! New folder, rename and delete: the prompt bar that asks, and running the operation.

use super::*;

pub(super) enum FsOp {
    Mkdir(String),
    Rename(String, String),
    Delete(Vec<String>),
}

impl SftpView {
    pub(super) fn dismiss_file_prompt(&mut self, side: Side) {
        if matches!(self.prompts.front(),
            Some(Prompt::Delete(s, _) | Prompt::Rename(s, _) | Prompt::NewFolder(s)) if *s == side
        ) {
            self.prompts.pop_front();
        }
    }

    fn open_prompt(
        &mut self,
        prompt: Prompt,
        initial: &str,
        focus_input: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prompt_input.update(cx, |i, _| i.set_value(initial));
        if !matches!(self.prompts.front(), Some(Prompt::Conflict { .. })) {
            self.prompts.pop_front();
        }
        self.prompts.push_front(prompt);
        if focus_input {
            window.focus(&self.prompt_input.focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn close_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompts.pop_front();
        window.focus(&self.pane(self.active).focus, cx);
        cx.notify();
    }

    pub(super) fn ask_new_folder(
        &mut self,
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_prompt(Prompt::NewFolder(side), "", true, window, cx);
    }

    pub(super) fn ask_rename(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        let names = self.pane(side).selected_names();
        if let [name] = names.as_slice() {
            let name = name.clone();
            let base = base_name(&name).to_string();
            self.open_prompt(Prompt::Rename(side, name), &base, true, window, cx);
        }
    }

    pub(super) fn ask_delete(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        let names = self.pane(side).selected_names();
        if !names.is_empty() {
            self.open_prompt(Prompt::Delete(side, names), "", false, window, cx);
            window.focus(&self.confirm_focus, cx);
        }
    }

    fn confirm_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.prompt_input.read(cx).value().trim().to_string();
        match self.prompts.pop_front() {
            Some(Prompt::NewFolder(side)) if !value.is_empty() => {
                self.fs_op(side, FsOp::Mkdir(value), cx)
            }
            Some(Prompt::Rename(side, old)) if !value.is_empty() && value != base_name(&old) => {
                let new = match old.rsplit_once('/') {
                    Some((dir, _)) => format!("{dir}/{value}"),
                    None => value,
                };
                self.fs_op(side, FsOp::Rename(old, new), cx)
            }
            Some(Prompt::Delete(side, names)) => self.fs_op(side, FsOp::Delete(names), cx),
            _ => {}
        }
        window.focus(&self.pane(self.active).focus, cx);
        cx.notify();
    }

    fn resolve_conflict(&mut self, overwrite: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Prompt::Conflict { mut job, existing }) = self.prompts.pop_front() else {
            return;
        };
        if !overwrite {
            job.names.retain(|name| !existing.contains(name));
        }
        window.focus(&self.pane(self.active).focus, cx);
        self.run_transfer(job, cx);
        cx.notify();
    }

    // ---------- file operations ----------

    pub(super) fn fs_op(&mut self, side: Side, op: FsOp, cx: &mut Context<Self>) {
        self.pane_mut(side).error = None;
        let source = self.pane(side).source.clone();
        let dir = self.pane(side).path.clone();
        cx.spawn(async move |this, cx| {
            let r: Result<(), wiz_core::Error> = match source {
                Source::Remote(rr) => {
                    let sftp = rr.sftp;
                    runtime::spawn(async move {
                        match op {
                            FsOp::Mkdir(n) => sftp.mkdir(&sftp::join(&dir, &n)).await,
                            FsOp::Rename(a, b) => {
                                sftp.rename(&sftp::join(&dir, &a), &sftp::join(&dir, &b))
                                    .await
                            }
                            FsOp::Delete(names) => {
                                for n in names {
                                    sftp.remove(&sftp::join(&dir, &n)).await?;
                                }
                                Ok(())
                            }
                        }
                    })
                    .await
                }
                Source::Local => {
                    runtime::spawn(async move {
                        tokio::task::spawn_blocking(move || {
                            let d = PathBuf::from(dir);
                            match op {
                                FsOp::Mkdir(n) => local::mkdir(&d.join(n)),
                                FsOp::Rename(a, b) => local::rename(&d.join(a), &d.join(b)),
                                FsOp::Delete(names) => {
                                    for n in names {
                                        local::remove(&d.join(n))?;
                                    }
                                    Ok(())
                                }
                            }
                        })
                        .await
                        .map_err(|e| wiz_core::Error::Sftp(e.to_string()))?
                    })
                    .await
                }
            };
            this.update(cx, |t, cx| {
                if let Err(e) = r {
                    t.pane_mut(side).error = Some(e.to_string().into());
                }
                t.refresh(side, cx);
            })
            .ok();
        })
        .detach();
    }

    // ---------- transfers ----------

    pub(super) fn prompt_bar(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let prompt = self.prompts.front()?;
        let cancel =
            button("p-cancel", "Cancel").on_click(cx.listener(|t, _, w, cx| t.close_prompt(w, cx)));
        let bar = div()
            .px_2()
            .py(px(5.))
            .flex()
            .items_center()
            .gap_2()
            .border_t_1()
            .border_color(c(palette().border))
            .bg(c(palette().elevated))
            .on_key_down(cx.listener(
                |t, ev: &KeyDownEvent, w, cx| match ev.keystroke.key.as_str() {
                    "enter" => {
                        t.confirm_prompt(w, cx);
                        cx.stop_propagation();
                    }
                    "escape" => {
                        t.close_prompt(w, cx);
                        cx.stop_propagation();
                    }
                    _ => {}
                },
            ));
        Some(match prompt {
            Prompt::NewFolder(side) => bar
                .child(div().child(format!(
                    "New folder in {}:",
                    self.pane(*side).source.label()
                )))
                .child(div().w(px(240.)).child(self.prompt_input.clone()))
                .child(
                    primary_button("p-ok", "Create")
                        .on_click(cx.listener(|t, _, w, cx| t.confirm_prompt(w, cx))),
                )
                .child(cancel)
                .into_any_element(),
            Prompt::Rename(_, old) => bar
                .child(div().child(format!("Rename {old} to:")))
                .child(div().w(px(240.)).child(self.prompt_input.clone()))
                .child(
                    primary_button("p-ok", "Rename")
                        .on_click(cx.listener(|t, _, w, cx| t.confirm_prompt(w, cx))),
                )
                .child(cancel)
                .into_any_element(),
            Prompt::Delete(side, names) => bar
                .child(div().text_color(c(danger())).child(if names.len() == 1 {
                    format!(
                        "Delete {} permanently from {}?",
                        names[0],
                        self.pane(*side).source.label()
                    )
                } else {
                    format!(
                        "Delete {} items permanently from {}?",
                        names.len(),
                        self.pane(*side).source.label()
                    )
                }))
                .child(div().flex_1())
                .child(
                    button("p-ok", "Delete")
                        .track_focus(&self.confirm_focus)
                        .bg(c(danger()))
                        .text_color(c(on_danger()))
                        .on_click(cx.listener(|t, _, w, cx| t.confirm_prompt(w, cx))),
                )
                .child(cancel)
                .into_any_element(),
            Prompt::Conflict { job, existing } => bar
                .child(div().min_w_0().truncate().child(format!(
                    "{} already exist{} in {} ({}): {}{}",
                    existing.len(),
                    if existing.len() == 1 { "s" } else { "" },
                    crate::privacy::redact(&job.dst_dir),
                    job.to_src.label(),
                    existing[..existing.len().min(3)].join(", "),
                    if existing.len() > 3 { ", ..." } else { "" }
                )))
                .child(div().flex_1())
                .child(
                    primary_button("p-over", "Overwrite")
                        .debug_selector(|| "p-over".into())
                        .on_click(cx.listener(|t, _, w, cx| t.resolve_conflict(true, w, cx))),
                )
                .child(
                    button("p-skip", "Skip existing")
                        .on_click(cx.listener(|t, _, w, cx| t.resolve_conflict(false, w, cx))),
                )
                .child(cancel)
                .into_any_element(),
        })
    }
}
