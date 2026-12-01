//! A VNC (RFB 3.8) client: shows a remote desktop and sends it keys, mouse and clipboard
//! text. Only what Xvnc on the user's own socket needs: no login, ZRLE, CopyRect and Raw
//! updates, and resizing the desktop to the window.

use std::sync::{Arc, Mutex};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::sync::mpsc;

use super::zrle::Zrle;
use crate::{Error, Result, locked};

const RAW: i32 = 0;
const COPY_RECT: i32 = 1;
const ZRLE: i32 = 16;
const DESKTOP_SIZE: i32 = -223;
const LAST_RECT: i32 = -224;
const EXTENDED_DESKTOP_SIZE: i32 = -308;
/// Clipboard text above this is dropped rather than read into memory.
const MAX_CLIPBOARD: u32 = 10 * 1024 * 1024;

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

pub struct Desktop {
    pub name: String,
    pub frame: Arc<Mutex<Frame>>,
    pub input: mpsc::Sender<Input>,
    pub events: mpsc::Receiver<Event>,
}

/// One screen of the desktop, as `ExtendedDesktopSize` reports it; resizing names them.
#[derive(Debug, Clone, Copy)]
struct Screen {
    id: u32,
    flags: u32,
}

fn bad(what: &str) -> Error {
    Error::Desktop(format!("the desktop sent {what}"))
}

/// Log in to the VNC server on `stream` and start showing its desktop.
pub async fn connect<S>(stream: S) -> Result<Desktop>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut r, mut w) = tokio::io::split(stream);
    let mut version = [0u8; 12];
    r.read_exact(&mut version).await?;
    if !version.starts_with(b"RFB 003.") {
        return Err(bad("no VNC greeting"));
    }
    w.write_all(b"RFB 003.008\n").await?;
    let n = r.read_u8().await?;
    if n == 0 {
        return Err(Error::Desktop(reason(&mut r).await?));
    }
    let mut types = vec![0u8; n.into()];
    r.read_exact(&mut types).await?;
    if !types.contains(&1) {
        return Err(Error::Desktop(
            "the desktop wants a password; Wiz only opens desktops it started itself".into(),
        ));
    }
    w.write_all(&[1]).await?;
    if r.read_u32().await? != 0 {
        return Err(Error::Desktop(reason(&mut r).await?));
    }
    // Shared, so a second window on the same desktop doesn't close the first.
    w.write_all(&[1]).await?;
    let (width, height) = (r.read_u16().await?, r.read_u16().await?);
    let mut format = [0u8; 16];
    r.read_exact(&mut format).await?;
    let len = r.read_u32().await?.min(4096);
    let mut name = vec![0u8; len as usize];
    r.read_exact(&mut name).await?;

    w.write_all(&set_pixel_format()).await?;
    w.write_all(&set_encodings(&[
        ZRLE,
        COPY_RECT,
        RAW,
        EXTENDED_DESKTOP_SIZE,
        DESKTOP_SIZE,
        LAST_RECT,
    ]))
    .await?;
    w.write_all(&update_request(false, width, height)).await?;

    let frame = Arc::new(Mutex::new(Frame::default()));
    locked(&frame).resize(width.into(), height.into());
    let screens = Arc::new(Mutex::new(Vec::new()));
    let (input, input_rx) = mpsc::channel(256);
    let (events_tx, events) = mpsc::channel(64);
    let (requests, requests_rx) = mpsc::channel(4);
    tokio::spawn(write_loop(w, input_rx, requests_rx, screens.clone()));
    let (f, done) = (frame.clone(), events_tx.clone());
    tokio::spawn(async move {
        let end = tokio::select! {
            r = read_loop(r, &f, &events_tx, &requests, &screens) => r.err().map(|e| e.to_string()),
            () = done.closed() => return,
        };
        let _ = done.send(Event::Closed(end)).await;
    });
    Ok(Desktop {
        name: String::from_utf8_lossy(&name).into_owned(),
        frame,
        input,
        events,
    })
}

async fn reason<R: AsyncRead + Unpin>(r: &mut R) -> Result<String> {
    let len = r.read_u32().await?.min(4096);
    let mut text = vec![0u8; len as usize];
    r.read_exact(&mut text).await?;
    Ok(String::from_utf8_lossy(&text).into_owned())
}

