use std::path::PathBuf;

use gpui::{
    Context, EventEmitter, FocusHandle, Focusable, IntoElement, KeyDownEvent, PathPromptOptions,
    Render, SharedString, Window, div, prelude::*, px,
};
use wiz_core::config::Host;
use wiz_core::import::{self, Candidate, Source, State};
use wiz_core::privacy;
use wiz_core::secrets::Kind;

use crate::theme::*;
use crate::widgets::{button, checkbox, close_button, dialog, dialog_header, primary_button};

pub enum ImportEvent {
    Import(Vec<Candidate>),
    Cancelled,
}

impl EventEmitter<ImportEvent> for ImportDialog {}

pub struct ImportDialog {
    known: Vec<(Source, PathBuf)>,
    existing: Vec<Host>,
    user: String,
    loaded: Option<(Source, Vec<Candidate>)>,
    picked: Vec<bool>,
    loading: bool,
    error: Option<SharedString>,
    focus: FocusHandle,
}

fn shown(s: &str) -> String {
    if privacy::hide() {
        privacy::mask()
    } else {
        s.into()
    }
}

impl ImportDialog {
    pub fn new(existing: Vec<Host>, cx: &mut Context<Self>) -> Self {
        Self {
            known: import::known(),
            existing,
            user: crate::platform::local_user().unwrap_or_default(),
            loaded: None,
            picked: Vec::new(),
            loading: false,
            error: None,
            focus: cx.focus_handle(),
        }
    }

    pub fn focus_first(&self, window: &mut Window, cx: &mut gpui::App) {
        window.focus(&self.focus, cx);
    }

    fn load(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.loading = true;
        self.error = None;
        let user = self.user.clone();
        let existing = self.existing.clone();
        let task = cx.background_spawn(async move { import::read(&path, &user, &existing) });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            this.update(cx, |t, cx| {
                t.loading = false;
                match r {
                    Ok((source, found)) if found.is_empty() => {
                        t.error = Some(
                            format!("No SSH hosts found in this {} file.", source.name()).into(),
                        );
                        t.loaded = None;
                    }
                    Ok((source, found)) => {
                        t.picked = found.iter().map(|c| c.state == State::New).collect();
                        t.loaded = Some((source, found));
                    }
                    Err(e) => {
                        t.error = Some(
                            match e {
                                wiz_core::Error::Config(m) => {
                                    format!("Can't import this file: {m}.")
                                }
                                e => format!("Could not read the file: {e}"),
                            }
                            .into(),
                        );
                        t.loaded = None;
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn browse(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(p) = paths.into_iter().next()
            {
                this.update(cx, |t, cx| t.load(p, cx)).ok();
            }
        })
        .detach();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let Some((_, found)) = &self.loaded else {
            return;
        };
        let chosen: Vec<Candidate> = found
            .iter()
            .zip(&self.picked)
            .filter(|(c, on)| **on && c.state == State::New)
            .map(|(c, _)| c.clone())
            .collect();
        if !chosen.is_empty() {
            cx.emit(ImportEvent::Import(chosen));
        }
    }

    fn count(&self) -> usize {
        self.picked.iter().filter(|p| **p).count()
    }

    fn row(&self, i: usize, cand: &Candidate, cx: &mut Context<Self>) -> gpui::Div {
        let h = &cand.host;
        let note = match (&cand.state, &cand.secret) {
            (State::Duplicate, _) => "Already saved".to_string(),
            (State::Invalid(why), _) => why.clone(),
            (State::New, Some((Kind::Password, _))) => "With password".into(),
            (State::New, Some((Kind::KeyPassphrase, _))) => "With key passphrase".into(),
            (State::New, None | Some((Kind::DataKey, _))) => String::new(),
        };
        let address = format!(
            "{}@{}:{}",
            shown(&h.user),
            shown(&h.host),
            privacy::port(h.port)
        );
        let on = self.picked.get(i).copied().unwrap_or(false);
        let new = cand.state == State::New;
        div()
            .flex()
            .items_center()
            .gap_2()
            .py(px(2.))
            .border_b_1()
            .border_color(c(palette().border_variant))
            .when(!new, |d| d.opacity(0.5))
            .child(
                checkbox(("import-pick", i), on, "")
                    .tab_index(1)
                    .when(new, |b| {
                        b.on_click(cx.listener(move |t, _, _, cx| {
                            if let Some(p) = t.picked.get_mut(i) {
                                *p = !*p;
                            }
                            cx.notify();
                        }))
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().truncate().child(shown(&h.name)))
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(c(palette().muted))
                            .child(address),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(c(palette().placeholder))
                    .child(note),
            )
    }
}

impl Focusable for ImportDialog {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ImportDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut sources = Vec::new();
        for (i, (source, path)) in self.known.iter().enumerate() {
            let path = path.clone();
            sources.push(
                button(("import-known", i), source.name())
                    .tab_index(1)
                    .on_click(cx.listener(move |t, _, _, cx| t.load(path.clone(), cx))),
            );
        }
        let count = self.count();
        let mut list = None;
        if let Some((source, found)) = &self.loaded {
            let new = found.iter().filter(|c| c.state == State::New).count();
            let saved = found.iter().filter(|c| c.state == State::Duplicate).count();
            let skipped = found.len() - new - saved;
            let mut rows = Vec::new();
            for (i, cand) in found.iter().enumerate() {
                rows.push(self.row(i, cand, cx));
            }
            list = Some(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(c(palette().muted))
                            .child(format!(
                                "{}: {new} new, {saved} already saved, {skipped} skipped",
                                source.name()
                            )),
                    )
                    .child(
                        div()
                            .id("import-list")
                            .max_h(px(320.))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .children(rows),
                    ),
            );
        }
        div()
            .id("import")
            .track_focus(&self.focus)
            .tab_group()
            .on_key_down(cx.listener(|t, ev: &KeyDownEvent, _, cx| {
                match ev.keystroke.key.as_str() {
                    "enter" => t.submit(cx),
                    "escape" => cx.emit(ImportEvent::Cancelled),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .map(|d| dialog(d, 460.))
            .child(dialog_header(
                "Import hosts",
                close_button("import-close", "Close (Esc)")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ImportEvent::Cancelled))),
            ))
            .child(div().text_xs().text_color(c(palette().muted)).child(
                "From your SSH config, MobaXterm sessions, a PuTTY registry export \
                         or a CSV file. Only CSV files carry passwords, and those go to the \
                         secret store.",
            ))
            .child(
                div().flex().flex_wrap().gap_1().children(sources).child(
                    button("import-browse", "Choose file")
                        .tab_index(1)
                        .on_click(cx.listener(|t, _, _, cx| t.browse(cx))),
                ),
            )
            .when(self.loading, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(c(palette().muted))
                        .child("Reading..."),
                )
            })
            .children(list)
            .when_some(self.error.clone(), |d, e| {
                d.child(div().text_xs().text_color(c(palette().red)).child(e))
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        button("import-cancel", "Cancel")
                            .tab_index(1)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ImportEvent::Cancelled))),
                    )
                    .when(count > 0, |d| {
                        d.child(
                            primary_button(
                                "import-go",
                                &match count {
                                    1 => "Import 1 host".to_string(),
                                    n => format!("Import {n} hosts"),
                                },
                            )
                            .tab_index(1)
                            .on_click(cx.listener(|t, _, _, cx| t.submit(cx))),
                        )
                    }),
            )
    }
}
