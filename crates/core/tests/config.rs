//! Saved hosts, settings and quick connect targets.

use wiz_core::config::{
    Appearance, AuthMethod, Config, Contrast, Host, Protocol, Settings, WindowControls,
    parse_target,
};
use wiz_core::secrets::DataKey;

#[test]
fn settings_defaults_and_roundtrip() {
    let d = Settings::default();
    assert!(!d.hide_sensitive() && d.mask_ipv6() && d.hide_secret_files() && d.animations());
    assert_eq!(
        (
            d.log_refresh_secs(),
            d.keepalive_secs(),
            d.rsync_hint_files()
        ),
        (2, 30, 500)
    );
    assert!(d.secret_file_patterns().iter().any(|p| p == ".env"));
    assert_eq!(d.window_controls(), WindowControls::Right);
    assert_eq!(d.accent_color(), "#3a63ec");
    assert!(!d.oled_black() && !d.blur() && !d.energy_saver());
    assert!(d.blur_tint().is_empty());
    assert_eq!(d.blur_tint_amount(), wiz_core::config::TINT_DEFAULT);
    assert!(!d.show_latency() && d.show_split_button() && d.show_privacy_button());
    assert!(d.show_new_tab_button());
    assert!(!d.show_stats() && !d.stats_shown());
    assert!(d.stats_cpu() && d.stats_memory() && d.stats_disk());
    assert!(d.stats_network() && d.stats_uptime());

    let s = Settings {
        hide_sensitive: Some(true),
        mask_ipv6: Some(false),
        extra_mask: Some(vec!["falcon".into()]),
        terminal_font_size: Some(15.0),
        shortcuts: Some([("split".to_string(), "cmd-alt-d".to_string())].into()),
        ..Default::default()
    };
    let text = toml::to_string_pretty(&s).unwrap();
    let back: Settings = toml::from_str(&text).unwrap();
    assert!(back.hide_sensitive() && !back.mask_ipv6());
    assert_eq!(back.extra_mask(), vec!["falcon".to_string()]);
    assert_eq!(back.terminal_font_size(), 15.0);
    assert_eq!(back.shortcuts()["split"], "cmd-alt-d");
    assert!(d.shortcuts().is_empty());
    // Window buttons are written as a plain word.
    let left: Settings = toml::from_str("window_controls = \"left\"").unwrap();
    assert_eq!(left.window_controls(), WindowControls::Left);
    // The look follows the system until one is picked.
    assert_eq!(d.appearance(), Appearance::System);
    assert_eq!(d.contrast(), Contrast::System);
    let look: Settings = toml::from_str("appearance = \"light\"\ncontrast = \"high\"").unwrap();
    assert_eq!(
        (look.appearance(), look.contrast()),
        (Appearance::Light, Contrast::High)
    );
    // Unset fields keep their defaults.
    assert!(back.mask_ipv4() && back.mask_ports() && back.log_tail_lines() == 2000);
}

#[test]
fn energy_saver_overrides_without_changing_the_saved_settings() {
    let mut s = Settings {
        show_latency: Some(true),
        show_stats: Some(true),
        blur: Some(true),
        docker_refresh_secs: Some(3),
        log_refresh_secs: Some(1),
        ..Default::default()
    };
    assert!(s.animate() && s.latency_shown() && s.blur_shown() && s.stats_shown());
    assert_eq!((s.docker_poll_secs(), s.log_poll_secs()), (3, 1));
    s.energy_saver = Some(true);
    assert!(!s.animate() && !s.latency_shown() && !s.blur_shown() && !s.stats_shown());
    assert_eq!((s.docker_poll_secs(), s.log_poll_secs()), (15, 5));
    assert!(s.animations() && s.show_latency() && s.blur() && s.show_stats());
    s.docker_refresh_secs = Some(30);
    assert_eq!(s.docker_poll_secs(), 30);
}

#[test]
fn colorful_is_the_default_and_old_files_keep_their_look() {
    let colorful = |text: &str| Settings::parse(text).unwrap().colorful();
    assert!(Settings::default().colorful());
    assert!(colorful(""));
    // From before `colorful`: monochrome icons decide.
    assert!(!colorful(
        "monochrome_icons = true\naccent_color = \"#ffffff\""
    ));
    assert!(colorful("monochrome_icons = false"));
    // Once written, `colorful` wins.
    assert!(!colorful("colorful = false\naccent_color = \"#3e63dd\""));
    assert!(colorful("colorful = true\nmonochrome_icons = true"));
    // The old key is not written back.
    let s = Settings::parse("monochrome_icons = true").unwrap();
    assert!(!toml::to_string(&s).unwrap().contains("monochrome"));
}