/// 32 bits per pixel, little endian, red in bits 16-23: blue, green, red, unused in memory,
/// which is the BGRA order the window draws.
fn set_pixel_format() -> Vec<u8> {
    let mut m = vec![0, 0, 0, 0, 32, 24, 0, 1];
    for max in [255u16; 3] {
        m.extend(max.to_be_bytes());
    }
    m.extend([16, 8, 0, 0, 0, 0]);
    m
}

fn set_encodings(encodings: &[i32]) -> Vec<u8> {
    let mut m = vec![2, 0];
    m.extend(u16::try_from(encodings.len()).unwrap_or(0).to_be_bytes());
    for e in encodings {
        m.extend(e.to_be_bytes());
    }
    m
}

fn update_request(incremental: bool, width: u16, height: u16) -> Vec<u8> {
    let mut m = vec![3, u8::from(incremental), 0, 0, 0, 0];
    m.extend(width.to_be_bytes());
    m.extend(height.to_be_bytes());
    m
}

/// A message for `input`, or `None` when it can't be sent (resizing a server that never
/// said it can).
fn encode(input: &Input, screens: &[Screen]) -> Option<Vec<u8>> {
    let mut m = Vec::new();
    match input {
        Input::Key { keysym, down } => {
            m.extend([4, u8::from(*down), 0, 0]);
            m.extend(keysym.to_be_bytes());
        }
        Input::Pointer { x, y, buttons } => {
            m.extend([5, *buttons]);
            m.extend(x.to_be_bytes());
            m.extend(y.to_be_bytes());
        }
        Input::Clipboard(text) => {
            // Plain VNC clipboard text is Latin-1.
            let latin1: Vec<u8> = text
                .chars()
                .map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))
                .collect();
            m.extend([6, 0, 0, 0]);
            m.extend(u32::try_from(latin1.len()).ok()?.to_be_bytes());
            m.extend(latin1);
        }
        Input::Resize { width, height } => {
            let screen = screens.first()?;
            m.extend([251, 0]);
            m.extend(width.to_be_bytes());
            m.extend(height.to_be_bytes());
            m.extend([1, 0]);
            m.extend(screen.id.to_be_bytes());
            m.extend([0, 0, 0, 0]);
            m.extend(width.to_be_bytes());
            m.extend(height.to_be_bytes());
            m.extend(screen.flags.to_be_bytes());
        }
    }
    Some(m)
}

async fn write_loop<W: AsyncWrite + Unpin>(
    mut w: WriteHalf<W>,
    mut input: mpsc::Receiver<Input>,
    mut requests: mpsc::Receiver<Vec<u8>>,
    screens: Arc<Mutex<Vec<Screen>>>,
) {
    loop {
        let message = tokio::select! {
            i = input.recv() => match i {
                Some(i) => encode(&i, &locked(&screens)),
                None => return,
            },
            Some(r) = requests.recv() => Some(r),
        };
        if let Some(m) = message
            && w.write_all(&m).await.is_err()
        {
            return;
        }
    }
}

async fn read_loop<R: AsyncRead + Unpin>(
    mut r: ReadHalf<R>,
    frame: &Mutex<Frame>,
    events: &mpsc::Sender<Event>,
    requests: &mpsc::Sender<Vec<u8>>,
    screens: &Mutex<Vec<Screen>>,
) -> Result<()> {
    let mut zrle = Zrle::new();
    loop {
        match r.read_u8().await? {
            0 => {
                r.read_u8().await?;
                let rects = r.read_u16().await?;
                for _ in 0..rects {
                    if !rect(&mut r, frame, &mut zrle, screens).await? {
                        break;
                    }
                }
                // Dropped when the window is behind: it reads the latest frame anyway.
                let _ = events.try_send(Event::Frame);
                let (w, h) = {
                    let f = locked(frame);
                    (f.width, f.height)
                };
                let (w, h) = (
                    u16::try_from(w).unwrap_or(u16::MAX),
                    u16::try_from(h).unwrap_or(u16::MAX),
                );
                if requests.send(update_request(true, w, h)).await.is_err() {
                    return Ok(());
                }
            }
            1 => {
                let mut head = [0u8; 5];
                r.read_exact(&mut head).await?;
                let n = u16::from_be_bytes([head[3], head[4]]);
                skip(&mut r, usize::from(n) * 6).await?;
            }
            2 => {
                let _ = events.try_send(Event::Bell);
            }
            3 => {
                skip(&mut r, 3).await?;
                let len = r.read_u32().await?;
                if len > MAX_CLIPBOARD {
                    return Err(bad("a clipboard too large to take"));
                }
                let mut text = vec![0u8; len as usize];
                r.read_exact(&mut text).await?;
                let text = text.into_iter().map(char::from).collect();
                let _ = events.send(Event::Clipboard(text)).await;
            }
            _ => return Err(bad("a message Wiz doesn't know")),
        }
    }
}

