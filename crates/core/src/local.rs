//! A shell on this computer in a PTY, shaped like a remote one so the terminal view treats both alike.

use std::io::{self, ErrorKind, Read, Write};
use std::sync::Arc;
use std::sync::mpsc::{self, TryRecvError};
use std::thread;

use alacritty_terminal::event::{OnResize, WindowSize};
use alacritty_terminal::tty::{self, ChildEvent, EventedPty, EventedReadWrite, Options, Pty};
use polling::{Event, Events, PollMode, Poller};
use tokio::sync::mpsc as tokio_mpsc;

use crate::Result;
use crate::session::{Shell, ShellEvent, ShellInput};

#[cfg(windows)]
const READ_WRITE: usize = 2;
#[cfg(not(windows))]
const READ_WRITE: usize = 0;
const CHILD: usize = 1;

/// Most bytes read per wakeup, so keystrokes and resizes are not starved by a flood of output.
const READ_BURST: usize = 64 * 1024;

/// Start the user's login shell in a PTY, in `dir` when it is a folder, else the home folder.
pub async fn open_shell(cols: u16, rows: u16, dir: Option<&std::path::Path>) -> Result<Shell> {
    let mut options = Options {
        working_directory: dir
            .filter(|d| d.is_dir())
            .map(std::path::Path::to_path_buf)
            .or_else(std::env::home_dir),
        ..Options::default()
    };
    options.env.insert("TERM".into(), "xterm-256color".into());
    options.env.insert("COLORTERM".into(), "truecolor".into());
    #[cfg(target_os = "macos")]
    if ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .all(|k| std::env::var_os(k).is_none())
    {
        options.env.insert("LC_CTYPE".into(), "UTF-8".into());
    }
    let pty = tty::new(&options, window_size(cols, rows), 0)?;
    let poller = Arc::new(Poller::new()?);

    let (in_tx, mut in_rx) = tokio_mpsc::channel::<ShellInput>(256);
    let (ev_tx, ev_rx) = tokio_mpsc::channel::<ShellEvent>(256);
    let (cmd_tx, cmd_rx) = mpsc::channel::<ShellInput>();

    let waker = poller.clone();
    tokio::spawn(async move {
        while let Some(input) = in_rx.recv().await {
            if cmd_tx.send(input).is_err() || waker.notify().is_err() {
                return;
            }
        }
        let _ = cmd_tx.send(ShellInput::Close);
        let _ = waker.notify();
    });

    thread::Builder::new()
        .name("local shell".into())
        .spawn(move || {
            let status = run(pty, &poller, &cmd_rx, &ev_tx);
            let _ = ev_tx.blocking_send(ShellEvent::Exit(status));
        })?;

    Ok(Shell {
        input: in_tx,
        events: ev_rx,
    })
}

fn window_size(cols: u16, rows: u16) -> WindowSize {
    WindowSize {
        num_lines: rows,
        num_cols: cols,
        cell_width: 1,
        cell_height: 1,
    }
}

/// Pump bytes between the PTY and the channels until the shell exits, the tab closes or the
/// PTY breaks. Returns the exit code when the shell ended by itself.
fn run(
    mut pty: Pty,
    poller: &Arc<Poller>,
    commands: &mpsc::Receiver<ShellInput>,
    events: &tokio_mpsc::Sender<ShellEvent>,
) -> Option<u32> {
    let mut interest = Event::readable(READ_WRITE);
    // SAFETY: the PTY is deregistered below, before it drops at the end of this function.
    if unsafe { pty.register(poller, interest, PollMode::Level) }.is_err() {
        return None;
    }
    let mut pending: Vec<u8> = Vec::new();
    let mut ready = Events::new();
    let mut buf = vec![0u8; 16 * 1024];
    let status = 'run: loop {
        ready.clear();
        if let Err(e) = poller.wait(&mut ready, None) {
            if e.kind() == ErrorKind::Interrupted {
                continue;
            }
            break None;
        }
        loop {
            match commands.try_recv() {
                Ok(ShellInput::Data(d)) => pending.extend_from_slice(&d),
                Ok(ShellInput::Resize { cols, rows }) => pty.on_resize(window_size(cols, rows)),
                Ok(ShellInput::Signal(_)) => {}
                Ok(ShellInput::Close) | Err(TryRecvError::Disconnected) => break 'run None,
                Err(TryRecvError::Empty) => break,
            }
        }
        for event in ready.iter() {
            match event.key {
                CHILD => {
                    if let Some(ChildEvent::Exited(status)) = pty.next_child_event() {
                        let _ = read_burst(&mut pty, &mut buf, events, usize::MAX);
                        break 'run status
                            .and_then(|s| s.code())
                            .and_then(|c| u32::try_from(c).ok());
                    }
                }
                READ_WRITE if !event.is_interrupt() && event.readable => {
                    let alive = read_burst(&mut pty, &mut buf, events, READ_BURST);
                    if !alive.unwrap_or(false) {
                        break 'run None;
                    }
                }
                _ => {}
            }
        }
        if flush(&mut pty, &mut pending).is_err() {
            break None;
        }
        let want_write = !pending.is_empty();
        if want_write != interest.writable {
            interest.writable = want_write;
            if pty.reregister(poller, interest, PollMode::Level).is_err() {
                break None;
            }
        }
    };
    let _ = pty.deregister(poller);
    status
}

/// Forward up to `limit` bytes of output. `Ok(false)` when the receiver is gone. A hang-up
/// ends the read quietly: the child exit event follows.
fn read_burst(
    pty: &mut Pty,
    buf: &mut [u8],
    events: &tokio_mpsc::Sender<ShellEvent>,
    limit: usize,
) -> io::Result<bool> {
    let mut total = 0;
    while total < limit {
        match pty.reader().read(buf) {
            Ok(0) => break,
            Ok(n) => {
                total += n;
                if events
                    .blocking_send(ShellEvent::Data(buf[..n].to_vec()))
                    .is_err()
                {
                    return Ok(false);
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock) => break,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            #[cfg(unix)]
            Err(e) if e.raw_os_error() == Some(libc::EIO) => break,
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

/// Write as much of `pending` as the PTY takes now.
fn flush(pty: &mut Pty, pending: &mut Vec<u8>) -> io::Result<()> {
    while !pending.is_empty() {
        match pty.writer().write(pending) {
            Ok(0) => break,
            Ok(n) => {
                pending.drain(..n);
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
