//! Needs `docker compose up -d` in /docker and `docker/gen-keys.sh`.
//! Run with: WIZ_DOCKER_TESTS=1 cargo test -p wiz-core --test integration

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use wiz_core::config::{AuthMethod, Forward, Host, Protocol};
use wiz_core::docker;
use wiz_core::hostkey::{HostKeyVerifier, RejectUnknown, TrustPrompt};
use wiz_core::secrets::Secret;
#[cfg(target_os = "macos")]
use wiz_core::secrets::{Kind, keychain};
use wiz_core::session::{Connection, Credentials, Options, Shell, ShellEvent, ShellInput, Sig};
use wiz_core::{Error, terminal::Terminal};

macro_rules! gate {
    () => {
        if std::env::var("WIZ_DOCKER_TESTS").is_err() {
            eprintln!("skipped (set WIZ_DOCKER_TESTS=1)");
            return;
        }
    };
}

struct TrustAll;
impl TrustPrompt for TrustAll {
    fn trust_new_host(&self, _: &str, _: u16, _: &str) -> bool {
        true
    }
}

fn keys() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docker/keys")
}

fn host(port: u16, auth: AuthMethod) -> Host {
    Host {
        name: "t".into(),
        host: "127.0.0.1".into(),
        port,
        user: "tester".into(),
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
        auth,
    }
}

/// One key for the whole file, so verifiers made apart read each other's host keys.
fn names() -> wiz_core::secrets::DataKey {
    static NAMES: std::sync::OnceLock<wiz_core::secrets::DataKey> = std::sync::OnceLock::new();
    NAMES
        .get_or_init(|| wiz_core::secrets::DataKey::generate().unwrap())
        .clone()
}

fn verifier(dir: &tempfile::TempDir, prompt: Arc<dyn TrustPrompt>) -> HostKeyVerifier {
    HostKeyVerifier {
        known_hosts: dir.path().join("host_keys"),
        prompt,
        names: names(),
    }
}

async fn read_until(shell: &mut Shell, term: &mut Terminal, needle: &str) -> String {
    let fut = async {
        let mut raw = String::new();
        while let Some(ev) = shell.events.recv().await {
            match ev {
                ShellEvent::Data(d) => {
                    raw.push_str(&String::from_utf8_lossy(&d));
                    let reply = term.advance(&d);
                    if !reply.is_empty() {
                        shell.send(reply).await;
                    }
                    if raw.contains(needle) {
                        break;
                    }
                }
                ShellEvent::Exit(_) => break,
            }
        }
        raw
    };
    tokio::time::timeout(Duration::from_secs(15), fut)
        .await
        .unwrap_or_else(|_| panic!("timeout waiting for {needle:?}"))
}

#[tokio::test]
async fn password_auth_ok_and_wrong() {
    gate!();
    let d = tempfile::tempdir().unwrap();
    let h = host(2222, AuthMethod::Password);
    let c = Connection::connect(
        &h,
        &Credentials::Password(Secret::new("hunter2").unwrap()),
        verifier(&d, Arc::new(TrustAll)),
    )
    .await
    .unwrap();
    let out = c.exec("whoami").await.unwrap();
    assert_eq!(out.stdout_str().trim(), "tester");

    let bad = Connection::connect(
        &h,
        &Credentials::Password(Secret::new("nope").unwrap()),
        verifier(&d, Arc::new(TrustAll)),
    )
    .await;
    assert!(matches!(bad, Err(Error::AuthFailed)), "{:?}", bad.err());
}

#[tokio::test]
async fn files_on_a_server_with_ftp_instead_of_sftp() {
    gate!();
    let d = tempfile::tempdir().unwrap();
    let c = Connection::connect(
        &host(2224, AuthMethod::Password),
        &Credentials::Password(Secret::new("hunter2").unwrap()),
        verifier(&d, Arc::new(TrustAll)),
    )
    .await
    .unwrap();
    let Err(e) = c.open_sftp().await else {
        panic!("the FTP server opened SFTP");
    };
    assert!(matches!(e, Error::NoSftp { ftp: true }), "{e}");
    assert!(e.to_string().contains("FTP on port 21"), "{e}");
}

#[tokio::test]
async fn key_auth_ed25519_and_encrypted_rsa() {
    gate!();
    let d = tempfile::tempdir().unwrap();
    let h = host(2223, AuthMethod::Password);
    let v = verifier(&d, Arc::new(TrustAll));

    let ed = Credentials::Key {
        path: keys().join("ed25519"),
        passphrase: None,
    };
    let c = Connection::connect(&h, &ed, v.clone()).await.unwrap();
    assert_eq!(
        c.exec("whoami").await.unwrap().stdout_str().trim(),
        "tester"
    );

    let rsa = Credentials::Key {
        path: keys().join("rsa_enc"),
        passphrase: Some(Secret::new("testpass").unwrap()),
    };
    let c = Connection::connect(&h, &rsa, v.clone()).await.unwrap();
    assert_eq!(c.exec("echo ok").await.unwrap().stdout_str().trim(), "ok");

    let no_pass = Credentials::Key {
        path: keys().join("rsa_enc"),
        passphrase: None,
    };
    let r = Connection::connect(&h, &no_pass, v.clone()).await;
    assert!(matches!(r, Err(Error::PassphraseRequired)), "{:?}", r.err());

    // Password must not work on the key-only server.
    let r = Connection::connect(
        &h,
        &Credentials::Password(Secret::new("hunter2").unwrap()),
        v,
    )
    .await;
    assert!(matches!(r, Err(Error::AuthFailed)));
}

