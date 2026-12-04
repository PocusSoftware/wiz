//! Remote desktops. On Linux servers Wiz starts TigerVNC's `Xvnc` with the user's window
//! manager, listening only on a Unix socket only the user can open, and shows it through the
//! SSH connection: no port is opened and no VNC password is needed. Other machines (Windows,
//! xrdp) are reached over RDP.

mod certs;
mod keys;
mod rdp;
mod rfb;
mod zrle;

pub use certs::CertVerifier;
pub use keys::keysym;
pub use rdp::connect as connect_rdp;

use std::sync::{Arc, Mutex};

use tokio::sync::mpsc;

use crate::process::shell_quote;
use crate::session::Connection;
use crate::{Error, Result};

/// What the server drew last: BGRA pixels, top row first.
#[derive(Debug, Default)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
    /// Bumped on every change, so the window knows when to draw it again.
    pub serial: u64,
}

impl Frame {
    fn resize(&mut self, width: usize, height: usize) {
        if (width, height) != (self.width, self.height) {
            (self.width, self.height) = (width, height);
            self.pixels = vec![0; width * height * 4];
            self.serial += 1;
        }
    }

    /// Copy `src` (BGRA, `w` wide) to `x`, `y`, clipped to the frame.
    fn put(&mut self, x: usize, y: usize, w: usize, h: usize, src: &[u8]) {
        let cols = w.min(self.width.saturating_sub(x));
        for row in 0..h.min(self.height.saturating_sub(y)) {
            let to = ((y + row) * self.width + x) * 4;
            let from = row * w * 4;
            self.pixels[to..to + cols * 4].copy_from_slice(&src[from..from + cols * 4]);
        }
        self.serial += 1;
    }

    fn copy(&mut self, sx: usize, sy: usize, x: usize, y: usize, w: usize, h: usize) {
        if sx + w > self.width || sy + h > self.height {
            return;
        }
        let mut block = Vec::with_capacity(w * h * 4);
        for row in sy..sy + h {
            let at = (row * self.width + sx) * 4;
            block.extend_from_slice(&self.pixels[at..at + w * 4]);
        }
        self.put(x, y, w, h, &block);
    }
}

/// What the window sends to the desktop.
#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    Key {
        keysym: u32,
        down: bool,
    },
    /// `buttons`: bit 0 left, 1 middle, 2 right, 3 and 4 wheel up and down.
    Pointer {
        x: u16,
        y: u16,
        buttons: u8,
    },
    Clipboard(String),
    /// Ask the server to make the desktop this size.
    Resize {
        width: u16,
        height: u16,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The frame changed.
    Frame,
    Clipboard(String),
    Bell,
    /// The connection ended, with the reason if it failed.
    Closed(Option<String>),
}

/// How much picture a desktop asks the server for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Quality {
    /// Full color and the server's own look.
    #[default]
    Full,
    /// 16 bit color, and on RDP no wallpaper, themes, animations or smoothed fonts: far less
    /// to send over a slow link.
    Fast,
}

impl Quality {
    /// Bytes of one pixel in a raw VNC update.
    fn raw_size(self) -> usize {
        match self {
            Self::Full => 4,
            Self::Fast => 2,
        }
    }

    /// Bytes of one pixel in a ZRLE tile, where 32 bit pixels drop their unused byte.
    fn compact_size(self) -> usize {
        match self {
            Self::Full => 3,
            Self::Fast => 2,
        }
    }

    /// A VNC pixel, in the format `rfb` asked for, as opaque BGRA.
    fn to_bgra(self, p: &[u8]) -> [u8; 4] {
        match self {
            Self::Full => [p[0], p[1], p[2], 255],
            Self::Fast => {
                let v = u16::from_le_bytes([p[0], p[1]]);
                // Widen 5 and 6 bit channels to 8 so white stays white.
                let wide = |c: u16, bits: u32| {
                    let c = c as u8;
                    (c << (8 - bits)) | (c >> (2 * bits - 8))
                };
                [
                    wide(v & 31, 5),
                    wide((v >> 5) & 63, 6),
                    wide(v >> 11, 5),
                    255,
                ]
            }
        }
    }
}

pub struct Desktop {
    pub name: String,
    pub frame: Arc<Mutex<Frame>>,
    pub input: mpsc::Sender<Input>,
    pub events: mpsc::Receiver<Event>,
}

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
/// other users on the server can't reach the display either. Starts run one at a time: two
/// at once would both start an Xvnc, and only the second would be known to `stop`. The lock
/// names its holder, so one left by a start that was cut off doesn't hold up the next.
fn start_script(width: u16, height: u16) -> String {
    let sessions = SESSIONS.join(" ");
    format!(
        r#"dir="$HOME/.cache/wiz-desktop"
mkdir -p "$dir" && chmod 700 "$dir" || exit 1
lock="$dir/lock"
i=0
until mkdir "$lock" 2>/dev/null; do
  holder=$(cat "$lock/pid" 2>/dev/null)
  if [ -n "$holder" ] && ! kill -0 "$holder" 2>/dev/null; then rm -rf "$lock"; continue; fi
  [ $i -ge 150 ] && break
  sleep 0.1; i=$((i+1))
done
echo $$ >"$lock/pid"
trap 'rm -rf "$lock"' EXIT
trap 'exit 1' HUP INT TERM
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

/// Ends Xvnc, which takes the window manager and its programs along: the one in the pid
/// file, and any other of the user's on the same socket that an older Wiz lost track of.
/// Waits for them to go, so a start right after doesn't find one still running.
const STOP_SCRIPT: &str = r#"dir="$HOME/.cache/wiz-desktop"
pids=$(cat "$dir/pid" 2>/dev/null)
command -v pgrep >/dev/null 2>&1 &&
  pids="$pids $(pgrep -u "$(id -u)" -f "Xvnc .*-rfbunixpath $dir/vnc.sock")"
for pid in $pids; do kill "$pid" 2>/dev/null; done
i=0
for pid in $pids; do
  while kill -0 "$pid" 2>/dev/null && [ $i -lt 30 ]; do sleep 0.1; i=$((i+1)); done
  kill -9 "$pid" 2>/dev/null
done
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
pub async fn open(conn: &Connection, socket: &str, quality: Quality) -> Result<Desktop> {
    rfb::connect(conn.open_socket(socket).await?, quality).await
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
