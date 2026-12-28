use super::*;

fn saved(user: &str, address: &str, port: u16) -> Host {
    Host::new("saved", address, port, user, AuthMethod::Agent)
}

fn new_hosts(c: &[Candidate]) -> Vec<&Host> {
    c.iter()
        .filter(|c| c.state == State::New)
        .map(|c| &c.host)
        .collect()
}

const SSH_CONFIG: &str = r#"
Port 2200

Host web web-alias
    HostName web.example.com
    IdentityFile ~/.ssh/id_web

Host db
    HostName=10.0.0.5
    User = postgres
    Port 22
    ProxyJump web

Host *.internal !skip.internal
    User internal

Host build.internal
    Port 2022

Host "quoted"
    HostName %h.example.org

Match host foo
    User matched

Host *
    User fallback
    IdentityFile ~/.ssh/id_default
"#;

#[test]
fn ssh_config_resolves_like_ssh() {
    let c = parse(Source::SshConfig, SSH_CONFIG, "me", &[]).expect("parses");
    let names: Vec<&str> = c.iter().map(|c| c.host.name.as_str()).collect();
    assert_eq!(
        names,
        ["web", "web-alias", "db", "build.internal", "quoted"]
    );
    let web = &c[0].host;
    assert_eq!(
        (web.host.as_str(), web.port, web.user.as_str()),
        ("web.example.com", 2200, "fallback")
    );
    let home = std::env::home_dir().expect("home");
    assert_eq!(
        web.auth,
        AuthMethod::Key {
            path: home.join(".ssh/id_web")
        }
    );
    let db = &c[2].host;
    assert_eq!(
        (db.host.as_str(), db.port, db.user.as_str()),
        ("10.0.0.5", 2200, "postgres")
    );
    assert_eq!(db.jump.as_deref(), Some("fallback@web.example.com:2200"));
    let build = &c[3].host;
    assert_eq!(
        (build.host.as_str(), build.user.as_str()),
        ("build.internal", "internal")
    );
    assert_eq!(c[4].host.host, "quoted.example.org");
}

#[test]
fn ssh_config_without_user_uses_local_user_and_agent() {
    let c = parse(
        Source::SshConfig,
        "Host box\n  HostName box.lan\n",
        "me",
        &[],
    )
    .expect("parses");
    assert_eq!(c[0].host.user, "me");
    assert_eq!(c[0].host.port, 22);
    assert_eq!(c[0].host.auth, AuthMethod::Agent);
    assert_eq!(c[0].state, State::New);
}

#[test]
fn jump_to_an_unknown_host_is_dropped() {
    let text = "Host a\n HostName a.lan\n ProxyJump nobody@else.lan\nHost b\n HostName b.lan\n ProxyJump me@gw.lan:2222\n";
    let existing = [saved("me", "gw.lan", 2222)];
    let c = parse(Source::SshConfig, text, "me", &existing).expect("parses");
    assert_eq!(c[0].host.jump, None);
    assert_eq!(c[1].host.jump.as_deref(), Some("me@gw.lan:2222"));
}

#[test]
fn duplicates_and_invalid_hosts_are_marked() {
    let text = "Host one\n HostName dup.lan\nHost two\n HostName dup.lan\nHost three\n HostName saved.lan\nHost bad\n HostName bad host\nHost -o\n HostName x.lan\n User -oProxyCommand=evil\n";
    let existing = [saved("me", "saved.lan", 22)];
    let c = parse(Source::SshConfig, text, "me", &existing).expect("parses");
    let states: Vec<&State> = c.iter().map(|c| &c.state).collect();
    assert_eq!(states[0], &State::New);
    assert_eq!(states[1], &State::Duplicate);
    assert_eq!(states[2], &State::Duplicate);
    assert!(matches!(states[3], State::Invalid(_)));
    assert!(matches!(states[4], State::Invalid(_)));
}

#[test]
fn invalid_reasons_never_repeat_values() {
    let text = "Host secretname\n HostName not/valid\n Port 99999\n";
    let c = parse(Source::SshConfig, text, "me", &[]).expect("parses");
    let State::Invalid(why) = &c[0].state else {
        panic!("expected invalid");
    };
    assert!(!why.contains("not/valid") && !why.contains("99999"));
}

const MOBAXTERM: &str = "[Bookmarks]\r\nSubRep=\r\nImgNum=42\r\nRoot box=#109#0%192.168.1.10%2222%root%%-1%-1%%%%%0%0%0%%%-1%0%0%0%%1080%%0%0%1#MobaFont%10%0#0# #-1\r\nRdp box=#91#4%10.0.0.9%3389%admin%0%-1#MobaFont#0# #-1\r\n[Bookmarks_1]\r\nSubRep=Work\\Prod\r\nImgNum=41\r\nApp=#109#0%app.prod%22%%%-1%-1%%gw.prod%22%deploy%0%0%0%_CurrentDrive_:\\keys\\app.ppk%%-1%0%0%0%%1080%%0%0%1#MobaFont#0# #-1\r\nGw=#109#0%gw.prod%22%deploy%%-1%-1%%%%%0%0%0%%%-1%0%0%0%%1080%%0%0%1#MobaFont#0# #-1\r\n[Passwords]\r\nroot@192.168.1.10=_encrypted_\r\n";