#[tokio::test]
async fn proven_host_keys_are_remembered() {
    gate!();
    let d = tempfile::tempdir().unwrap();
    let v = verifier(&d, Arc::new(TrustAll));
    let _c = Connection::connect(
        &host(2222, AuthMethod::Password),
        &Credentials::Password(Secret::new("hunter2").unwrap()),
        v.clone(),
    )
    .await
    .unwrap();
    // After login OpenSSH announces its other host keys; once proven they are remembered,
    // one line per algorithm, next to the key the connection was checked with.
    let algorithms = || {
        let text = std::fs::read_to_string(&v.known_hosts).unwrap_or_default();
        let mut a: Vec<String> = text
            .lines()
            .filter_map(|l| l.split(' ').nth(1).map(String::from))
            .collect();
        a.sort();
        a.dedup();
        a
    };
    for _ in 0..50 {
        if algorithms().len() > 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let found = algorithms();
    assert!(found.len() > 1, "{found:?}");
    let text = std::fs::read_to_string(&v.known_hosts).unwrap();
    let keys = text.lines().filter(|l| !l.is_empty()).count();
    assert_eq!(keys, found.len(), "one key per algorithm: {text}");
}

#[tokio::test]
async fn jump_host_and_ping() {
    gate!();
    let d = tempfile::tempdir().unwrap();
    let v = verifier(&d, Arc::new(TrustAll));
    let jump = Connection::connect(
        &host(2222, AuthMethod::Password),
        &Credentials::Password(Secret::new("hunter2").unwrap()),
        v.clone(),
    )
    .await
    .unwrap();
    let rtt = jump.ping().await.unwrap();
    assert!(
        rtt > Duration::ZERO && rtt < Duration::from_secs(5),
        "{rtt:?}"
    );
    let jump = Arc::new(jump);
    // The key server by its name inside the compose network: only the jump host knows it.
    let target = Host {
        host: "ssh-key".into(),
        port: 22,
        ..host(22, AuthMethod::Password)
    };
    let creds = Credentials::Key {
        path: keys().join("ed25519"),
        passphrase: None,
    };
    let options = Options {
        via: Some(jump.clone()),
        ..Default::default()
    };
    let c = Connection::connect_with(&target, &creds, v, options)
        .await
        .unwrap();
    assert_eq!(
        c.exec("whoami").await.unwrap().stdout_str().trim(),
        "tester"
    );
    assert!(c.ping().await.is_some());
    c.disconnect().await.unwrap();
    for _ in 0..50 {
        if c.is_closed() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(c.ping().await, None);
}

#[tokio::test]
async fn host_key_policy() {
    gate!();
    let d = tempfile::tempdir().unwrap();
    let h = host(2222, AuthMethod::Password);
    let creds = Credentials::Password(Secret::new("hunter2").unwrap());

    // Unknown + reject.
    let r = Connection::connect(&h, &creds, verifier(&d, Arc::new(RejectUnknown))).await;
    assert!(
        matches!(r, Err(Error::HostKeyRejected { .. })),
        "{:?}",
        r.err()
    );

    // Unknown + trust, then remembered (RejectUnknown now succeeds).
    Connection::connect(&h, &creds, verifier(&d, Arc::new(TrustAll)))
        .await
        .unwrap();
    Connection::connect(&h, &creds, verifier(&d, Arc::new(RejectUnknown)))
        .await
        .unwrap();

    // Changed key: plant a different ed25519 key for this host:port.
    let d2 = tempfile::tempdir().unwrap();
    let pubkey = std::fs::read_to_string(keys().join("ed25519.pub")).unwrap();
    let mut parts = pubkey.split_whitespace();
    let line = format!(
        "[127.0.0.1]:2222 {} {}\n",
        parts.next().unwrap(),
        parts.next().unwrap()
    );
    std::fs::write(d2.path().join("known_hosts"), line).unwrap();
    let r = Connection::connect(&h, &creds, verifier(&d2, Arc::new(TrustAll))).await;
    assert!(
        matches!(r, Err(Error::HostKeyChanged { .. })),
        "{:?}",
        r.err()
    );
}

#[tokio::test]
async fn sudo_password_prompt_in_pty() {
    gate!();
    let d = tempfile::tempdir().unwrap();
    let h = host(2222, AuthMethod::Password);
    let c = Connection::connect(
        &h,
        &Credentials::Password(Secret::new("hunter2").unwrap()),
        verifier(&d, Arc::new(TrustAll)),
    )
    .await
    .unwrap();
    let mut sh = c.open_shell(100, 30, None).await.unwrap();
    let mut term = Terminal::new(100, 30);
    read_until(&mut sh, &mut term, "$").await;

    sh.send("sudo -k; sudo whoami; echo DONE_$?\n").await;
    read_until(&mut sh, &mut term, "password for tester").await;
    // Password typed raw; remote PTY has echo off.
    sh.send("hunter2\n").await;
    let rest = read_until(&mut sh, &mut term, "DONE_0").await;
    assert!(!rest.contains("hunter2"), "password was echoed: {rest:?}");
    assert!(term.screen_text().contains("root"));

    sh.resize(60, 20).await;
    term.resize(60, 20);
    sh.send("stty size\n").await;
    let out = read_until(&mut sh, &mut term, "20 60").await;
    assert!(out.contains("20 60"));
}

#[tokio::test]
async fn remote_docker_list_and_exec_shell() {
    gate!();
    let d = tempfile::tempdir().unwrap();
    let h = host(2223, AuthMethod::Password);
    let creds = Credentials::Key {
        path: keys().join("ed25519"),
        passphrase: None,
    };
    let c = Arc::new(
        Connection::connect(&h, &creds, verifier(&d, Arc::new(TrustAll)))
            .await
            .unwrap(),
    );
    let list = docker::Backend::Remote(c.clone()).list().await.unwrap();
    let pw = list
        .iter()
        .find(|x| x.name == "wiz-password")
        .expect("wiz-password listed");
    assert!(pw.is_running());

    let cmd = docker::exec_shell_command(&pw.id).unwrap();
    let mut sh = c.open_shell(80, 24, Some(&cmd)).await.unwrap();
    let mut term = Terminal::new(80, 24);
    sh.send("hostname; echo EXEC_$?\n").await;
    read_until(&mut sh, &mut term, "EXEC_0").await;
}

#[tokio::test]
async fn local_docker_list() {
    gate!();
    let list = docker::Backend::Local.list().await.unwrap();
    assert!(list.iter().any(|c| c.name == "wiz-key"));
    let logs = docker::Backend::Local.logs("wiz-missing", 5).await.unwrap();
    assert!(logs.contains("wiz-missing"), "{logs}");
}

#[cfg(target_os = "macos")]
#[test]
fn keychain_roundtrip() {
    gate!();
    let acct = format!("test-{}@localhost:1", std::process::id());
    assert!(keychain::get(Kind::Password, &acct).unwrap().is_none());
    keychain::set(Kind::Password, &acct, "s3cret").unwrap();
    assert_eq!(
        keychain::get(Kind::Password, &acct)
            .unwrap()
            .map(|s| s.reveal().to_string())
            .as_deref(),
        Some("s3cret")
    );
    keychain::set(Kind::Password, &acct, "changed").unwrap();
    assert_eq!(
        keychain::get(Kind::Password, &acct)
            .unwrap()
            .map(|s| s.reveal().to_string())
            .as_deref(),
        Some("changed")
    );
    keychain::delete(Kind::Password, &acct).unwrap();
    assert!(keychain::get(Kind::Password, &acct).unwrap().is_none());
}

#[tokio::test]
async fn dropping_shell_ends_remote_process() {
    gate!();
    let d = tempfile::tempdir().unwrap();
    let h = host(2223, AuthMethod::Password);
    let creds = Credentials::Key {
        path: keys().join("ed25519"),
        passphrase: None,
    };
    let c = Connection::connect(&h, &creds, verifier(&d, Arc::new(TrustAll)))
        .await
        .unwrap();
    let mut sh = c.open_shell(80, 24, None).await.unwrap();
    let mut term = Terminal::new(80, 24);
    read_until(&mut sh, &mut term, "$").await;
    sh.send("sleep 4242\n").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let running = c.exec("pgrep -f 'sleep 4242'").await.unwrap();
    assert_eq!(running.status, Some(0), "sleep should be running");
    drop(sh); // what closing a tab does
    tokio::time::sleep(Duration::from_secs(1)).await;
    let after = c.exec("pgrep -f 'sleep 4242'").await.unwrap();
    assert_ne!(after.status, Some(0), "remote process survived tab close");
}

#[tokio::test]
async fn sftp_roundtrip_rename_remove_cancel() {
    use wiz_core::sftp::{self, Progress};
    gate!();
    let d = tempfile::tempdir().unwrap();
    let h = host(2223, AuthMethod::Password);
    let creds = Credentials::Key {
        path: keys().join("ed25519"),
        passphrase: None,
    };
    let c = Connection::connect(&h, &creds, verifier(&d, Arc::new(TrustAll)))
        .await
        .unwrap();
    let sftp = c.open_sftp().await.unwrap();

    let home = sftp.home().await.unwrap();
    assert_eq!(home, "/home/tester");
    let base = sftp::join(&home, "sftp-test");
    if sftp.exists(&base).await.unwrap() {
        sftp.remove(&base).await.unwrap();
    }
    sftp.mkdir(&base).await.unwrap();

    // Local tree: a.txt, sub/b.bin (300 KB, crosses chunk boundaries), sub/deep/c.txt
    let src = tempfile::tempdir().unwrap();
    let tree = src.path().join("tree");
    std::fs::create_dir_all(tree.join("sub/deep")).unwrap();
    std::fs::write(tree.join("a.txt"), "hello").unwrap();
    let blob: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(tree.join("sub/b.bin"), &blob).unwrap();
    std::fs::write(tree.join("sub/deep/c.txt"), "deep").unwrap();

    let up = Progress::new();
    let remote_tree = sftp::join(&base, "tree");
    sftp.upload(&[(tree.clone(), remote_tree.clone())], &up)
        .await
        .unwrap();
    assert_eq!(
        up.done.load(std::sync::atomic::Ordering::Relaxed),
        5 + 300_000 + 4
    );
    assert_eq!(up.fraction(), 1.0);

    let listing = sftp.list(&remote_tree).await.unwrap();
    assert_eq!(
        listing.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        ["sub", "a.txt"]
    );
    assert!(listing[0].is_dir && !listing[1].is_dir);
    assert_eq!(listing[1].size, 5);

    let back = src.path().join("back");
    sftp.download(&[(remote_tree.clone(), back.clone())], &Progress::new())
        .await
        .unwrap();
    assert_eq!(std::fs::read(back.join("sub/b.bin")).unwrap(), blob);
    assert_eq!(
        std::fs::read_to_string(back.join("sub/deep/c.txt")).unwrap(),
        "deep"
    );

    // rename
    let renamed = sftp::join(&base, "tree2");
    sftp.rename(&remote_tree, &renamed).await.unwrap();
    assert!(!sftp.exists(&remote_tree).await.unwrap());
    assert!(sftp.is_dir(&renamed).await.unwrap());

    // cancel mid-transfer leaves no partial file behind
    let big = src.path().join("big.bin");
    std::fs::write(&big, vec![7u8; 8_000_000]).unwrap();
    let p = Progress::new();
    p.cancel();
    let r = sftp
        .upload(&[(big, sftp::join(&base, "big.bin"))], &p)
        .await;
    assert!(matches!(r, Err(Error::Cancelled)), "{r:?}");
    assert!(!sftp.exists(&sftp::join(&base, "big.bin")).await.unwrap());

    // cancel with several files in flight leaves none of them half written
    let many = src.path().join("many");
    std::fs::create_dir(&many).unwrap();
    for i in 0..8 {
        std::fs::write(many.join(format!("f{i}")), vec![1u8; 2_000_000]).unwrap();
    }
    let p = Progress::new();
    p.limit
        .store(4_000_000, std::sync::atomic::Ordering::Relaxed);
    let stop = p.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        stop.cancel();
    });
    let remote_many = sftp::join(&base, "many");
    let r = sftp.upload(&[(many, remote_many.clone())], &p).await;
    assert!(matches!(r, Err(Error::Cancelled)), "{r:?}");
    for ent in sftp.list(&remote_many).await.unwrap() {
        assert_eq!(ent.size, 2_000_000, "{} is half written", ent.name);
    }

    // recursive remove
    sftp.remove(&base).await.unwrap();
    assert!(!sftp.exists(&base).await.unwrap());
}

