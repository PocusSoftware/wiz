//! Remote desktops on Linux servers: Wiz starts TigerVNC's `Xvnc` with the user's window
//! manager on the server, listening only on a Unix socket only the user can open, and shows
//! it through the SSH connection. No port is opened and no VNC password is needed.

mod keys;
mod rfb;
mod zrle;

pub use keys::keysym;
pub use rfb::{Desktop, Event, Frame, Input};

use crate::process::shell_quote;
use crate::session::Connection;
use crate::{Error, Result};

/// Sessions tried in order when the user has no `~/.xsession`: desktops first, then small
/// window managers, then a lone terminal.
const SESSIONS: &[&str] = &[
    "startxfce4",
    "startlxqt",
    "startlxde",
    "mate-session",
    "openbox-session",
    "i3",
    "awesome",
    "bspwm",
    "herbstluftwm",
    "fluxbox",
    "icewm-session",
    "jwm",
    "dwm",
    "twm",
    "xterm",
];

/// The shell script that finds or starts the desktop and prints its socket. `Xvnc` gets
/// `-rfbport -1` (it would otherwise also listen on TCP, unprotected) and an X cookie, so
/// other users on the server can't reach the display either.
fn start_script(width: u16, height: u16) -> String {
    let sessions = SESSIONS.join(" ");
    format!(
        r#"dir="$HOME/.cache/wiz-desktop"
mkdir -p "$dir" && chmod 700 "$dir" || exit 1
sock="$dir/vnc.sock"
if [ -S "$sock" ] && [ -f "$dir/pid" ] && kill -0 "$(cat "$dir/pid")" 2>/dev/null; then
  echo "running $sock"; exit 0
fi
command -v Xvnc >/dev/null 2>&1 || {{ echo "missing Xvnc"; exit 0; }}
command -v xauth >/dev/null 2>&1 || {{ echo "missing xauth"; exit 0; }}
session=""
if [ -x "$HOME/.xsession" ]; then session="$HOME/.xsession"
elif [ -f "$HOME/.xsession" ]; then session="sh $HOME/.xsession"
else
  for c in {sessions}; do
    if command -v "$c" >/dev/null 2>&1; then session="$c"; break; fi
  done
fi
[ -n "$session" ] || {{ echo "missing session"; exit 0; }}
n=20
while [ -e "/tmp/.X$n-lock" ] || [ -e "/tmp/.X11-unix/X$n" ]; do n=$((n+1)); done
rm -f "$sock" "$dir/Xauthority"
cookie=$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')
xauth -q -f "$dir/Xauthority" add ":$n" . "$cookie" || exit 1
nohup Xvnc ":$n" -auth "$dir/Xauthority" -rfbunixpath "$sock" -rfbunixmode 0600 \
  -rfbport -1 -nolisten tcp -SecurityTypes None -AlwaysShared \
  -geometry {width}x{height} -depth 24 >"$dir/xvnc.log" 2>&1 </dev/null &
echo $! >"$dir/pid"
i=0
while [ ! -S "$sock" ] && [ $i -lt 100 ]; do sleep 0.1; i=$((i+1)); done
[ -S "$sock" ] || {{ echo "failed"; tail -n 3 "$dir/xvnc.log"; exit 0; }}
command -v dbus-launch >/dev/null 2>&1 && session="dbus-launch --exit-with-session $session"
DISPLAY=":$n" XAUTHORITY="$dir/Xauthority" nohup sh -c "$session" >"$dir/session.log" 2>&1 </dev/null &
echo "started $sock""#
    )
}

/// Ends Xvnc, which takes the window manager and its programs along. Waits for it to go,
/// so a start right after doesn't find it still running.
const STOP_SCRIPT: &str = r#"dir="$HOME/.cache/wiz-desktop"
if [ -f "$dir/pid" ]; then
  pid=$(cat "$dir/pid"); kill "$pid" 2>/dev/null; i=0
  while kill -0 "$pid" 2>/dev/null && [ $i -lt 30 ]; do sleep 0.1; i=$((i+1)); done
  kill -9 "$pid" 2>/dev/null
fi
rm -f "$dir/pid" "$dir/vnc.sock" "$dir/Xauthority""#;

/// `script` run by `sh`: the login shell may be one that doesn't speak it, like fish.
fn in_sh(script: &str) -> String {
    format!("sh -c {}", shell_quote(script))
}

/// The socket of the user's desktop on the server, started at `width` x `height` if it isn't
/// running yet.
pub async fn start(conn: &Connection, width: u16, height: u16) -> Result<String> {
    let out = conn
        .exec(&in_sh(&start_script(width, height)))
        .await?
        .stdout_str();
    parse_start(&out)
}

fn parse_start(out: &str) -> Result<String> {
    let mut lines = out.lines();
    let first = lines.next().unwrap_or_default().trim();
    let (word, rest) = first.split_once(' ').unwrap_or((first, ""));
    match (word, rest) {
        ("running" | "started", sock) if sock.starts_with('/') => Ok(sock.into()),
        ("missing", "Xvnc") => Err(Error::Desktop(
            "Xvnc isn't installed on the server. Install tigervnc-standalone-server (Debian, \
             Ubuntu), tigervnc-server (Fedora) or tigervnc (Arch, Alpine)."
                .into(),
        )),
        ("missing", "xauth") => Err(Error::Desktop(
            "xauth isn't installed on the server. Install the xauth package.".into(),
        )),
        ("missing", "session") => Err(Error::Desktop(
            "no window manager found on the server. Install one, like openbox, i3 or xfce4, \
             or start yours from ~/.xsession."
                .into(),
        )),
        _ => {
            let log: Vec<&str> = lines.collect();
            Err(Error::Desktop(format!(
                "the desktop didn't start: {}",
                if log.is_empty() {
                    first.into()
                } else {
                    log.join(" ")
                }
            )))
        }
    }
}

/// End the user's desktop on the server, with everything open on it.
pub async fn stop(conn: &Connection) -> Result<()> {
    conn.exec(&in_sh(STOP_SCRIPT)).await?;
    Ok(())
}

/// Show the desktop listening on `socket`.
pub async fn open(conn: &Connection, socket: &str) -> Result<Desktop> {
    rfb::connect(conn.open_socket(socket).await?).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_answers() {
        assert_eq!(
            parse_start("started /home/u/.cache/wiz-desktop/vnc.sock\n").unwrap(),
            "/home/u/.cache/wiz-desktop/vnc.sock"
        );
        assert!(parse_start("running /s\n").is_ok());
        let e = |out: &str| parse_start(out).unwrap_err().to_string();
        assert!(e("missing Xvnc\n").contains("tigervnc-standalone-server"));
        assert!(e("missing xauth\n").contains("xauth"));
        assert!(e("missing session\n").contains("window manager"));
        assert!(e("failed\nbad depth\n").contains("bad depth"));
        assert!(e("").contains("didn't start"));
        // Never a relative path from a confused shell.
        assert!(parse_start("started vnc.sock").is_err());
    }

    #[test]
    fn the_server_never_listens_on_tcp_or_without_a_cookie() {
        let s = start_script(1280, 800);
        assert!(s.contains("-rfbport -1"));
        assert!(s.contains("-nolisten tcp"));
        assert!(s.contains("-auth \"$dir/Xauthority\""));
        assert!(s.contains("-rfbunixmode 0600"));
        assert!(s.contains("-geometry 1280x800"));
    }
}
