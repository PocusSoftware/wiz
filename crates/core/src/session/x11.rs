//! X11 forwarding (`ssh -X`): graphical programs on the server show on the local X server
//! (XQuartz, VcXsrv, Xorg or XWayland). The server only learns a random cookie; it is
//! swapped for the real one from `~/.Xauthority` as each X connection comes in.

use std::io;
#[cfg(unix)]
use std::path::PathBuf;

use russh::ChannelOpenFailure;
use russh::client::{ChannelOpenHandle, Msg};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, copy_bidirectional};
use tokio::net::TcpStream;

const MIT: &[u8] = b"MIT-MAGIC-COOKIE-1";

/// The cookie the server gets instead of the real one.
pub(super) type Fake = [u8; 16];

pub(super) fn fake() -> Fake {
    let mut f = [0u8; 16];
    getrandom::fill(&mut f).expect("the system has a random source");
    f
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Where the local X server listens.
#[derive(Debug, PartialEq)]
enum Target {
    #[cfg(unix)]
    Unix(PathBuf),
    Tcp(String, u16),
}

/// A local X display: where to reach it, and its number for the cookie lookup.
#[derive(Debug, PartialEq)]
pub struct Display {
    target: Target,
    number: String,
}

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<S: AsyncRead + AsyncWrite + Unpin + Send> Stream for S {}

impl Display {
    async fn connect(&self) -> io::Result<Box<dyn Stream>> {
        Ok(match &self.target {
            #[cfg(unix)]
            Target::Unix(path) => Box::new(tokio::net::UnixStream::connect(path).await?),
            Target::Tcp(host, port) => Box::new(TcpStream::connect((host.as_str(), *port)).await?),
        })
    }
}

/// The local X display: `DISPLAY`, or where X servers listen by default when it is unset (an
/// app started from the Dock or the Start menu doesn't get it). `None` when there is none.
pub fn local_display() -> Option<Display> {
    match std::env::var("DISPLAY") {
        Ok(d) if !d.is_empty() => parse(&d),
        _ => default_display(),
    }
}

/// `:0`, `:0.0`, `host:1`, `unix:0`, or the socket path XQuartz sets
/// (`/private/tmp/com.apple.launchd.x/org.xquartz:0`).
fn parse(display: &str) -> Option<Display> {
    let (host, rest) = display.rsplit_once(':')?;
    let number = rest.split('.').next().unwrap_or_default();
    let n: u16 = number.parse().ok()?;
    let target = match host {
        #[cfg(unix)]
        h if h.starts_with('/') => Target::Unix(display.into()),
        #[cfg(unix)]
        "" | "unix" => Target::Unix(format!("/tmp/.X11-unix/X{n}").into()),
        #[cfg(windows)]
        "" => Target::Tcp("127.0.0.1".into(), 6000u16.checked_add(n)?),
        h => Target::Tcp(h.into(), 6000u16.checked_add(n)?),
    };
    Some(Display {
        target,
        number: number.into(),
    })
}

/// XQuartz's socket lives in a launchd folder: under `/private/var/run` on current macOS,
/// `/private/tmp` on older ones.
#[cfg(target_os = "macos")]
fn default_display() -> Option<Display> {
    ["/private/var/run", "/private/tmp"]
        .into_iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flatten()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("com.apple.launchd.")
        })
        .map(|e| e.path().join("org.xquartz:0"))
        .find(|p| p.exists())
        .and_then(|p| parse(&p.to_string_lossy()))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn default_display() -> Option<Display> {
    std::path::Path::new("/tmp/.X11-unix/X0")
        .exists()
        .then(|| parse(":0"))
        .flatten()
}

#[cfg(windows)]
fn default_display() -> Option<Display> {
    parse(":0")
}

/// The real MIT cookie for display `number` from the Xauthority file, if there is one. X
/// servers started without access control (VcXsrv's `-ac`) need none.
fn real_cookie(number: &str) -> Option<Vec<u8>> {
    let path = std::env::var_os("XAUTHORITY")
        .map(Into::into)
        .or_else(|| std::env::home_dir().map(|h| h.join(".Xauthority")))?;
    find_cookie(&std::fs::read(path).ok()?, number)
}

/// Entries are a family, then address, display number, auth name and data, each a big
/// endian u16 length and its bytes.
fn find_cookie(file: &[u8], number: &str) -> Option<Vec<u8>> {
    let mut rest = file;
    let mut take = |n: usize| -> Option<&[u8]> {
        let (a, b) = rest.split_at_checked(n)?;
        rest = b;
        Some(a)
    };
    loop {
        take(2)?;
        let mut field = || {
            let len = take(2)?;
            take(u16::from_be_bytes([len[0], len[1]]).into())
        };
        let (_address, n, name, data) = (field()?, field()?, field()?, field()?);
        if n == number.as_bytes() && name == MIT {
            return Some(data.to_vec());
        }
    }
}

/// The server opened an X11 channel: check it carries our fake cookie and pass it on to the
/// local X server with the real one. Refused for hosts not set to forward X11.
pub(super) fn open(fake: Option<Fake>, channel: russh::Channel<Msg>, reply: ChannelOpenHandle) {
    tokio::spawn(async move {
        let Some(fake) = fake else {
            return reply
                .reject(ChannelOpenFailure::AdministrativelyProhibited)
                .await;
        };
        let Some(display) = local_display() else {
            return reply.reject(ChannelOpenFailure::ConnectFailed).await;
        };
        let Ok(mut local) = display.connect().await else {
            return reply.reject(ChannelOpenFailure::ConnectFailed).await;
        };
        reply.accept().await;
        let mut remote = channel.into_stream();
        let real = real_cookie(&display.number);
        let Ok(setup) = swap_cookie(&mut remote, &fake, real.as_deref()).await else {
            return;
        };
        if local.write_all(&setup).await.is_ok() {
            let _ = copy_bidirectional(&mut remote, &mut local).await;
        }
    });
}