#[tokio::test]
async fn sftp_server_to_server_and_local_copy() {
    use wiz_core::sftp::{self, Progress};
    gate!();
    let d = tempfile::tempdir().unwrap();
    let v = verifier(&d, Arc::new(TrustAll));
    let a = Connection::connect(
        &host(2223, AuthMethod::Password),
        &Credentials::Key {
            path: keys().join("ed25519"),
            passphrase: None,
        },
        v.clone(),
    )
    .await
    .unwrap();
    let b = Connection::connect(
        &host(2222, AuthMethod::Password),
        &Credentials::Password(Secret::new("hunter2").unwrap()),
        v,
    )
    .await
    .unwrap();
    let (sa, sb) = (a.open_sftp().await.unwrap(), b.open_sftp().await.unwrap());

    let root_a = "/home/tester/s2s-src";
    let root_b = "/home/tester/s2s-dst";
    for (s, p) in [(&sa, root_a), (&sb, root_b)] {
        if s.exists(p).await.unwrap() {
            s.remove(p).await.unwrap();
        }
    }
    sa.mkdir(root_a).await.unwrap();
    sb.mkdir(root_b).await.unwrap();

    // Seed server A with a tree via upload, then copy A -> B.
    let src = tempfile::tempdir().unwrap();
    let tree = src.path().join("t");
    std::fs::create_dir_all(tree.join("x/y")).unwrap();
    let blob: Vec<u8> = (0..400_000u32).map(|i| (i % 253) as u8).collect();
    std::fs::write(tree.join("x/big.bin"), &blob).unwrap();
    std::fs::write(tree.join("x/y/small.txt"), "tiny").unwrap();
    sa.upload(&[(tree, sftp::join(root_a, "t"))], &Progress::new())
        .await
        .unwrap();

    let p = Progress::new();
    sa.copy_to(
        &[(sftp::join(root_a, "t"), sftp::join(root_b, "t"))],
        &sb,
        &p,
    )
    .await
    .unwrap();
    assert_eq!(p.files.load(std::sync::atomic::Ordering::Relaxed), 2);
    assert_eq!(p.done.load(std::sync::atomic::Ordering::Relaxed), 400_004);

    // Verify on B by downloading.
    let back = src.path().join("back");
    sb.download(&[(sftp::join(root_b, "t"), back.clone())], &Progress::new())
        .await
        .unwrap();
    assert_eq!(std::fs::read(back.join("x/big.bin")).unwrap(), blob);
    assert_eq!(
        std::fs::read_to_string(back.join("x/y/small.txt")).unwrap(),
        "tiny"
    );

    // Local -> local copy.
    let copy = src.path().join("copy");
    sftp::local::copy(&back, &copy, &Progress::new()).unwrap();
    assert_eq!(std::fs::read(copy.join("x/big.bin")).unwrap(), blob);

    for (s, p) in [(&sa, root_a), (&sb, root_b)] {
        s.remove(p).await.unwrap();
    }
}

