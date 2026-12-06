//! Secret store (encrypted file and Keychain) and quick connect targets, end to end.
//! The store is process-wide state, so everything runs in one test, in order.
//! Keychain and SSH steps need WIZ_DOCKER_TESTS=1 and the servers from /docker.

use std::sync::Arc;

use wiz_core::Error;
use wiz_core::config::{AuthMethod, Config, Host, Protocol, parse_target};
use wiz_core::hostkey::{HostKeyVerifier, TrustPrompt};
use wiz_core::secrets::{self, DataKey, Kind, Secret, Store};
use wiz_core::session::{Connection, Credentials};

struct TrustAll;
impl TrustPrompt for TrustAll {
    fn trust_new_host(&self, _: &str, _: u16, _: &str) -> bool {
        true
    }
}

/// One key for the whole file, so verifiers made apart read each other's host keys.
fn names() -> DataKey {
    static NAMES: std::sync::OnceLock<DataKey> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| DataKey::generate().unwrap()).clone()
}

fn verifier(dir: &std::path::Path) -> HostKeyVerifier {
    HostKeyVerifier {
        known_hosts: dir.join("host_keys"),
        prompt: Arc::new(TrustAll),
        names: names(),
    }
}

/// The password test server as a saved host, from a typed quick connect target.
fn server() -> Host {
    let (user, host, port) = parse_target("ssh -p 2222 tester@127.0.0.1", "nobody").unwrap();
    Host {
        name: format!("{user}@{host}"),
        host,
        port,
        user,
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
    }
}

