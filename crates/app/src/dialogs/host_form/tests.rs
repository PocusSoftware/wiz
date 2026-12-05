//! Tests for the host form: what the fields turn into when left empty.

use std::sync::{MutexGuard, PoisonError};

use gpui::TestAppContext;

use super::*;

fn unlocked() -> (MutexGuard<'static, ()>, tempfile::TempDir) {
    let guard = crate::testing::GLOBALS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    // SAFETY: tests touching the environment hold GLOBALS, nothing else reads it meanwhile.
    unsafe { std::env::set_var("WIZ_CONFIG_DIR", dir.path()) };
    secrets::unlock("masterpass1").unwrap();
    (guard, dir)
}

#[gpui::test]
fn only_the_host_is_required(cx: &mut TestAppContext) {
    let _g = unlocked();
    let form = cx.new(|cx| HostForm::new(Start::New, Vec::new(), Vec::new(), cx));
    let err = form.update(cx, |f, cx| f.try_save(cx).err());
    assert_eq!(err.as_deref(), Some("Host is required."));

    form.update(cx, |f, cx| {
        f.mode = Mode::Agent;
        f.host.update(cx, |t, _| t.set_value("example.com"))
    });
    let host = form.update(cx, HostForm::try_save).unwrap();
    assert_eq!(host.user, "root");
    assert_eq!(host.port, 22);
    assert_eq!(host.name, "root@example.com");
    assert_eq!(host.startup, None);
}