// Makes local symlinks, which need extra rights on Windows.
#[tokio::test]
async fn sftp_hides_names_that_would_leave_the_folder() {
    gate!();
    let d = tempfile::tempdir().unwrap();
    let c = Connection::connect(
        &host(2223, AuthMethod::Password),
        &Credentials::Key {
            path: keys().join("ed25519"),
            passphrase: None,
        },
        verifier(&d, Arc::new(TrustAll)),
    )
    .await
    .unwrap();
    let sftp = c.open_sftp().await.unwrap();
    // A backslash is an ordinary character on Linux but a separator on Windows.
    let base = "/home/tester/names-test";
    c.exec(&format!(
        "rm -rf {base}; mkdir -p {base}; touch {base}/ok '{base}/..\\up'"
    ))
    .await
    .unwrap();
    let names: Vec<String> = sftp
        .list(base)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, ["ok"]);
    c.exec(&format!("rm -rf {base}")).await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn sftp_symlink_loops_terminate_and_progress_is_exact() {
    use std::sync::atomic::Ordering::Relaxed;
    use wiz_core::sftp::{self, Progress};
    gate!();
    let d = tempfile::tempdir().unwrap();
    let c = Connection::connect(
        &host(2223, AuthMethod::Password),
        &Credentials::Key {
            path: keys().join("ed25519"),
            passphrase: None,
        },
        verifier(&d, Arc::new(TrustAll)),
    )
    .await
    .unwrap();
    let sftp = c.open_sftp().await.unwrap();
    let base = "/home/tester/loop-test";
    c.exec(&format!("rm -rf {base}; mkdir -p {base}/t/sub; echo data > {base}/t/sub/f.txt; ln -s .. {base}/t/sub/up; ln -s sub/f.txt {base}/t/link-to-file"))
        .await
        .unwrap();

    // Remote -> local: the loop link is skipped, the file link is followed, totals match.
    let local = tempfile::tempdir().unwrap();
    let p = Progress::new();
    sftp.download(&[(sftp::join(base, "t"), local.path().join("t"))], &p)
        .await
        .unwrap();
    assert_eq!(
        p.done.load(Relaxed),
        p.total.load(Relaxed),
        "progress must end at exactly 100%"
    );
    assert_eq!(p.files.load(Relaxed), 2);
    assert!(local.path().join("t/sub/f.txt").exists());
    assert!(local.path().join("t/link-to-file").exists());
    assert!(!local.path().join("t/sub/up").exists());

    // Remote -> remote (same server, second session) with the remote loop.
    let sftp2 = c.open_sftp().await.unwrap();
    let p = Progress::new();
    sftp.copy_to(
        &[(sftp::join(base, "t"), sftp::join(base, "t-copy"))],
        &sftp2,
        &p,
    )
    .await
    .unwrap();
    assert_eq!(p.done.load(Relaxed), p.total.load(Relaxed));
    assert!(
        !sftp2
            .exists(&sftp::join(base, "t-copy/sub/up"))
            .await
            .unwrap()
    );

    // Local -> remote with a local loop.
    let src = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(src.path().join("a")).unwrap();
    std::fs::write(src.path().join("a/f"), "x").unwrap();
    std::os::unix::fs::symlink(src.path(), src.path().join("a/loop")).unwrap();
    let p = Progress::new();
    sftp.upload(&[(src.path().join("a"), sftp::join(base, "up-a"))], &p)
        .await
        .unwrap();
    assert_eq!(p.done.load(Relaxed), p.total.load(Relaxed));
    assert!(!sftp.exists(&sftp::join(base, "up-a/loop")).await.unwrap());

    // Local -> local with the same loop.
    let p = Progress::new();
    sftp::local::copy(&src.path().join("a"), &local.path().join("copy-a"), &p).unwrap();
    assert_eq!(p.done.load(Relaxed), p.total.load(Relaxed));

    sftp.remove(base).await.unwrap();
}

