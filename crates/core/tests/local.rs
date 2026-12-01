//! A shell on this computer: it runs commands and reports its exit status.
#![cfg(unix)]

use std::time::Duration;

use wiz_core::session::ShellEvent;

#[tokio::test]
async fn local_shell_runs_a_command_and_exits() {
    let mut shell = wiz_core::local::open_shell(80, 24, None)
        .await
        .expect("open");
    shell.send(b"echo wiz-$((40+2))\r".to_vec()).await;
    shell.send(b"exit\r".to_vec()).await;
    let mut out = Vec::new();
    let status = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            match shell.events.recv().await {
                Some(ShellEvent::Data(d)) => out.extend(d),
                Some(ShellEvent::Exit(s)) => return s,
                None => return None,
            }
        }
    })
    .await
    .expect("shell ended in time");
    assert!(String::from_utf8_lossy(&out).contains("wiz-42"));
    assert_eq!(status, Some(0));
}