async fn skip<R: AsyncRead + Unpin>(r: &mut R, n: usize) -> Result<()> {
    let mut buf = vec![0u8; n];
    r.read_exact(&mut buf).await?;
    Ok(())
}

/// Apply one rectangle of an update. False at the marker for the last one.
async fn rect<R: AsyncRead + Unpin>(
    r: &mut R,
    frame: &Mutex<Frame>,
    zrle: &mut Zrle,
    screens: &Mutex<Vec<Screen>>,
) -> Result<bool> {
    let mut head = [0u8; 12];
    r.read_exact(&mut head).await?;
    let at = |i: usize| usize::from(u16::from_be_bytes([head[i], head[i + 1]]));
    let (x, y, w, h) = (at(0), at(2), at(4), at(6));
    let encoding = i32::from_be_bytes([head[8], head[9], head[10], head[11]]);
    match encoding {
        RAW => {
            let mut px = vec![0u8; w * h * 4];
            r.read_exact(&mut px).await?;
            for p in px.chunks_mut(4) {
                p[3] = 255;
            }
            locked(frame).put(x, y, w, h, &px);
        }
        COPY_RECT => {
            let (sx, sy) = (r.read_u16().await?, r.read_u16().await?);
            locked(frame).copy(sx.into(), sy.into(), x, y, w, h);
        }
        ZRLE => {
            let len = r.read_u32().await?;
            let mut data = vec![0u8; len as usize];
            r.read_exact(&mut data).await?;
            let px = zrle.decode(&data, w, h).map_err(|e| bad(&e))?;
            locked(frame).put(x, y, w, h, &px);
        }
        DESKTOP_SIZE => locked(frame).resize(w, h),
        EXTENDED_DESKTOP_SIZE => {
            let n = r.read_u8().await?;
            skip(r, 3).await?;
            let mut list = Vec::new();
            for _ in 0..n {
                let mut s = [0u8; 16];
                r.read_exact(&mut s).await?;
                list.push(Screen {
                    id: u32::from_be_bytes([s[0], s[1], s[2], s[3]]),
                    flags: u32::from_be_bytes([s[12], s[13], s[14], s[15]]),
                });
            }
            *locked(screens) = list;
            // `y` is the status: anything else is a refused resize, the size stays.
            if y == 0 {
                locked(frame).resize(w, h);
            }
        }
        LAST_RECT => return Ok(false),
        _ => return Err(bad("an update in an encoding Wiz didn't ask for")),
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use tokio::io::duplex;

    use super::*;

    /// The server side of a handshake for a 4x2 desktop named "test".
    async fn greet<S: AsyncRead + AsyncWrite + Unpin>(s: &mut S) {
        s.write_all(b"RFB 003.008\n").await.unwrap();
        let mut v = [0u8; 12];
        s.read_exact(&mut v).await.unwrap();
        assert_eq!(&v, b"RFB 003.008\n");
        s.write_all(&[1, 1]).await.unwrap();
        assert_eq!(s.read_u8().await.unwrap(), 1);
        s.write_all(&0u32.to_be_bytes()).await.unwrap();
        assert_eq!(s.read_u8().await.unwrap(), 1, "shared");
        let mut init = vec![0, 4, 0, 2];
        init.extend([0u8; 16]);
        init.extend(4u32.to_be_bytes());
        init.extend(b"test");
        s.write_all(&init).await.unwrap();
        let mut format = [0u8; 20];
        s.read_exact(&mut format).await.unwrap();
        assert_eq!(format[..8], [0, 0, 0, 0, 32, 24, 0, 1]);
        let mut head = [0u8; 4];
        s.read_exact(&mut head).await.unwrap();
        let n = u16::from_be_bytes([head[2], head[3]]);
        skip(s, usize::from(n) * 4).await.unwrap();
        let mut request = [0u8; 10];
        s.read_exact(&mut request).await.unwrap();
        assert_eq!(request, [3, 0, 0, 0, 0, 0, 0, 4, 0, 2]);
    }

    fn rect_head(x: u16, y: u16, w: u16, h: u16, encoding: i32) -> Vec<u8> {
        let mut m = Vec::new();
        for v in [x, y, w, h] {
            m.extend(v.to_be_bytes());
        }
        m.extend(encoding.to_be_bytes());
        m
    }

    #[tokio::test]
    async fn draws_updates_and_sends_input() {
        let (client, mut server) = duplex(1 << 16);
        let (desk, ()) = tokio::join!(connect(client), greet(&mut server));
        let mut desk = desk.unwrap();
        assert_eq!(desk.name, "test");

        // A raw 1x1 red pixel at (1, 0), then copy it to (3, 1).
        let mut update = vec![0, 0, 0, 2];
        update.extend(rect_head(1, 0, 1, 1, RAW));
        update.extend([0, 0, 255, 0]);
        update.extend(rect_head(3, 1, 1, 1, COPY_RECT));
        update.extend([0, 1, 0, 0]);
        server.write_all(&update).await.unwrap();
        assert_eq!(desk.events.recv().await, Some(Event::Frame));
        {
            let f = locked(&desk.frame);
            let px = |x: usize, y: usize| &f.pixels[(y * 4 + x) * 4..(y * 4 + x) * 4 + 4];
            assert_eq!(px(1, 0), [0, 0, 255, 255]);
            assert_eq!(px(3, 1), [0, 0, 255, 255]);
            assert_eq!(px(0, 0), [0, 0, 0, 0]);
        }
        let mut request = [0u8; 10];
        server.read_exact(&mut request).await.unwrap();
        assert_eq!(request[..2], [3, 1], "incremental after an update");

        desk.input
            .send(Input::Key {
                keysym: 0x61,
                down: true,
            })
            .await
            .unwrap();
        desk.input
            .send(Input::Pointer {
                x: 2,
                y: 1,
                buttons: 1,
            })
            .await
            .unwrap();
        desk.input
            .send(Input::Clipboard("hé€".into()))
            .await
            .unwrap();
        let mut sent = [0u8; 8 + 6 + 11];
        server.read_exact(&mut sent).await.unwrap();
        assert_eq!(sent[..8], [4, 1, 0, 0, 0, 0, 0, 0x61]);
        assert_eq!(sent[8..14], [5, 1, 0, 2, 0, 1]);
        assert_eq!(sent[14..], [6, 0, 0, 0, 0, 0, 0, 3, b'h', 0xe9, b'?']);

        // Resizing needs the server's screen list first.
        let mut resize = vec![0, 0, 0, 1];
        resize.extend(rect_head(0, 0, 6, 3, EXTENDED_DESKTOP_SIZE));
        resize.extend([1, 0, 0, 0]);
        resize.extend(7u32.to_be_bytes());
        resize.extend([0, 0, 0, 0, 0, 6, 0, 3]);
        resize.extend(0u32.to_be_bytes());
        server.write_all(&resize).await.unwrap();
        assert_eq!(desk.events.recv().await, Some(Event::Frame));
        assert_eq!(locked(&desk.frame).width, 6);
        server.read_exact(&mut request).await.unwrap();
        desk.input
            .send(Input::Resize {
                width: 800,
                height: 600,
            })
            .await
            .unwrap();
        let mut set = [0u8; 24];
        server.read_exact(&mut set).await.unwrap();
        assert_eq!(set[..8], [251, 0, 3, 32, 2, 88, 1, 0]);
        assert_eq!(set[8..12], 7u32.to_be_bytes());

        server
            .write_all(&[3, 0, 0, 0, 0, 0, 0, 2, b'h', 0xe9])
            .await
            .unwrap();
        assert_eq!(
            desk.events.recv().await,
            Some(Event::Clipboard("hé".into()))
        );
        drop(server);
        assert!(matches!(desk.events.recv().await, Some(Event::Closed(_))));
    }

    #[tokio::test]
    async fn a_desktop_with_a_password_is_refused() {
        let (client, mut server) = duplex(1024);
        let serve = async {
            server.write_all(b"RFB 003.008\n").await.unwrap();
            let mut v = [0u8; 12];
            server.read_exact(&mut v).await.unwrap();
            server.write_all(&[1, 2]).await.unwrap();
        };
        let (r, ()) = tokio::join!(connect(client), serve);
        let e = r.err().unwrap().to_string();
        assert!(e.contains("password"), "{e}");
    }
}