/// The terminal's reconnect logic relies on this: when the server goes away, the shell ends
/// and the connection reports closed within a few seconds.
#[tokio::test]
#[ignore = "restarts wiz-password and breaks other tests running at once; run alone with --ignored"]
async fn server_restart_ends_shell_and_closes_connection() {
    gate!();
    let d = tempfile::tempdir().unwrap();
    let h = host(2222, AuthMethod::Password);
    let c = Connection::connect(
        &h,
        &Credentials::Password(Secret::new("hunter2").unwrap()),
        verifier(&d, Arc::new(TrustAll)),
    )
    .await
    .unwrap();
    let mut shell = c.open_shell(80, 24, None).await.unwrap();
    let mut term = Terminal::new(80, 24);
    read_until(&mut shell, &mut term, "$").await;
    assert!(!c.is_closed());

    let restart = std::process::Command::new("docker")
        .args(["restart", "-t", "0", "wiz-password"])
        .status()
        .unwrap();
    assert!(restart.success());

    let ended = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(ev) = shell.events.recv().await {
            if let ShellEvent::Exit(status) = ev {
                return Some(status);
            }
        }
        None
    })
    .await
    .expect("shell did not end after the server restarted");
    eprintln!("shell ended with status {ended:?}");
    for _ in 0..20 {
        if c.is_closed() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("connection still open 5 s after the shell ended");
}