#[test]
fn mobaxterm_sessions() {
    let path = Path::new("export.mxtsessions");
    assert_eq!(Source::detect(path, MOBAXTERM), Some(Source::MobaXterm));
    let c = parse(Source::MobaXterm, MOBAXTERM, "me", &[]).expect("parses");
    let names: Vec<&str> = c.iter().map(|c| c.host.name.as_str()).collect();
    assert_eq!(names, ["Root box", "App", "Gw"]);
    let root = &c[0].host;
    assert_eq!(
        (
            root.host.as_str(),
            root.port,
            root.user.as_str(),
            root.group.as_deref()
        ),
        ("192.168.1.10", 2222, "root", None)
    );
    assert_eq!(root.auth, AuthMethod::Password);
    let app = &c[1].host;
    assert_eq!(app.user, "me");
    assert_eq!(app.group.as_deref(), Some("Work/Prod"));
    assert_eq!(
        app.auth,
        AuthMethod::Key {
            path: "C:\\keys\\app.ppk".into()
        }
    );
    assert_eq!(app.jump.as_deref(), Some("deploy@gw.prod:22"));
    assert!(c.iter().all(|c| c.secret.is_none()));
}

#[test]
fn putty_registry_export() {
    let reg = "Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\Default%20Settings]\r\n\"HostName\"=\"\"\r\n\r\n[HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\My%20Server]\r\n\"HostName\"=\"admin@srv.example.com\"\r\n\"PortNumber\"=dword:00000016\r\n\"Protocol\"=\"ssh\"\r\n\"PublicKeyFile\"=\"C:\\\\keys\\\\a.ppk\"\r\n\r\n[HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\Lab]\r\n\"HostName\"=\"10.1.1.1\"\r\n\"PortNumber\"=dword:000008ae\r\n\"UserName\"=\"pi\"\r\n\r\n[HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\Old]\r\n\"HostName\"=\"old.lan\"\r\n\"Protocol\"=\"telnet\"\r\n";
    let mut bytes = vec![0xff, 0xfe];
    bytes.extend(reg.encode_utf16().flat_map(u16::to_le_bytes));
    let text = decode(&bytes);
    assert_eq!(
        Source::detect(Path::new("putty.reg"), &text),
        Some(Source::Putty)
    );
    let c = parse(Source::Putty, &text, "me", &[]).expect("parses");
    assert_eq!(c.len(), 2);
    let srv = &c[0].host;
    assert_eq!(
        (
            srv.name.as_str(),
            srv.host.as_str(),
            srv.port,
            srv.user.as_str()
        ),
        ("My Server", "srv.example.com", 22, "admin")
    );
    assert_eq!(
        srv.auth,
        AuthMethod::Key {
            path: "C:\\keys\\a.ppk".into()
        }
    );
    let lab = &c[1].host;
    assert_eq!((lab.port, lab.user.as_str()), (2222, "pi"));
    assert_eq!(lab.auth, AuthMethod::Password);
}

#[test]
fn csv_with_passwords() {
    let text = "Label,Hostname/IP,Port,Username,Password,Key,Folder\r\nweb,web.lan,,deploy,\"p,a\"\"ss\",,Prod\r\nkeyed,k.lan,2222,,phrase,~/.ssh/id_k,\r\nopen,o.lan,22,root,,,\r\n";
    let c = parse(Source::Csv, text, "me", &[]).expect("parses");
    assert_eq!(new_hosts(&c).len(), 3);
    let (kind, secret) = c[0].secret.as_ref().expect("password");
    assert!(matches!(kind, Kind::Password));
    assert_eq!(secret.reveal().as_str(), "p,a\"ss");
    assert_eq!(c[0].host.auth, AuthMethod::Password);
    assert_eq!(c[0].host.group.as_deref(), Some("Prod"));
    assert_eq!(c[0].host.port, 22);
    let (kind, _) = c[1].secret.as_ref().expect("passphrase");
    assert!(matches!(kind, Kind::KeyPassphrase));
    assert_eq!((c[1].host.user.as_str(), c[1].host.port), ("me", 2222));
    assert!(c[2].secret.is_none());
}

#[test]
fn csv_without_host_column_is_an_error() {
    assert!(parse(Source::Csv, "name,user\na,b\n", "me", &[]).is_err());
}

#[test]
fn unknown_files_are_not_detected() {
    assert_eq!(Source::detect(Path::new("notes.txt"), "hello"), None);
    assert_eq!(
        Source::detect(Path::new("config"), "Host x\n"),
        Some(Source::SshConfig)
    );
}

#[test]
fn add_drops_jumps_to_hosts_left_out() {
    let mut hosts = vec![saved("me", "old.lan", 22)];
    let mut a = Host::new("a", "a.lan", 22, "me", AuthMethod::Agent);
    a.jump = Some("me@gw.lan:22".into());
    let mut b = Host::new("b", "b.lan", 22, "me", AuthMethod::Agent);
    b.jump = Some("me@old.lan:22".into());
    add(&mut hosts, vec![a, b]);
    assert_eq!(hosts.len(), 3);
    assert_eq!(hosts[1].jump, None);
    assert_eq!(hosts[2].jump.as_deref(), Some("me@old.lan:22"));
}

#[test]
fn ssh_config_forwards_come_along() {
    let text = "Host box\n ForwardAgent yes\n ForwardX11 yes\n LocalForward 8080 localhost:80\n LocalForward 127.0.0.1:5432 db:5432\n LocalForward 0.0.0.0:9 x:9\n RemoteForward 9000 localhost:3000\n DynamicForward 1080\n DynamicForward 8080\nHost plain\n";
    let c = parse(Source::SshConfig, text, "me", &[]).expect("parses");
    assert!(c[0].host.forward_agent && c[0].host.forward_x11);
    let forwards: Vec<String> = c[0].host.forwards.iter().map(ToString::to_string).collect();
    // A forward open to the network and one on a taken port are left out.
    assert_eq!(
        forwards,
        [
            "L8080:localhost:80",
            "L5432:db:5432",
            "R9000:localhost:3000",
            "D1080"
        ]
    );
    assert!(!c[1].host.forward_agent && !c[1].host.forward_x11);
    assert!(c[1].host.forwards.is_empty());
}
