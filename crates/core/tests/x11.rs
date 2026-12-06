//! X11 forwarding against the docker password server, with a stand-in local X server. Its
//! own test binary: it sets `DISPLAY` and `XAUTHORITY` for the whole process.
//! Run with: WIZ_DOCKER_TESTS=1 cargo test -p wiz-core --test x11

#![cfg(unix)]

use std::sync::Arc;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::net::UnixListener;
use wiz_core::config::{AuthMethod, Host, Protocol};
use wiz_core::hostkey::{HostKeyVerifier, TrustPrompt};
use wiz_core::secrets::Secret;
use wiz_core::session::{Connection, Credentials};

struct TrustAll;
impl TrustPrompt for TrustAll {
    fn trust_new_host(&self, _: &str, _: u16, _: &str) -> bool {
        true
    }
}

const REAL: &[u8; 16] = b"the real cookie!";

/// An Xauthority file with `REAL` for display 0.
fn xauthority() -> Vec<u8> {
    let mut v = vec![1, 0];
    for f in [&b"host"[..], b"0", b"MIT-MAGIC-COOKIE-1", REAL] {
        v.extend((f.len() as u16).to_be_bytes());
        v.extend(f);
    }
    v
}

#[tokio::test]
async fn x11_reaches_the_local_server_with_the_real_cookie_only_when_asked() {
    if std::env::var("WIZ_DOCKER_TESTS").is_err() {
        eprintln!("skipped (set WIZ_DOCKER_TESTS=1)");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("x:0");
    let auth = dir.path().join("Xauthority");
    std::fs::write(&auth, xauthority()).unwrap();
    let x = UnixListener::bind(&socket).unwrap();
    // SAFETY: this binary runs only this test, so no other thread reads the environment.
    unsafe {
        std::env::set_var("DISPLAY", &socket);
        std::env::set_var("XAUTHORITY", &auth);
    }
    let (got_tx, mut got) = tokio::sync::mpsc::channel(1);
    tokio::spawn(async move {
        while let Ok((mut s, _)) = x.accept().await {
            let mut setup = vec![0u8; 48];
            let n = s.read(&mut setup).await.unwrap_or(0);
            setup.truncate(n);
            let _ = got_tx.send(setup).await;
        }
    });

    for forward_x11 in [false, true] {
        let host = Host {
            name: "t".into(),
            host: "127.0.0.1".into(),
            port: 2222,
            user: "tester".into(),
            group: None,
            pinned: false,
            jump: None,
            os: None,
            logo: None,
            tags: Vec::new(),
            startup: None,
            forward_agent: false,
            forward_x11,
            forwards: Vec::new(),
            protocol: Protocol::Ssh,
            domain: None,
            auth: AuthMethod::Password,
        };
        let c = Connection::connect(
            &host,
            &Credentials::Password(Secret::new("hunter2").unwrap()),
            HostKeyVerifier {
                known_hosts: dir.path().join("host_keys"),
                prompt: Arc::new(TrustAll),
                names: wiz_core::secrets::DataKey::generate().unwrap(),
            },
        )
        .await
        .unwrap();
        let mut shell = c
            .open_shell(
                80,
                24,
                Some("echo display=$DISPLAY; xdpyinfo >/dev/null 2>&1"),
            )
            .await
            .unwrap();
        let mut out = Vec::new();
        let read = async {
            while let Some(wiz_core::session::ShellEvent::Data(d)) = shell.events.recv().await {
                out.extend(d);
            }
        };
        tokio::time::timeout(Duration::from_secs(15), read)
            .await
            .unwrap();
        let out = String::from_utf8_lossy(&out);
        assert_eq!(out.contains("display=localhost:"), forward_x11, "{out}");
        let setup = tokio::time::timeout(Duration::from_millis(500), got.recv()).await;
        if forward_x11 {
            let setup = setup.unwrap().unwrap();
            assert!(setup.ends_with(REAL), "{setup:?}");
        } else {
            assert!(setup.is_err(), "an X connection came without asking");
        }
    }
}