/// Typing `exit` ends the shell with a status while the connection stays up, which is what
/// lets the app close the terminal instead of reconnecting.
#[tokio::test]
async fn exit_ends_shell_with_status_and_keeps_connection() {
    gate!();
    let d = tempfile::tempdir().unwrap();
    let h = host(2222, AuthMethod::Password);
    let c = Connection::connect(
        &h,
        &Credentials::Password(Secret::new("hunter2").unwrap()),
        verifier(&d, Arc::new(TrustAll)),
    )
    .await
    .unwrap();
    let mut shell = c.open_shell(80, 24, None).await.unwrap();
    let mut term = Terminal::new(80, 24);
    read_until(&mut shell, &mut term, "$").await;
    shell.send("exit\r").await;
    let status = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(ev) = shell.events.recv().await {
            if let ShellEvent::Exit(status) = ev {
                return status;
            }
        }
        None
    })
    .await
    .expect("shell did not end after exit");
    assert_eq!(status, Some(0));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!c.is_closed());
}

#[cfg(unix)]
#[tokio::test]
async fn sftp_search_finds_names_below_and_survives_link_loops() {
    use std::sync::atomic::AtomicBool;
    gate!();
    let d = tempfile::tempdir().unwrap();
    let c = Connection::connect(
        &host(2223, AuthMethod::Password),
        &Credentials::Key {
            path: keys().join("ed25519"),
            passphrase: None,
        },
        verifier(&d, Arc::new(TrustAll)),
    )
    .await
    .unwrap();
    let sftp = c.open_sftp().await.unwrap();
    let base = "/home/tester/search-test";
    c.exec(&format!("rm -rf {base}; mkdir -p {base}/a/b {base}/.hidden; touch {base}/Notes.txt {base}/a/b/notes-old.md {base}/.hidden/notes; ln -s .. {base}/a/up"))
        .await
        .unwrap();
    let found = sftp
        .search(base, "notes", false, &AtomicBool::new(false))
        .await
        .unwrap();
    let mut names: Vec<&str> = found.entries.iter().map(|e| e.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["Notes.txt", "a/b/notes-old.md"]);
    assert!(found.complete);
}

/// A local port nothing listens on right now.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

async fn banner(sock: &mut tokio::net::TcpStream) -> String {
    use tokio::io::AsyncReadExt;
    let mut buf = [0u8; 7];
    tokio::time::timeout(Duration::from_secs(5), sock.read_exact(&mut buf))
        .await
        .unwrap()
        .unwrap();
    String::from_utf8_lossy(&buf).into_owned()
}

#[tokio::test]
async fn local_socks_and_remote_port_forwards() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    gate!();
    let d = tempfile::tempdir().unwrap();
    let c = Connection::connect(
        &host(2222, AuthMethod::Password),
        &Credentials::Password(Secret::new("hunter2").unwrap()),
        verifier(&d, Arc::new(TrustAll)),
    )
    .await
    .unwrap();

    // -L: a local port reaches the server's own sshd.
    let local = free_port();
    let to_sshd = Forward::Local {
        listen: local,
        host: "127.0.0.1".into(),
        port: 22,
    };
    c.forward(&to_sshd).await.unwrap();
    let mut sock = TcpStream::connect(("127.0.0.1", local)).await.unwrap();
    assert_eq!(banner(&mut sock).await, "SSH-2.0");
    assert!(c.forward(&to_sshd).await.is_err(), "the port is taken");

    // -D: a SOCKS5 client asks for the same by name.
    let socks = free_port();
    c.forward(&Forward::Dynamic { listen: socks })
        .await
        .unwrap();
    let mut sock = TcpStream::connect(("127.0.0.1", socks)).await.unwrap();
    let mut req = vec![5, 1, 0, 5, 1, 0, 3, 9];
    req.extend_from_slice(b"localhost");
    req.extend_from_slice(&22u16.to_be_bytes());
    sock.write_all(&req).await.unwrap();
    let mut answer = [0u8; 12];
    sock.read_exact(&mut answer).await.unwrap();
    assert_eq!(answer[..4], [5, 0, 5, 0]);
    assert_eq!(banner(&mut sock).await, "SSH-2.0");

    // -R: a port on the server reaches a local listener.
    let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target_port = target.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut s, _) = target.accept().await.unwrap();
        s.write_all(b"hello from here\n").await.unwrap();
    });
    c.forward(&Forward::Remote {
        listen: 47011,
        host: "127.0.0.1".into(),
        port: target_port,
    })
    .await
    .unwrap();
    let out = c
        .exec("bash -c 'exec 3<>/dev/tcp/127.0.0.1/47011; head -n1 <&3'")
        .await
        .unwrap();
    assert_eq!(out.stdout_str().trim(), "hello from here");

    // The local ports close with the connection.
    drop(c);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(TcpStream::connect(("127.0.0.1", local)).await.is_err());
}