/// Read the X client's setup request and return it with `fake` replaced by `real` (or no
/// cookie at all). Anything but our fake cookie is refused.
async fn swap_cookie<S: AsyncRead + Unpin>(
    s: &mut S,
    fake: &[u8],
    real: Option<&[u8]>,
) -> io::Result<Vec<u8>> {
    let bad = || io::Error::new(io::ErrorKind::PermissionDenied, "wrong X11 cookie");
    let mut head = [0u8; 12];
    s.read_exact(&mut head).await?;
    let big = match head[0] {
        b'B' => true,
        b'l' => false,
        _ => return Err(bad()),
    };
    let get = |i: usize| {
        let b = [head[i], head[i + 1]];
        usize::from(if big {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        })
    };
    let pad = |n: usize| (n + 3) & !3;
    let (name_len, data_len) = (get(6), get(8));
    let mut body = vec![0u8; pad(name_len) + pad(data_len)];
    s.read_exact(&mut body).await?;
    let name = &body[..name_len];
    let data = &body[pad(name_len)..pad(name_len) + data_len];
    if name != MIT || data != fake {
        return Err(bad());
    }
    let (name, data) = real.map_or((&[][..], &[][..]), |c| (MIT, c));
    let put = |n: usize| {
        let n = u16::try_from(n).unwrap_or(u16::MAX);
        if big {
            n.to_be_bytes()
        } else {
            n.to_le_bytes()
        }
    };
    let mut out = head[..6].to_vec();
    out.extend(put(name.len()));
    out.extend(put(data.len()));
    out.extend(&head[10..]);
    for part in [name, data] {
        out.extend(part);
        out.resize(out.len() + pad(part.len()) - part.len(), 0);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(order: u8, name: &[u8], data: &[u8]) -> Vec<u8> {
        let le = |n: usize| (n as u16).to_le_bytes();
        let be = |n: usize| (n as u16).to_be_bytes();
        let put = |n| if order == b'B' { be(n) } else { le(n) };
        let mut v = vec![order, 0];
        v.extend(put(11));
        v.extend(put(0));
        v.extend(put(name.len()));
        v.extend(put(data.len()));
        v.extend([0, 0]);
        for part in [name, data] {
            v.extend(part);
            v.resize(v.len() + (4 - part.len() % 4) % 4, 0);
        }
        v
    }

    #[tokio::test]
    async fn the_fake_cookie_is_swapped_for_the_real_one() {
        let (fake, real) = ([7u8; 16], [9u8; 16]);
        for order in *b"Bl" {
            let sent = setup(order, MIT, &fake);
            let out = swap_cookie(&mut sent.as_slice(), &fake, Some(&real))
                .await
                .unwrap();
            assert_eq!(out, setup(order, MIT, &real));
            let out = swap_cookie(&mut sent.as_slice(), &fake, None)
                .await
                .unwrap();
            assert_eq!(out, setup(order, b"", b""));
        }
        let wrong = setup(b'l', MIT, &[1u8; 16]);
        assert!(
            swap_cookie(&mut wrong.as_slice(), &fake, None)
                .await
                .is_err()
        );
        let none = setup(b'l', b"", b"");
        assert!(
            swap_cookie(&mut none.as_slice(), &fake, None)
                .await
                .is_err()
        );
    }

    #[test]
    fn cookies_are_found_by_display_number() {
        let entry = |n: &[u8], name: &[u8], data: &[u8]| {
            let mut v = vec![1, 0];
            for f in [&b"host"[..], n, name, data] {
                v.extend((f.len() as u16).to_be_bytes());
                v.extend(f);
            }
            v
        };
        let mut file = entry(b"0", b"XDM-AUTHORIZATION-1", b"x");
        file.extend(entry(b"1", MIT, b"one"));
        file.extend(entry(b"0", MIT, b"zero"));
        assert_eq!(find_cookie(&file, "0").as_deref(), Some(&b"zero"[..]));
        assert_eq!(find_cookie(&file, "1").as_deref(), Some(&b"one"[..]));
        assert_eq!(find_cookie(&file, "2"), None);
        assert_eq!(find_cookie(&file[..5], "0"), None);
    }

    #[test]
    fn displays() {
        assert_eq!(
            parse("example.com:2.0"),
            Some(Display {
                target: Target::Tcp("example.com".into(), 6002),
                number: "2".into()
            })
        );
        assert_eq!(parse("nonsense"), None);
        assert_eq!(parse(":x"), None);
        #[cfg(unix)]
        {
            let unix = |p: &str, n: &str| {
                Some(Display {
                    target: Target::Unix(p.into()),
                    number: n.into(),
                })
            };
            assert_eq!(parse(":0"), unix("/tmp/.X11-unix/X0", "0"));
            assert_eq!(parse("unix:1.0"), unix("/tmp/.X11-unix/X1", "1"));
            let xquartz = "/private/tmp/com.apple.launchd.abc/org.xquartz:0";
            assert_eq!(parse(xquartz), unix(xquartz, "0"));
        }
    }
}
