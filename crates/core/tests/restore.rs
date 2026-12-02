//! The snapshot of open terminals kept across an update's restart. Its own test binary: it
//! points `WIZ_CONFIG_DIR` at a temporary folder for the whole process.

use wiz_core::restore::{self, Group, Pane, Snapshot, Tab};

#[test]
fn a_snapshot_is_read_back_once() {
    let dir = tempfile::tempdir().unwrap();
    // SAFETY: this binary runs only this test, so no other thread reads the environment.
    unsafe { std::env::set_var("WIZ_CONFIG_DIR", dir.path()) };
    let file = dir.path().join("restore.json");
    assert_eq!(restore::take(), None);
    let snapshot = Snapshot {
        tabs: vec![Tab {
            label: "web".into(),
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
    restore::save(&snapshot).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    assert_eq!(restore::take(), Some(snapshot));
    assert_eq!(restore::take(), None);

    std::fs::write(
        &file,
        r#"{"tabs":[{"label":"web","name":null,"pinned":false,"panes":[]}],"active":0}"#,
    )
    .unwrap();
    let old = restore::take().expect("a snapshot from before tab groups");
    assert_eq!(old.tabs[0].group, None);
    assert!(old.groups.is_empty());

    std::fs::write(&file, "not json").unwrap();
    assert_eq!(restore::take(), None);
    assert!(!file.exists());
}