#[test]
fn roundtrip() {
    let cfg = Config {
        hosts: vec![
            Host {
                name: "a".into(),
                host: "h".into(),
                port: 2222,
                user: "u".into(),
                group: Some("prod".into()),
                pinned: true,
                jump: None,
                os: None,
                logo: None,
                tags: Vec::new(),
                startup: Some("cd /srv && ls".into()),
                forward_agent: true,
                forward_x11: false,
                forwards: wiz_core::config::Forward::parse_list("L8080:db:5432, D1080").unwrap(),
                protocol: Protocol::Ssh,
                domain: None,
                auth: AuthMethod::Password,
            },
            Host {
                name: "b".into(),
                host: "h2".into(),
                port: 22,
                user: "u".into(),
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
                auth: AuthMethod::Key { path: "/k".into() },
            },
        ],
    };
    let s = toml::to_string_pretty(&cfg).unwrap();
    let back: Config = toml::from_str(&s).unwrap();
    assert_eq!(back.hosts, cfg.hosts);
    assert!(!s.contains("pinned = false"));
    assert!(s.contains(r#""L8080:db:5432","#) && s.contains(r#""D1080","#));
    assert!(!s.contains("forward_agent = false"));

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hosts.enc");
    let key = DataKey::generate().unwrap();
    cfg.save(&path, &key).unwrap();
    assert_eq!(Config::load(&path, &key).unwrap().hosts, cfg.hosts);
    assert!(Config::load(&path, &DataKey::generate().unwrap()).is_err());
    // It lists hosts and users, so only the owner may read it.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn old_files_without_group_or_pin_still_load() {
    let old =
        "[[host]]\nname = \"a\"\nhost = \"h\"\nuser = \"u\"\n\n[host.auth]\ntype = \"password\"\n";
    let cfg: Config = toml::from_str(old).unwrap();
    assert_eq!(cfg.hosts[0].group, None);
    assert!(!cfg.hosts[0].pinned);
    assert_eq!(cfg.hosts[0].port, 22);
    assert_eq!(cfg.hosts[0].jump, None);
    assert_eq!(cfg.hosts[0].startup, None);
    assert_eq!(cfg.hosts[0].protocol, Protocol::Ssh);
    assert_eq!(cfg.hosts[0].domain, None);
    // Nothing new is written for an SSH host either.
    let saved = toml::to_string_pretty(&cfg).unwrap();
    assert!(
        !saved.contains("protocol") && !saved.contains("domain"),
        "{saved}"
    );
}

fn rdp_host(user: &str, domain: Option<&str>) -> Host {
    Host {
        name: "desk".into(),
        host: "win.example".into(),
        port: 3389,
        user: user.into(),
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
        protocol: Protocol::Rdp,
        domain: domain.map(Into::into),
        auth: AuthMethod::Password,
    }
}

#[test]
fn an_rdp_host_roundtrips() {
    let cfg = Config {
        hosts: vec![rdp_host("Jane Doe", Some("CORP"))],
    };
    let saved = toml::to_string_pretty(&cfg).unwrap();
    assert!(saved.contains("protocol = \"rdp\""), "{saved}");
    assert!(saved.contains("domain = \"CORP\""), "{saved}");
    let back: Config = toml::from_str(&saved).unwrap();
    assert_eq!(back.hosts, cfg.hosts);
}

#[test]
fn rdp_hosts_validate_windows_names_and_only_rdp_fields() {
    for ok in [
        "Jane Doe",
        "jane@outlook.com",
        "CORP\\jane",
        "administrator",
    ] {
        assert!(rdp_host(ok, None).validate().is_ok(), "{ok}");
    }
    for bad in [" jane", "jane ", "ja\nne", &"x".repeat(257)] {
        assert!(rdp_host(bad, None).validate().is_err(), "{bad:?}");
    }
    assert!(
        rdp_host("jane", Some("corp.example.com"))
            .validate()
            .is_ok()
    );
    for bad in ["", "CO RP", "corp\\x", "corp/x"] {
        assert!(rdp_host("jane", Some(bad)).validate().is_err(), "{bad:?}");
    }
    let with = |f: fn(&mut Host)| {
        let mut h = rdp_host("jane", None);
        f(&mut h);
        h.validate()
    };
    assert!(with(|h| h.auth = AuthMethod::Agent).is_err());
    assert!(with(|h| h.forward_agent = true).is_err());
    assert!(with(|h| h.forward_x11 = true).is_err());
    assert!(with(|h| h.startup = Some("ls".into())).is_err());
    assert!(
        with(|h| h.forwards = wiz_core::config::Forward::parse_list("D1080").unwrap()).is_err()
    );
    assert!(with(|h| h.port = 0).is_err());
    // A domain on an SSH host means nothing there.
    assert!(
        with(|h| {
            h.protocol = Protocol::Ssh;
            h.user = "jane".into();
            h.domain = Some("CORP".into());
        })
        .is_err()
    );
}

#[test]
fn an_rdp_host_goes_through_ssh_jump_hosts_but_is_never_one() {
    let mut bastion = rdp_host("u", None);
    (bastion.name, bastion.host, bastion.port, bastion.protocol) =
        ("bastion".into(), "bastion".into(), 22, Protocol::Ssh);
    let mut desk = rdp_host("jane", None);
    desk.jump = Some(bastion.account());
    let mut cfg = Config {
        hosts: vec![bastion.clone(), desk.clone()],
    };
    assert_eq!(cfg.jump_chain(&desk).unwrap(), [bastion]);
    cfg.hosts[0].protocol = Protocol::Rdp;
    assert!(cfg.jump_chain(&desk).is_err());
}

#[test]
fn jump_chains() {
    let h = |name: &str, jump: Option<&str>| Host {
        name: name.into(),
        host: name.into(),
        port: 22,
        user: "u".into(),
        group: None,
        pinned: false,
        jump: jump.map(|j| format!("u@{j}:22")),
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
    };
    let mut cfg = Config {
        hosts: vec![
            h("bastion", None),
            h("inner", Some("bastion")),
            h("db", Some("inner")),
        ],
    };
    let names = |c: &Config, host: &Host| -> Vec<String> {
        c.jump_chain(host)
            .unwrap()
            .into_iter()
            .map(|h| h.name)
            .collect()
    };
    assert_eq!(names(&cfg, &cfg.hosts[2]), ["bastion", "inner"]);
    assert!(names(&cfg, &cfg.hosts[0]).is_empty());
    // Saved without its jump host, or in a circle: refused.
    assert!(cfg.jump_chain(&h("x", Some("gone"))).is_err());
    cfg.hosts[0].jump = Some("u@db:22".into());
    assert!(cfg.jump_chain(&cfg.hosts[2]).is_err());
    assert!(cfg.jump_chain(&h("self", Some("self"))).is_err());

    // The jump host moves: the hosts going through it follow.
    cfg.hosts[0].jump = None;
    cfg.retarget_jumps("u@inner:22", "u@inner.example:2222");
    assert_eq!(cfg.hosts[2].jump.as_deref(), Some("u@inner.example:2222"));
    assert_eq!(cfg.hosts[1].jump.as_deref(), Some("u@bastion:22"));

    let saved = toml::to_string_pretty(&cfg).unwrap();
    let back: Config = toml::from_str(&saved).unwrap();
    assert_eq!(back.hosts, cfg.hosts);
}

#[test]
fn validate() {
    let h = |host: &str, user: &str, port: u16| Host {
        name: "n".into(),
        host: host.into(),
        port,
        user: user.into(),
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
        auth: AuthMethod::Password,
    };
    for ok in [
        "example.com",
        "my-server.example.com.",
        "localhost",
        "10.0.0.5",
        "::1",
        "2001:db8::1",
        "host_1",
    ] {
        assert!(h(ok, "root", 22).validate().is_ok(), "{ok}");
    }
    for bad in [
        "",
        "root@example.com",
        "example.com:22",
        "ssh://example.com",
        "exa mple.com",
        "-bad.com",
        "a..b",
        "1.2.3",
        "999.1.1.1",
        "example.com/x",
    ] {
        assert!(h(bad, "root", 22).validate().is_err(), "{bad}");
    }
    assert!(h("example.com", "", 22).validate().is_err());
    assert!(h("example.com", "ro ot", 22).validate().is_err());
    assert!(h("example.com", "a@b", 22).validate().is_err());
    assert!(h("example.com", "-oProxyCommand=x", 22).validate().is_err());
    assert!(h("example.com", "root", 0).validate().is_err());
    assert!(h("example.com", "deploy-user.1", 65535).validate().is_ok());
    let startup = |cmd: &str| Host {
        startup: Some(cmd.into()),
        forward_agent: false,
        forward_x11: false,
        forwards: Vec::new(),
        ..h("example.com", "root", 22)
    };
    assert!(startup("cd /srv && tmux attach").validate().is_ok());
    assert!(startup("ls\nrm -rf /").validate().is_err());
    assert!(startup(&"x".repeat(1001)).validate().is_err());
}

#[test]
fn parse_targets() {
    let p = |s: &str| parse_target(s, "me");
    assert_eq!(
        p("example.com"),
        Ok(("me".into(), "example.com".into(), 22))
    );
    assert_eq!(p("root@h:2222"), Ok(("root".into(), "h".into(), 2222)));
    assert_eq!(p("ssh -p 2200 a@h"), Ok(("a".into(), "h".into(), 2200)));
    assert_eq!(p("ssh a@h -p2200"), Ok(("a".into(), "h".into(), 2200)));
    assert_eq!(p("u@[::1]:22"), Ok(("u".into(), "::1".into(), 22)));
    assert_eq!(
        p("u@2001:db8::1"),
        Ok(("u".into(), "2001:db8::1".into(), 22))
    );
    assert_eq!(p("ssh://u@h:23"), Ok(("u".into(), "h".into(), 23)));
    assert!(p("").is_err());
    assert!(p("h:99999").is_err());
    assert!(p("a@h b@h").is_err());
    assert!(p("-i key h").is_err());
    assert!(p("h:22 -p 23").is_err());
}

#[test]
fn snippets_roundtrip_and_validate() {
    use wiz_core::config::{Snippet, Snippets};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("snippets.enc");
    let key = DataKey::generate().unwrap();
    assert!(Snippets::load(&path, &key).unwrap().items.is_empty());
    assert!(path.exists());

    let s = Snippets {
        items: vec![Snippet {
            name: "Disk".into(),
            command: "df -h\ndu -sh *".into(),
        }],
    };
    s.save(&path, &key).unwrap();
    assert_eq!(Snippets::load(&path, &key).unwrap().items, s.items);
    let text = std::fs::read(&path).unwrap();
    assert!(!text.windows(4).any(|w| w == b"Disk"));

    let check = |name: &str, command: &str| {
        Snippet {
            name: name.into(),
            command: command.into(),
        }
        .validate()
    };
    assert!(check("Disk", "df -h\n\tdu").is_ok());
    assert!(check(" ", "ls").is_err());
    assert!(check("a\nb", "ls").is_err());
    assert!(check("Disk", "  ").is_err());
    // Ctrl+C and Escape would act as keystrokes in the shell, not text.
    assert!(check("Disk", "ls\x03").is_err());
    assert!(check("Disk", "ls\x1b[A").is_err());
}

#[test]
fn plaintext_hosts_are_encrypted_once_and_removed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hosts.enc");
    let legacy = dir.path().join("hosts.toml");
    let host = |name: &str| Host {
        name: name.into(),
        host: format!("{name}.example"),
        port: 22,
        user: "root".into(),
        protocol: Protocol::Ssh,
        domain: None,
        group: None,
        pinned: false,
        jump: None,
        os: None,
        logo: None,
        tags: vec![],
        startup: None,
        forward_agent: false,
        forward_x11: false,
        forwards: vec![],
        auth: AuthMethod::Password,
    };
    let write_legacy = |hosts: Vec<Host>| {
        std::fs::write(&legacy, toml::to_string(&Config { hosts }).unwrap()).unwrap();
    };
    write_legacy(vec![host("web")]);
    std::fs::write(dir.path().join("hosts.toml.bak"), "old").unwrap();

    // A key that can't open the file it would add to leaves everything as it was.
    let key = DataKey::generate().unwrap();
    Config { hosts: vec![] }.save(&path, &key).unwrap();
    assert!(Config::load(&path, &DataKey::generate().unwrap()).is_err());
    assert!(legacy.exists());

    let cfg = Config::load(&path, &key).unwrap();
    assert_eq!(cfg.hosts, vec![host("web")]);
    assert!(!legacy.exists() && !dir.path().join("hosts.toml.bak").exists());
    let sealed = std::fs::read(&path).unwrap();
    assert!(!sealed.windows(7).any(|w| w == b"example"));

    // An older Wiz added a host meanwhile: it joins the saved ones, nothing doubles.
    write_legacy(vec![host("web"), host("db")]);
    let cfg = Config::load(&path, &key).unwrap();
    assert_eq!(cfg.hosts, vec![host("web"), host("db")]);
    assert!(!legacy.exists());
}