#[tokio::test]
async fn a_closed_connection_frees_its_local_ports_while_still_held() {
    gate!();
    let d = tempfile::tempdir().unwrap();
    let connect = || async {
        Connection::connect(
            &host(2222, AuthMethod::Password),
            &Credentials::Password(Secret::new("hunter2").unwrap()),
            verifier(&d, Arc::new(TrustAll)),
        )
        .await
        .unwrap()
    };
    let port = free_port();
    let forward = Forward::Dynamic { listen: port };
    let old = connect().await;
    old.forward(&forward).await.unwrap();
    old.disconnect().await.unwrap();
    // A tab still holds the old connection, as during a reconnect.
    let mut freed = false;
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if old.is_closed() && std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            freed = true;
            break;
        }
    }
    assert!(freed, "the port stayed taken");
    connect().await.forward(&forward).await.unwrap();
    drop(old);
}

#[tokio::test]
async fn a_signal_ends_the_sessions_command() {
    gate!();
    let d = tempfile::tempdir().unwrap();
    let c = Connection::connect(
        &host(2222, AuthMethod::Password),
        &Credentials::Password(Secret::new("hunter2").unwrap()),
        verifier(&d, Arc::new(TrustAll)),
    )
    .await
    .unwrap();
    let mut shell = c.open_shell(80, 24, Some("sleep 60")).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    shell
        .input
        .send(ShellInput::Signal(Sig::TERM))
        .await
        .unwrap();
    let ended = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(ev) = shell.events.recv().await {
            if let ShellEvent::Exit(_) = ev {
                return;
            }
        }
    })
    .await;
    assert!(ended.is_ok(), "the command kept running");
    assert!(!c.is_closed());
}

#[tokio::test]
async fn a_desktop_starts_once_shows_resizes_and_stops() {
    use wiz_core::desktop::{self, Event, Input, Quality};
    gate!();
    let d = tempfile::tempdir().unwrap();
    let c = Connection::connect(
        &host(2222, AuthMethod::Password),
        &Credentials::Password(Secret::new("hunter2").unwrap()),
        verifier(&d, Arc::new(TrustAll)),
    )
    .await
    .unwrap();
    desktop::stop(&c).await.unwrap();
    let xvnc = async || {
        c.exec("pgrep Xvnc | wc -l")
            .await
            .unwrap()
            .stdout_str()
            .trim()
            .to_string()
    };
    // A lock left by a start that was cut off holds nothing up.
    c.exec("mkdir -p ~/.cache/wiz-desktop/lock && echo 999999 >~/.cache/wiz-desktop/lock/pid")
        .await
        .unwrap();
    let begun = std::time::Instant::now();
    // Two starts at once (two tabs opened together) share one desktop.
    let (one, two) = tokio::join!(desktop::start(&c, 640, 480), desktop::start(&c, 640, 480));
    assert!(
        begun.elapsed() < Duration::from_secs(10),
        "{:?}",
        begun.elapsed()
    );
    let socket = one.unwrap();
    assert_eq!(two.unwrap(), socket);
    assert_eq!(xvnc().await, "1");
    assert!(socket.ends_with("/.cache/wiz-desktop/vnc.sock"), "{socket}");
    // A second start finds the one running.
    assert_eq!(desktop::start(&c, 800, 600).await.unwrap(), socket);
    // Nothing listens on TCP for it.
    let tcp = c.exec("netstat -ltn").await.unwrap().stdout_str();
    assert!(!tcp.contains(":59"), "{tcp}");

    let mut desk = desktop::open(&c, &socket, Quality::Full).await.unwrap();
    let wait_frame = async |desk: &mut desktop::Desktop| {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                match desk.events.recv().await {
                    Some(Event::Frame) => return,
                    Some(Event::Closed(e)) => panic!("closed: {e:?}"),
                    None => panic!("closed"),
                    _ => {}
                }
            }
        })
        .await
        .expect("no frame");
    };
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            wait_frame(&mut desk).await;
            let f = desk.frame.lock().unwrap();
            assert_eq!((f.width, f.height), (640, 480));
            if f.pixels.chunks(4).all(|p| p[3] == 255) {
                return;
            }
        }
    })
    .await
    .expect("never drawn in full");
    desk.input
        .send(Input::Resize {
            width: 800,
            height: 600,
        })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            wait_frame(&mut desk).await;
            let f = desk.frame.lock().unwrap();
            if (f.width, f.height) == (800, 600) {
                return;
            }
        }
    })
    .await
    .expect("not resized");

    drop(desk);
    // One that lost its pid file (as older versions could) is stopped all the same.
    c.exec("rm ~/.cache/wiz-desktop/pid").await.unwrap();
    desktop::stop(&c).await.unwrap();
    let left = c
        .exec("ls ~/.cache/wiz-desktop; pgrep Xvnc || echo none")
        .await
        .unwrap()
        .stdout_str();
    assert!(
        !left.contains("vnc.sock") && left.contains("none"),
        "{left}"
    );
}

