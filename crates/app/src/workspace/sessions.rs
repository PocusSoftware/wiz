//! What opens on a connection: shells (tabs or split panes), files, Docker and desktop tabs.

use super::*;

impl Workspace {
    pub(super) fn open_shell(
        &mut self,
        label: String,
        conn: Arc<Connection>,
        password: Option<Secret>,
        command: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.spawn_shell(label, conn, password, command, None, window, cx);
    }

    /// Open a shell as a new tab, or as a new pane of tab `split_into` (a tab id).
    #[expect(
        clippy::too_many_arguments,
        reason = "each is a separate input, a struct would only be built to be taken apart"
    )]
    pub(super) fn spawn_shell(
        &mut self,
        label: String,
        conn: Arc<Connection>,
        password: Option<Secret>,
        command: Option<String>,
        split_into: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let account = self
            .conns
            .iter()
            .find(|(_, l)| std::ptr::eq(l.conn.as_ptr(), Arc::as_ptr(&conn)))
            .map(|(k, _)| k.clone())
            .unwrap_or_default();
        let startup = if command.is_none() {
            self.cfg.host(&account).and_then(|h| h.startup.clone())
        } else {
            None
        };
        let saved_command = command.clone();
        cx.spawn_in(window, async move |this, cx| {
            let c = conn.clone();
            let r = runtime::spawn(async move { c.open_shell(100, 30, command.as_deref()).await })
                .await;
            this.update_in(cx, |this, window, cx| match r {
                Ok(shell) => {
                    let view = cx.new(|cx| {
                        let mut v = TerminalView::new(shell, password.clone(), cx);
                        v.command = saved_command;
                        if let Some(line) = startup {
                            v.run_on_prompt(line);
                        }
                        v
                    });
                    let pane = Pane {
                        view,
                        conn: Some(conn),
                        account,
                        password,
                    };
                    this.add_shell_pane(label, pane, split_into, window, cx);
                }
                Err(e) => {
                    this.set_status(format!("{label}: {e}"), true);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Open a shell on this computer, in `dir` when given, as a new tab, or as a new pane of tab
    /// `split_into`.
    pub fn open_local_shell(
        &mut self,
        split_into: Option<u64>,
        dir: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let r = runtime::spawn(async move {
                wiz_core::local::open_shell(100, 30, dir.as_deref()).await
            })
            .await;
            this.update_in(cx, |this, window, cx| match r {
                Ok(shell) => {
                    let view = cx.new(|cx| TerminalView::new(shell, None, cx));
                    let pane = Pane {
                        view,
                        conn: None,
                        account: String::new(),
                        password: None,
                    };
                    this.add_shell_pane("Local".into(), pane, split_into, window, cx);
                }
                Err(e) => {
                    this.set_status(format!("Local terminal: {e}"), true);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn add_shell_pane(
        &mut self,
        label: String,
        pane: Pane,
        split_into: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.watch_terminal(&pane.view, window, cx);
        self.push_or_split(label.into(), PaneView::Shell(pane), split_into, window, cx);
    }

    /// A Docker tab for the host.
    pub(super) fn open_docker(
        &mut self,
        host: Host,
        conn: Arc<Connection>,
        password: Option<Secret>,
        split_into: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = format!("{} · docker", host.name);
        let account = host.account();
        let view = cx.new(|cx| DockerView::new(Backend::Remote(conn.clone()), true, cx));
        cx.subscribe_in(
            &view,
            window,
            move |this, _, ev: &DockerEvent, window, cx| {
                this.on_docker_event(
                    ev,
                    Some((host.name.clone(), conn.clone(), password.clone())),
                    window,
                    cx,
                )
            },
        )
        .detach();
        self.open_view(
            label,
            ViewKind::Docker(view),
            Some(account),
            split_into,
            window,
            cx,
        );
    }

    /// The host's remote desktop, as a tab of its own.
    pub(super) fn open_desktop(
        &mut self,
        host: &Host,
        conn: Arc<Connection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.new(|cx| DesktopView::new(DesktopSource::Xvnc(conn), window, cx));
        self.open_view(
            format!("{} · VNC", host.name),
            ViewKind::Desktop(view),
            Some(host.account()),
            None,
            window,
            cx,
        );
    }

    /// Open the desktop of RDP host `host`, through an SSH connection to its last jump host
    /// when it has one.
    pub(super) fn open_rdp(&mut self, host: Host, window: &mut Window, cx: &mut Context<Self>) {
        if !secrets::ready() {
            self.with_secrets(move |this, w, cx| this.open_rdp(host, w, cx), window, cx);
            return;
        }
        match self.cfg.jump_chain(&host) {
            Ok(chain) => match chain.last() {
                Some(jump) => {
                    self.connect(jump.clone(), None, Open::Rdp(Box::new(host)), window, cx)
                }
                None => self.open_rdp_tab(&host, None, window, cx),
            },
            Err(e) => self.set_status(format!("{}: {e}", host.name), true),
        }
    }

    pub(super) fn open_rdp_tab(
        &mut self,
        host: &Host,
        via: Option<Arc<Connection>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(names) = self.data_key() else {
            return;
        };
        let attempt = self.allocate_id();
        let certs = CertVerifier {
            path: CertVerifier::default_path()
                .unwrap_or_else(|_| PathBuf::from("rdp_certificates")),
            prompt: Arc::new(GuiPrompt {
                attempt,
                proof: Proof::Certificate,
                tx: self.trust_tx.clone(),
                prompting: Arc::default(),
            }),
            names,
        };
        let source = DesktopSource::Rdp {
            host: Box::new(host.clone()),
            via,
            certs,
        };
        let view = cx.new(|cx| DesktopView::new(source, window, cx));
        self.open_view(
            format!("{} · RDP", host.name),
            ViewKind::Desktop(view),
            Some(host.account()),
            None,
            window,
            cx,
        );
    }

    pub(super) fn open_view(
        &mut self,
        label: String,
        kind: ViewKind,
        account: Option<String>,
        split_into: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = SharedString::from(label);
        let pane = PaneView::View(ViewPane {
            kind,
            label: label.clone(),
            account,
            focus: cx.focus_handle(),
        });
        self.push_or_split(label, pane, split_into, window, cx);
    }

    fn push_or_split(
        &mut self,
        label: SharedString,
        pane: PaneView,
        split_into: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = split_into.and_then(|id| self.tab_index(id)).filter(|&ix| {
            let tab = &self.tabs[ix];
            tab.single_view().is_none() && tab.panes.len() < split::max_panes()
        });
        let ix = if let Some(ix) = target {
            self.tabs[ix].add(pane);
            ix
        } else {
            let tab = self.new_tab(label, vec![pane], cx);
            self.tabs.push(tab);
            self.tabs.len() - 1
        };
        self.select_tab(ix, window, cx);
    }

    /// A files tab: this Mac on the left, the host on the right.
    pub(super) fn open_sftp(
        &mut self,
        host: Host,
        conn: Arc<Connection>,
        split_into: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = format!("{} · files", host.name);
        let names: Vec<(String, String)> = self
            .cfg
            .hosts
            .iter()
            .filter(|h| h.protocol == Protocol::Ssh)
            .map(|h| (h.account(), h.name.clone()))
            .collect();
        cx.spawn_in(window, async move |this, cx| {
            let c = conn.clone();
            let r = runtime::spawn(async move { c.open_sftp().await }).await;
            this.update_in(cx, |this, window, cx| match r {
                Ok(sftp) => {
                    let remote = SftpSource::Remote(Box::new(RemoteRef {
                        label: host.name.clone(),
                        host: host.clone(),
                        sftp: Arc::new(sftp),
                        conn: conn.clone(),
                    }));
                    let view = cx.new(|cx| SftpView::new(SftpSource::Local, remote, names, cx));
                    cx.subscribe_in(&view, window, |this, view, ev: &SftpEvent, window, cx| {
                        this.on_sftp_event(view.downgrade(), ev, window, cx)
                    })
                    .detach();
                    view.update(cx, SftpView::load);
                    this.open_view(
                        label,
                        ViewKind::Sftp(view),
                        Some(host.account()),
                        split_into,
                        window,
                        cx,
                    );
                }
                Err(e) => {
                    this.set_status(format!("{}: {e}", host.name), true);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Show the host in one side of an open files tab.
    pub(super) fn attach_sftp(
        &mut self,
        host: Host,
        conn: Arc<Connection>,
        view: gpui::WeakEntity<SftpView>,
        side: SftpSide,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let c = conn.clone();
            let r = runtime::spawn(async move { c.open_sftp().await }).await;
            this.update_in(cx, |this, _, cx| match r {
                Ok(sftp) => {
                    let src = SftpSource::Remote(Box::new(RemoteRef {
                        label: host.name.clone(),
                        host: host.clone(),
                        sftp: Arc::new(sftp),
                        conn: conn.clone(),
                    }));
                    view.update(cx, |v, cx| v.set_source(side, src, cx)).ok();
                }
                Err(e) => {
                    this.set_status(format!("{}: {e}", host.name), true);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn on_sftp_event(
        &mut self,
        view: gpui::WeakEntity<SftpView>,
        ev: &SftpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            SftpEvent::PickHost {
                side,
                account: None,
            } => {
                view.update(cx, |v, cx| v.set_source(*side, SftpSource::Local, cx))
                    .ok();
            }
            SftpEvent::PickHost {
                side,
                account: Some(acct),
            } => {
                // Look the host up by account: the list may have changed since the tab opened.
                match self.cfg.host_index(acct) {
                    Some(ix) => self.open_host(ix, Open::SftpSource(view, *side), window, cx),
                    None => {
                        self.set_status("That host no longer exists.", true);
                        cx.notify();
                    }
                }
            }
        }
    }

    fn on_docker_event(
        &mut self,
        ev: &DockerEvent,
        remote: Option<(String, Arc<Connection>, Option<Secret>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            DockerEvent::Shell { id, name } => {
                let Some((host, conn, pw)) = remote else {
                    return;
                };
                match docker::exec_shell_command(id) {
                    Ok(cmd) => {
                        self.open_shell(format!("{host} · {name}"), conn, pw, Some(cmd), window, cx)
                    }
                    Err(e) => {
                        self.set_status(e.to_string(), true);
                        cx.notify();
                    }
                }
            }
            DockerEvent::Logs { name, id, backend } => {
                let (id, backend) = (id.clone(), backend.clone());
                let view = cx.new(|cx| LogView::new(backend, id, cx));
                self.open_view(
                    format!("{name} · logs"),
                    ViewKind::Logs(view),
                    None,
                    None,
                    window,
                    cx,
                );
            }
        }
    }

    pub(super) fn open_local_docker(
        &mut self,
        split_into: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.new(|cx| DockerView::new(Backend::Local, false, cx));
        cx.subscribe_in(&view, window, |this, _, ev: &DockerEvent, window, cx| {
            this.on_docker_event(ev, None, window, cx)
        })
        .detach();
        self.open_view(
            "Local Docker".into(),
            ViewKind::Docker(view),
            None,
            split_into,
            window,
            cx,
        );
    }
}