#[gpui::test]
fn os_logo_kept_only_for_the_same_address(cx: &mut TestAppContext) {
    let _g = unlocked();
    let old = Host {
        name: "web".into(),
        host: "example.com".into(),
        port: 22,
        user: "root".into(),
        group: None,
        pinned: false,
        jump: None,
        os: Some("ubuntu".into()),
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
    let form = cx.new(|cx| HostForm::new(Start::Edit(0, old), Vec::new(), Vec::new(), cx));
    let kept = form.update(cx, HostForm::try_save).unwrap();
    assert_eq!(kept.os.as_deref(), Some("ubuntu"));

    form.update(cx, |f, cx| {
        f.host.update(cx, |t, _| t.set_value("other.example.com"))
    });
    let moved = form.update(cx, HostForm::try_save).unwrap();
    assert_eq!(moved.os, None);
}

#[gpui::test]
fn editing_an_rdp_host_keeps_it_one(cx: &mut TestAppContext) {
    let _g = unlocked();
    let old = Host {
        name: "desk".into(),
        host: "win.example".into(),
        port: 3389,
        user: "Jane Doe".into(),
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
        domain: Some("CORP".into()),
        auth: AuthMethod::Password,
    };
    let form = cx.new(|cx| HostForm::new(Start::Edit(0, old), Vec::new(), Vec::new(), cx));
    form.update(cx, |f, cx| {
        f.password.update(cx, |t, _| t.set_value("hunter2"))
    });
    let saved = form.update(cx, HostForm::try_save).unwrap();
    assert_eq!(saved.protocol, Protocol::Rdp);
    assert_eq!(saved.domain.as_deref(), Some("CORP"));
}

#[gpui::test]
fn a_new_rdp_host_drops_what_only_ssh_has(cx: &mut TestAppContext) {
    let _g = unlocked();
    let form = cx.new(|cx| HostForm::new(Start::New, Vec::new(), Vec::new(), cx));
    let port = |form: &Entity<HostForm>, cx: &mut TestAppContext| {
        form.read_with(cx, |f, cx| f.port.read(cx).value().to_string())
    };
    form.update(cx, |f, cx| {
        f.set_protocol(Protocol::Rdp, cx);
        f.host.update(cx, |t, _| t.set_value("win.example"));
        // Left over from the SSH side of the form.
        f.mode = Mode::Agent;
        f.forward_agent = true;
        f.startup.update(cx, |t, _| t.set_value("tmux"));
        f.password.update(cx, |t, _| t.set_value("hunter2"));
    });
    assert_eq!(port(&form, cx), "3389");
    // Windows has no root to fall back on.
    assert!(form.update(cx, HostForm::try_save).is_err());
    form.update(cx, |f, cx| {
        f.user.update(cx, |t, _| t.set_value("Jane Doe"));
        f.domain.update(cx, |t, _| t.set_value("CORP"));
    });
    let saved = form.update(cx, HostForm::try_save).unwrap();
    assert_eq!(saved.protocol, Protocol::Rdp);
    assert_eq!(saved.port, 3389);
    assert_eq!(saved.domain.as_deref(), Some("CORP"));
    assert_eq!(saved.auth, AuthMethod::Password);
    assert!(saved.startup.is_none() && !saved.forward_agent);
    assert_eq!(
        secrets::get(Kind::Password, &saved.account())
            .unwrap()
            .map(|s| s.reveal().to_string()),
        Some("hunter2".into())
    );

    // Back to SSH the default port follows, a port typed by hand stays.
    form.update(cx, |f, cx| f.set_protocol(Protocol::Ssh, cx));
    assert_eq!(port(&form, cx), "22");
    form.update(cx, |f, cx| {
        f.port.update(cx, |t, _| t.set_value("2200"));
        f.set_protocol(Protocol::Rdp, cx);
    });
    assert_eq!(port(&form, cx), "2200");
}

#[gpui::test]
fn picked_logo_is_saved_and_unknown_ones_dropped(cx: &mut TestAppContext) {
    let _g = unlocked();
    let old = Host {
        name: "web".into(),
        host: "example.com".into(),
        port: 22,
        user: "root".into(),
        group: None,
        pinned: false,
        jump: None,
        os: None,
        logo: Some("not-a-logo".into()),
        tags: Vec::new(),
        startup: None,
        forward_agent: false,
        forward_x11: false,
        forwards: Vec::new(),
        protocol: Protocol::Ssh,
        domain: None,
        auth: AuthMethod::Agent,
    };
    let form = cx.new(|cx| HostForm::new(Start::Edit(0, old), Vec::new(), Vec::new(), cx));
    assert_eq!(form.update(cx, HostForm::try_save).unwrap().logo, None);
    form.update(cx, |f, _| f.logo = Some("debian"));
    let saved = form.update(cx, HostForm::try_save).unwrap();
    assert_eq!(saved.logo.as_deref(), Some("debian"));
}

#[gpui::test]
fn enter_in_logo_search_picks_the_first_match(cx: &mut TestAppContext) {
    let form = cx.new(|cx| HostForm::new(Start::New, Vec::new(), Vec::new(), cx));
    form.update(cx, |f, cx| {
        assert_eq!(f.first_logo(cx), Some(None));
        f.logo_search.update(cx, |t, _| t.set_value("rhel"));
        assert_eq!(f.first_logo(cx), Some(Some("redhat")));
        f.logo_search.update(cx, |t, _| t.set_value("zzz"));
        assert_eq!(f.first_logo(cx), None);
    });
}

#[gpui::test]
fn tags_are_split_trimmed_and_deduplicated(cx: &mut TestAppContext) {
    let _g = unlocked();
    let form = cx.new(|cx| HostForm::new(Start::New, Vec::new(), Vec::new(), cx));
    form.update(cx, |f, cx| {
        f.mode = Mode::Agent;
        f.host.update(cx, |t, _| t.set_value("example.com"));
        f.tags.update(cx, |t, _| t.set_value(" db, Web ,,web, eu "));
    });
    let saved = form.update(cx, HostForm::try_save).unwrap();
    assert_eq!(saved.tags, ["db", "Web", "eu"]);
}

#[test]
fn existing_folders_are_listed_once() {
    let names = vec!["prod".into(), "Lab".into(), "Prod".into(), "lab".into()];
    assert_eq!(folder::folder_names(names), vec!["Lab", "prod"]);
}

#[gpui::test]
fn picked_folder_is_saved(cx: &mut TestAppContext) {
    let _g = unlocked();
    let form = cx.new(|cx| HostForm::new(Start::New, Vec::new(), vec!["Prod".into()], cx));
    form.update(cx, |f, cx| {
        f.mode = Mode::Agent;
        f.host.update(cx, |t, _| t.set_value("example.com"));
        f.folders_open = true;
        f.close_folders(Some("Prod"), cx);
        assert!(!f.folders_open);
    });
    let host = form.update(cx, HostForm::try_save).unwrap();
    assert_eq!(host.group.as_deref(), Some("Prod"));
    // A typed name joins the folder that differs only in case.
    form.update(cx, |f, cx| f.group.update(cx, |t, _| t.set_value("prod")));
    let host = form.update(cx, HostForm::try_save).unwrap();
    assert_eq!(host.group.as_deref(), Some("Prod"));
}

#[gpui::test]
fn copy_starts_as_a_new_host_with_the_same_settings(cx: &mut TestAppContext) {
    let _g = unlocked();
    let src = Host {
        name: "web".into(),
        host: "example.com".into(),
        port: 2222,
        user: "deploy".into(),
        group: Some("Prod".into()),
        pinned: true,
        jump: None,
        os: Some("ubuntu".into()),
        logo: Some("debian".into()),
        tags: vec!["eu".into()],
        startup: Some("tmux attach".into()),
        forward_agent: false,
        forward_x11: false,
        forwards: Vec::new(),
        protocol: Protocol::Ssh,
        domain: None,
        auth: AuthMethod::Agent,
    };
    let form = cx.new(|cx| {
        HostForm::new(
            Start::Copy(src.clone()),
            vec![src.clone()],
            vec!["Prod".into()],
            cx,
        )
    });
    let err = form.update(cx, |f, cx| f.try_save(cx).err());
    assert_eq!(
        err.as_deref(),
        Some("Another saved host already uses this user, host and port.")
    );
    form.update(cx, |f, cx| {
        f.host.update(cx, |t, _| t.set_value("other.example.com"))
    });
    let copy = form.update(cx, HostForm::try_save).unwrap();
    assert_eq!(form.read_with(cx, |f, _| f.index), None);
    assert_eq!(copy.name, "web copy");
    assert_eq!(copy.port, 2222);
    assert_eq!(copy.user, "deploy");
    assert_eq!(copy.group.as_deref(), Some("Prod"));
    assert_eq!(copy.tags, ["eu"]);
    assert_eq!(copy.startup.as_deref(), Some("tmux attach"));
    assert_eq!(copy.logo.as_deref(), Some("debian"));
    assert_eq!(copy.auth, AuthMethod::Agent);
    assert!(!copy.pinned);
    assert_eq!(copy.os, None);
}

#[gpui::test]
fn forwards_and_the_agent_are_saved(cx: &mut TestAppContext) {
    let _g = unlocked();
    let form = cx.new(|cx| HostForm::new(Start::New, Vec::new(), Vec::new(), cx));
    form.update(cx, |f, cx| {
        f.mode = Mode::Agent;
        f.host.update(cx, |t, _| t.set_value("example.com"));
        f.forwards
            .update(cx, |t, _| t.set_value("L8080:db:5432, nonsense"));
    });
    let err = form.update(cx, |f, cx| f.try_save(cx).err()).unwrap();
    assert!(err.starts_with("Port forwards look like"), "{err}");
    assert!(!err.contains("nonsense"));

    form.update(cx, |f, cx| {
        f.forward_agent = true;
        f.forward_x11 = true;
        f.forwards
            .update(cx, |t, _| t.set_value("l8080:db:5432,  D1080 "));
    });
    let host = form.update(cx, HostForm::try_save).unwrap();
    assert!(host.forward_agent && host.forward_x11);
    let list: Vec<String> = host.forwards.iter().map(ToString::to_string).collect();
    assert_eq!(list, ["L8080:db:5432", "D1080"]);

    let again = cx.new(|cx| HostForm::new(Start::Edit(0, host), Vec::new(), Vec::new(), cx));
    again.update(cx, |f, cx| {
        assert!(f.forward_agent && f.forward_x11);
        assert_eq!(f.forwards.read(cx).value(), "L8080:db:5432, D1080");
    });
}

const ED25519_KEY: &str = "\
-----BEGIN OPENSSH PRIVATE KEY-----
b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW
QyNTUxOQAAACAICuAukXDcSIu4LQYY51TjGCDme5C6zXYrbh1h7wyN0AAAAIiRqHYikah2
IgAAAAtzc2gtZWQyNTUxOQAAACAICuAukXDcSIu4LQYY51TjGCDme5C6zXYrbh1h7wyN0A
AAAEBhYqPjMqqsvX5P9nP3h7O/YRL3O4P4nBT+aXbUKhbO7AgK4C6RcNxIi7gtBhjnVOMY
IOZ7kLrNdituHWHvDI3QAAAAAAECAwQF
-----END OPENSSH PRIVATE KEY-----
";

const P384_KEY: &str = "\
-----BEGIN OPENSSH PRIVATE KEY-----
b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAiAAAABNlY2RzYS
1zaGEyLW5pc3RwMzg0AAAACG5pc3RwMzg0AAAAYQSu325OFUmSItVxf4SD5g7uh5oROeAe
V1RncgKfc9dZ4o0lY0+OOUCQEpNc0VKdTsl4T4lTdNbKpMKY2HGptOr4n3NYA5glTBX5V4
nheYcHQtdYfU7XWVg4522x+i55sDMAAADQwVPIBsFTyAYAAAATZWNkc2Etc2hhMi1uaXN0
cDM4NAAAAAhuaXN0cDM4NAAAAGEErt9uThVJkiLVcX+Eg+YO7oeaETngHldUZ3ICn3PXWe
KNJWNPjjlAkBKTXNFSnU7JeE+JU3TWyqTCmNhxqbTq+J9zWAOYJUwV+VeJ4XmHB0LXWH1O
11lYOOdtsfouebAzAAAAMQDAUffEGj2Y0yHSbtD/v5Bat/MEd/HDcnkkB6UTl0r/sn88f1
73vFzCsYQWlTe2KloAAAAAAQIDBAUGBw==
-----END OPENSSH PRIVATE KEY-----
";

#[gpui::test]
fn an_ed25519_key_is_noticed(cx: &mut TestAppContext) {
    let (_g, dir) = unlocked();
    let form = cx.new(|cx| HostForm::new(Start::New, Vec::new(), Vec::new(), cx));
    let pick = |name: &str, key: &str, cx: &mut TestAppContext| {
        let path = dir.path().join(name);
        std::fs::write(&path, key).unwrap();
        let path = path.to_string_lossy().to_string();
        form.update(cx, |f, cx| {
            f.key_path.update(cx, |t, _| t.set_value(&path));
            f.check_key(cx);
        });
        cx.run_until_parked();
        form.read_with(cx, |f, _| f.ed25519_key)
    };
    assert!(pick("id_ed25519", ED25519_KEY, cx));
    assert!(!pick("id_ecdsa", P384_KEY, cx));
    assert!(!pick("not_a_key", "hello", cx));
}