#[tokio::test]
async fn an_rdp_desktop_logs_in_shows_and_asks_about_its_certificate() {
    use wiz_core::desktop::{self, CertVerifier, Event, Input, Quality};
    gate!();
    let d = tempfile::tempdir().unwrap();
    let password = Secret::new("hunter2").unwrap();
    let rdp = Host {
        protocol: Protocol::Rdp,
        ..host(3389, AuthMethod::Password)
    };
    let certs = |prompt: Arc<dyn TrustPrompt>| CertVerifier {
        path: d.path().join("rdp_certificates"),
        prompt,
        names: names(),
    };
    let open = async |prompt: Arc<dyn TrustPrompt>| {
        desktop::connect_rdp(
            &rdp,
            None,
            &password,
            (800, 600),
            Quality::Full,
            certs(prompt),
        )
        .await
    };

    let refused = open(Arc::new(RejectUnknown)).await;
    assert!(
        matches!(refused, Err(Error::CertificateRejected { port: 3389, .. })),
        "{:?}",
        refused.err()
    );

    let mut desk = open(Arc::new(TrustAll)).await.unwrap();
    let drawn = async |desk: &mut desktop::Desktop, what: &str| {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                match desk.events.recv().await {
                    Some(Event::Frame | Event::Clipboard(_)) => {}
                    other => panic!("ended: {other:?}"),
                }
                let f = desk.frame.lock().unwrap();
                assert_eq!((f.width, f.height), (800, 600));
                // Openbox's root menu, white on the blue background.
                let white = f.pixels.chunks(4).filter(|p| p[..3] == [255; 3]).count();
                let blue = f
                    .pixels
                    .chunks(4)
                    .filter(|p| {
                        p[..3]
                            .iter()
                            .zip([0x99u8, 0x66, 0x33])
                            .all(|(&c, b)| c.abs_diff(b) <= 8)
                    })
                    .count();
                if what == "desktop" && blue > 0 || what == "menu" && white > 0 {
                    return;
                }
                if what == "no menu" && white == 0 && blue > 0 {
                    return;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("never drawn: {what}"));
    };
    drawn(&mut desk, "desktop").await;
    let send = async |desk: &desktop::Desktop, input: Input| desk.input.send(input).await.unwrap();
    let right = |buttons| Input::Pointer {
        x: 400,
        y: 300,
        buttons,
    };
    send(&desk, right(4)).await;
    send(&desk, right(0)).await;
    drawn(&mut desk, "menu").await;
    for down in [true, false] {
        send(
            &desk,
            Input::Key {
                keysym: 0xff1b,
                down,
            },
        )
        .await;
    }
    drawn(&mut desk, "no menu").await;

    // The clipboard, both ways, through the session's X clipboard (xrdp's chansrv).
    let shell = Connection::connect(
        &host(2225, AuthMethod::Password),
        &Credentials::Password(password.clone()),
        verifier(&d, Arc::new(TrustAll)),
    )
    .await
    .unwrap();
    // The display of the session's X server, which xrdp numbers from :10 up.
    let x = "export DISPLAY=:$(ps -o args | sed -n 's/^.*Xorg :\\([0-9]*\\) .*$/\\1/p' | head -n1) \
             XAUTHORITY=$HOME/.Xauthority; xclip -selection clipboard";
    shell
        // xclip forks to keep serving the text after this command ends.
        .exec(&format!(
            "printf 'from the\\r\\nserver' >/tmp/clip; {x} -i /tmp/clip >/dev/null 2>&1 &"
        ))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match desk.events.recv().await {
                Some(Event::Clipboard(text)) if text == "from the\nserver" => return,
                Some(_) => {}
                None => panic!("ended"),
            }
        }
    })
    .await
    .expect("nothing copied");

    send(&desk, Input::Clipboard("from wiz\nline two".into())).await;
    let mut remote = String::new();
    for _ in 0..50 {
        remote = shell.exec(&format!("{x} -o")).await.unwrap().stdout_str();
        // RDP's clipboard text has Windows line ends, and xrdp passes them on as they are.
        if remote == "from wiz\r\nline two" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(remote, "from wiz\r\nline two");
    // A new tab size reaches the server, which changes the desktop to it.
    send(
        &desk,
        Input::Resize {
            width: 1024,
            height: 768,
        },
    )
    .await;
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if desk.events.recv().await.is_none() {
                panic!("ended");
            }
            let f = desk.frame.lock().unwrap();
            if (f.width, f.height) == (1024, 768) {
                return;
            }
        }
    })
    .await
    .expect("never resized");

    // Remembered now: the next login doesn't ask.
    drop(desk);
    open(Arc::new(RejectUnknown)).await.unwrap();

    // Through the server's sshd, the same server is reached as the jump host sees it.
    let jump = Connection::connect(
        &host(2225, AuthMethod::Password),
        &Credentials::Password(password.clone()),
        verifier(&d, Arc::new(TrustAll)),
    )
    .await
    .unwrap();
    let mut tunnelled = desktop::connect_rdp(
        &rdp,
        Some(&jump),
        &password,
        (800, 600),
        Quality::Fast,
        certs(Arc::new(RejectUnknown)),
    )
    .await
    .unwrap();
    drawn(&mut tunnelled, "desktop").await;
}
