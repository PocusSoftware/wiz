//! The snapshot of open terminals kept across an update's restart. Its own test binary: it
//! points `WIZ_CONFIG_DIR` at a temporary folder for the whole process.

use wiz_core::restore::{self, Group, Pane, Snapshot, Tab};
use wiz_core::secrets::DataKey;

#[test]
fn a_snapshot_is_read_back_once() {
    let dir = tempfile::tempdir().unwrap();
    // SAFETY: this binary runs only this test, so no other thread reads the environment.
    unsafe { std::env::set_var("WIZ_CONFIG_DIR", dir.path()) };
    let file = dir.path().join("restore.enc");
    let key = DataKey::generate().unwrap();
    assert_eq!(restore::take(&key), None);
    let snapshot = Snapshot {
        tabs: vec![Tab {
            label: "web".into(),
            layout: None,
            name: Some("logs".into()),
            pinned: true,
            group: Some(0),
            panes: vec![Pane {
                account: "root@web:22".into(),
                command: None,
                content: "\x1b[0;31mred\x1b[0m".into(),
            }],
        }],
        active: 0,
        groups: vec![Group {
            name: "prod".into(),
            color: 2,
            collapsed: true,
        }],
    };
    restore::save(&snapshot, &key).unwrap();
    let sealed = std::fs::read(&file).unwrap();
    assert!(!sealed.windows(3).any(|w| w == b"red"));
    assert_eq!(restore::take(&DataKey::generate().unwrap()), None);
    restore::save(&snapshot, &key).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    assert_eq!(restore::take(&key), Some(snapshot));
    assert_eq!(restore::take(&key), None);

    let old = br#"{"tabs":[{"label":"web","name":null,"pinned":false,"panes":[]}],"active":0}"#;
    std::fs::write(&file, key.seal("restore", old).unwrap()).unwrap();
    let old = restore::take(&key).expect("a snapshot from before tab groups");
    assert_eq!(old.tabs[0].group, None);
    assert_eq!(old.tabs[0].layout, None);
    assert!(old.groups.is_empty());

    std::fs::write(&file, key.seal("restore", b"not json").unwrap()).unwrap();
    assert_eq!(restore::take(&key), None);
    assert!(!file.exists());

    // An older Wiz's plaintext snapshot is never shown, only removed.
    let plain = dir.path().join("restore.json");
    std::fs::write(&plain, "{}").unwrap();
    assert_eq!(restore::take(&key), None);
    assert!(!plain.exists());
}
