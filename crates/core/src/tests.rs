//! Tests for the helpers in `lib.rs`.

use std::sync::{Arc, Mutex};

use super::*;

#[test]
fn locked_survives_a_poisoned_mutex() {
    let m = Arc::new(Mutex::new(1));
    let m2 = Arc::clone(&m);
    let _ = std::thread::spawn(move || {
        let _g = m2.lock().unwrap();
        panic!("poison it");
    })
    .join();
    assert!(m.is_poisoned());
    *locked(&m) += 1;
    assert_eq!(*locked(&m), 2);
}

#[cfg(unix)]
#[test]
fn private_files_are_owner_only_even_over_a_leftover_temp_file() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("wiz");
    std::fs::create_dir(&folder).unwrap();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = folder.join("hosts.enc");
    let tmp = folder.join("hosts.enc.tmp");
    std::fs::write(&tmp, "left by a crash").unwrap();
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644)).unwrap();
    write_private(&path, b"new").unwrap();
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(&path), mode(&folder)), (0o600, 0o700));
    assert_eq!(std::fs::read(&path).unwrap(), b"new");
}