#[tokio::test]
async fn secret_store_flow() {
    let dir = tempfile::tempdir().unwrap();
    // SAFETY: set before anything reads the environment; this binary has a single test.
    unsafe { std::env::set_var("WIZ_CONFIG_DIR", dir.path()) };
    let docker = std::env::var("WIZ_DOCKER_TESTS").is_ok();
    let host = server();
    let acct = host.account();

    // File store, no file yet: locked.
    secrets::set_store(Store::File);
    assert!(!secrets::file_exists() && !secrets::ready());
    assert!(matches!(
        secrets::get(Kind::Password, &acct),
        Err(Error::Locked)
    ));
    assert!(matches!(Credentials::from_store(&host), Err(Error::Locked)));
    assert!(matches!(DataKey::load(dir.path()), Err(Error::Locked)));

    // First unlock creates the file.
    secrets::unlock("first-master").unwrap();
    assert!(secrets::file_exists() && secrets::ready());

    // The data key is made once, kept in the secrets file, and tied to this folder by the
    // hosts file it encrypts. Another folder gets its own.
    let hosts = dir.path().join("hosts.enc");
    let key = DataKey::load(dir.path()).unwrap();
    Config::load(&hosts, &key).unwrap();
    assert_eq!(DataKey::load(dir.path()).unwrap().account(), key.account());
    assert_eq!(DataKey::current().unwrap().account(), key.account());
    let text = std::fs::read_to_string(dir.path().join("secrets.toml")).unwrap();
    assert!(text.contains("version = 2") && text.contains(&key.account()));
    let other = tempfile::tempdir().unwrap();
    let other_key = DataKey::load(other.path()).unwrap();
    assert_ne!(other_key.account(), key.account());
    secrets::delete(Kind::DataKey, &other_key.account()).unwrap();
    secrets::set(Kind::Password, &acct, "hunter2").unwrap();
    let text = std::fs::read_to_string(dir.path().join("secrets.toml")).unwrap();
    assert!(!text.contains("hunter2"));
    assert!(matches!(
        Credentials::from_store(&host),
        Ok(Credentials::Password(p)) if *p.reveal() == "hunter2"
    ));

    // Lock, wrong password, right password.
    secrets::lock();
    assert!(matches!(
        secrets::get(Kind::Password, &acct),
        Err(Error::Locked)
    ));
    assert!(matches!(
        secrets::unlock("nope"),
        Err(Error::WrongMasterPassword)
    ));
    assert!(!secrets::is_unlocked());
    secrets::unlock("first-master").unwrap();

    // Change the master password.
    secrets::change_master("second-master").unwrap();
    secrets::lock();
    assert!(matches!(
        secrets::unlock("first-master"),
        Err(Error::WrongMasterPassword)
    ));
    secrets::unlock("second-master").unwrap();
    assert_eq!(
        secrets::get(Kind::Password, &acct)
            .unwrap()
            .map(|s| s.reveal().to_string())
            .as_deref(),
        Some("hunter2")
    );
    assert_eq!(DataKey::load(dir.path()).unwrap().account(), key.account());
    Config::load(&hosts, &key).unwrap();

    // Delete.
    secrets::set(Kind::KeyPassphrase, "x@y:22", "pp").unwrap();
    secrets::delete(Kind::KeyPassphrase, "x@y:22").unwrap();
    assert!(
        secrets::get(Kind::KeyPassphrase, "x@y:22")
            .unwrap()
            .is_none()
    );

    // A file whose key is gone stays as it is: no new key, nothing written.
    let saved = secrets::get(Kind::DataKey, &key.account())
        .unwrap()
        .unwrap();
    secrets::delete(Kind::DataKey, &key.account()).unwrap();
    let before = std::fs::read(&hosts).unwrap();
    assert!(DataKey::load(dir.path()).is_err());
    assert_eq!(std::fs::read(&hosts).unwrap(), before);
    let text = std::fs::read_to_string(dir.path().join("secrets.toml")).unwrap();
    assert!(!text.contains("datakey"));
    secrets::set(Kind::DataKey, &key.account(), &saved.reveal()).unwrap();
    assert_eq!(DataKey::load(dir.path()).unwrap().account(), key.account());

    if !docker {
        eprintln!("Keychain and SSH steps skipped (set WIZ_DOCKER_TESTS=1)");
        return;
    }

    // Saved host whose password lives in the secrets file connects.
    let creds = Credentials::from_store(&host).unwrap();
    let conn = Connection::connect(&host, &creds, verifier(dir.path()))
        .await
        .unwrap();
    assert_eq!(
        conn.exec("echo ok").await.unwrap().stdout_str().trim(),
        "ok"
    );

    // Quick connect: credentials typed, nothing stored.
    let conn = Connection::connect(
        &host,
        &Credentials::Password(Secret::new("hunter2").unwrap()),
        verifier(dir.path()),
    )
    .await
    .unwrap();
    assert_eq!(
        conn.exec("whoami").await.unwrap().stdout_str().trim(),
        "tester"
    );

    // Move file -> Keychain and back, under a throwaway account.
    #[cfg(target_os = "macos")]
    {
        let temp = format!("migrate-{}@localhost:1", std::process::id());
        secrets::set(Kind::Password, &temp, "moved").unwrap();
        let accounts = vec![temp.clone(), key.account()];
        assert_eq!(
            secrets::migrate(&accounts, Store::File, Store::Keychain).unwrap(),
            2
        );
        assert!(secrets::get(Kind::Password, &temp).unwrap().is_none());
        // The setting still names the file: the key is found in the Keychain and moved back.
        assert_eq!(DataKey::load(dir.path()).unwrap().account(), key.account());
        assert!(
            secrets::get(Kind::DataKey, &key.account())
                .unwrap()
                .is_some()
        );
        assert!(
            secrets::keychain::get(Kind::DataKey, &key.account())
                .unwrap()
                .is_none()
        );
        secrets::set_store(Store::Keychain);
        assert_eq!(
            secrets::get(Kind::Password, &temp)
                .unwrap()
                .map(|s| s.reveal().to_string())
                .as_deref(),
            Some("moved")
        );
        assert_eq!(DataKey::load(dir.path()).unwrap().account(), key.account());
        assert_eq!(
            secrets::migrate(&accounts, Store::Keychain, Store::File).unwrap(),
            2
        );
        assert!(secrets::get(Kind::Password, &temp).unwrap().is_none());
        secrets::set_store(Store::File);
        assert_eq!(
            secrets::get(Kind::Password, &temp)
                .unwrap()
                .map(|s| s.reveal().to_string())
                .as_deref(),
            Some("moved")
        );
    }
}
