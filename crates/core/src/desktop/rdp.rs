//! An RDP client on IronRDP: logs in over TLS (with NLA where the server asks for it), keeps
//! the desktop in a `Frame` and sends keys and the mouse, like the VNC client does.

mod clipboard;
mod input;

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ironrdp_cliprdr::CliprdrClient;
use ironrdp_connector::connection_activation::{
    ConnectionActivationFactory, ConnectionActivationState,
};
use ironrdp_connector::sspi::generator::NetworkRequest;
use ironrdp_connector::{
    AudioPlaybackMode, BitmapConfig, ClientConnector, Config, ConnectionOutcome, ConnectorError,
    ConnectorErrorKind, ConnectorResult, Credentials, DesktopSize,
};
use ironrdp_displaycontrol::client::DisplayControlClient;
use ironrdp_dvc::DrdynvcClient;
use ironrdp_graphics::image_processing::PixelFormat;
use ironrdp_input::Database;
use ironrdp_pdu::WriteBuf;
use ironrdp_pdu::gcc::{ConnectionType, KeyboardType, RdpVersion};
use ironrdp_pdu::geometry::InclusiveRectangle;
use ironrdp_pdu::rdp::capability_sets::{BitmapCodecs, MajorPlatformType, RailSupportLevel};
use ironrdp_pdu::rdp::client_info::{PerformanceFlags, TimezoneInfo};
use ironrdp_session::image::DecodedImage;
use ironrdp_session::{
    ActiveStage, ActiveStageBuilder, ActiveStageOutput, GracefulDisconnectReason,
};
use ironrdp_tokio::{FramedWrite as _, NetworkClient, TokioFramed};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::Instant;

use self::clipboard::Clipboard;
use self::input::Controls;
use super::certs::CertVerifier;
use super::{Desktop, Event, Frame, Input, Quality};
use crate::config::Host;
use crate::secrets::Secret;
use crate::session::Connection;
use crate::{Error, Result, locked};

/// Blue, green, red and an opaque byte: the order `Frame` keeps.
const FORMAT: PixelFormat = PixelFormat::BgrX32;

#[cfg(target_os = "macos")]
const PLATFORM: MajorPlatformType = MajorPlatformType::MACINTOSH;
#[cfg(windows)]
const PLATFORM: MajorPlatformType = MajorPlatformType::WINDOWS;
#[cfg(not(any(target_os = "macos", windows)))]
const PLATFORM: MajorPlatformType = MajorPlatformType::UNIX;

/// How long the tab's size must stay put before the server is asked to change the desktop's.
const RESIZE_DELAY: Duration = Duration::from_millis(300);

/// Log in to the RDP server `host` as its user with `password`, directly or through `via`
/// (its last jump host), and start showing its desktop at `width` x `height` and `quality`.
/// A certificate no authority vouches for goes through `certs`.
pub async fn connect(
    host: &Host,
    via: Option<&Connection>,
    password: &Secret,
    size: (u16, u16),
    quality: Quality,
    certs: CertVerifier,
) -> Result<Desktop> {
    match via {
        Some(conn) => {
            let stream = conn.open_tcp(&host.host, host.port).await?;
            log_in(
                stream,
                host.clone(),
                password.reveal().as_str().to_owned(),
                size,
                quality,
                certs,
            )
            .await
        }
        None => {
            let stream = TcpStream::connect((host.host.as_str(), host.port)).await?;
            log_in(
                stream,
                host.clone(),
                password.reveal().as_str().to_owned(),
                size,
                quality,
                certs,
            )
            .await
        }
    }
}

async fn log_in<S>(
    stream: S,
    host: Host,
    password: String,
    size: (u16, u16),
    quality: Quality,
    certs: CertVerifier,
) -> Result<Desktop>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + Sync + 'static,
{
    let handle = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        handle.block_on(log_in_blocking(
            stream, host, password, size, quality, certs,
        ))
    })
    .await
    .map_err(|e| Error::Desktop(e.to_string()))?
}

async fn log_in_blocking<S>(
    stream: S,
    host: Host,
    password: String,
    (width, height): (u16, u16),
    quality: Quality,
    certs: CertVerifier,
) -> Result<Desktop>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + Sync + 'static,
{
    let mut framed = TokioFramed::new(stream);
    let (clipboard, cliprdr) = Clipboard::new();
    let mut connector = ClientConnector::new(
        config(&host, password, width, height, quality),
        SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)),
    )
    .with_static_channel(cliprdr)
    .with_static_channel(
        DrdynvcClient::new().with_dynamic_channel(DisplayControlClient::new(|_| Ok(Vec::new()))),
    );
    let should_upgrade = ironrdp_tokio::connect_begin(&mut framed, &mut connector)
        .await
        .map_err(connector_err)?;

    let refused = Arc::new(Mutex::new(None));
    let check = {
        let (name, port, refused) = (host.host.clone(), host.port, refused.clone());
        Arc::new(
            move |der: &[u8], _: &str, _: &str| match certs.verify(&name, port, der) {
                Ok(()) => true,
                Err(e) => {
                    *locked(&refused) = Some(e);
                    false
                }
            },
        )
    };
    let (tls, cert) = match ironrdp_tls::upgrade_with_certificate_validation_callback(
        framed.into_inner_no_leftover(),
        &host.host,
        check,
    )
    .await
    {
        Ok(v) => v,
        Err(e) => return Err(locked(&refused).take().unwrap_or_else(|| e.into())),
    };
    let key = ironrdp_tls::extract_tls_server_public_key(&cert)
        .ok_or_else(|| Error::Desktop("the server's certificate has no usable key".into()))?
        .to_vec();
    let upgraded = ironrdp_tokio::mark_as_upgraded(should_upgrade, &mut connector);
    let mut framed = TokioFramed::new(tls);
    let result = ironrdp_tokio::connect_finalize(
        upgraded,
        connector,
        &mut framed,
        &mut NtlmOnly,
        host.host.clone().into(),
        key,
        None,
    )
    .await
    .and_then(ConnectionOutcome::into_connected)
    .map_err(connector_err)?;
    // The factory IronRDP returns keeps the password for as long as the session runs, and
    // logging in again after a reactivation never sends it.
    let activation = ConnectionActivationFactory::new(
        config(&host, String::new(), width, height, quality),
        result.activation_factory.io_channel_id(),
        result.activation_factory.user_channel_id(),
    );

    let DesktopSize { width, height } = result.desktop_size;
    let frame = Arc::new(Mutex::new(Frame::default()));
    locked(&frame).resize(width.into(), height.into());
    let session = Session {
        framed,
        stage: ActiveStageBuilder {
            static_channels: result.static_channels,
            user_channel_id: result.user_channel_id,
            io_channel_id: result.io_channel_id,
            message_channel_id: result.message_channel_id,
            share_id: result.share_id,
            compression_type: result.compression_type,
            enable_server_pointer: result.enable_server_pointer,
            pointer_software_rendering: result.pointer_software_rendering,
        }
        .build(),
        image: DecodedImage::new(FORMAT, width, height),
        activation,
        frame: frame.clone(),
        input: Database::new(),
        controls: Controls::default(),
        refresh_rect: result.refresh_rect_support,
        suppress_output: result.suppress_output_support,
        clipboard,
        resize: None,
    };
    let (input, input_rx) = mpsc::channel(256);
    let (events_tx, events) = mpsc::channel(64);
    tokio::spawn(async move {
        let end = session.run(input_rx, &events_tx).await.err();
        let _ = events_tx
            .send(Event::Closed(end.map(|e| e.to_string())))
            .await;
    });
    Ok(Desktop {
        name: host.host.clone(),
        frame,
        input,
        events,
    })
}

#[expect(
    deprecated,
    reason = "`enable_audio_playback` has no default, `audio_playback_mode` overrides it"
)]
fn config(host: &Host, password: String, width: u16, height: u16, quality: Quality) -> Config {
    let (bitmap, performance_flags) = match quality {
        Quality::Full => (None, PerformanceFlags::default()),
        Quality::Fast => (
            Some(BitmapConfig {
                lossy_compression: true,
                color_depth: 16,
                codecs: BitmapCodecs(Vec::new()),
                drawing_orders: false,
            }),
            PerformanceFlags::DISABLE_WALLPAPER
                | PerformanceFlags::DISABLE_FULLWINDOWDRAG
                | PerformanceFlags::DISABLE_MENUANIMATIONS
                | PerformanceFlags::DISABLE_THEMING
                | PerformanceFlags::DISABLE_CURSOR_SHADOW,
        ),
    };
    Config {
        desktop_size: DesktopSize { width, height },
        monitor_layout: None,
        desktop_scale_factor: 0,
        desktop_physical_size: None,
        desktop_orientation: None,
        device_scale_factor: None,
        monitor_extended_layout: None,
        relative_mouse_input: false,
        enable_tls: true,
        enable_credssp: true,
        enable_standard_rdp_security: false,
        credentials: Credentials::UsernamePassword {
            username: host.user.clone(),
            password,
        },
        domain: host.domain.clone(),
        client_build: 0,
        client_name: "Wiz".into(),
        keyboard_type: KeyboardType::IBM_ENHANCED,
        keyboard_subtype: 0,
        keyboard_functional_keys_count: 12,
        keyboard_layout: 0,
        connection_type: ConnectionType::Lan,
        ime_file_name: String::new(),
        bitmap,
        dig_product_id: String::new(),
        client_dir: String::new(),
        alternate_shell: String::new(),
        work_dir: String::new(),
        remote_application_mode: false,
        rail_support_level: RailSupportLevel::empty(),
        platform: PLATFORM,
        hardware_id: None,
        request_data: None,
        // Servers without NLA (xrdp) log in with the password sent here.
        autologon: true,
        audio_playback_mode: Some(AudioPlaybackMode::Disabled),
        enable_audio_playback: false,
        enable_audio_capture: false,
        redirect_multiple_audio_devices: false,
        performance_flags,
        license_cache: None,
        timezone_info: TimezoneInfo::default(),
        dynamic_time_zone: None,
        compression_type: None,
        enable_server_pointer: false,
        pointer_software_rendering: false,
        multitransport_flags: None,
        support_dyn_vc_gfx_protocol: false,
        rdp_version: RdpVersion::V5_PLUS,
    }
}

fn rdp_err(e: impl std::fmt::Display) -> Error {
    Error::Desktop(format!("RDP: {e}"))
}

fn connector_err(e: ConnectorError) -> Error {
    match e.kind() {
        ConnectorErrorKind::AccessDenied => Error::AuthFailed,
        ConnectorErrorKind::Credssp(c)
            if c.error_type == ironrdp_connector::sspi::ErrorKind::LogonDenied =>
        {
            Error::AuthFailed
        }
        _ => rdp_err(e),
    }
}

/// Kerberos would ask a domain controller over the network; Wiz logs in with NTLM only.
struct NtlmOnly;

impl NetworkClient for NtlmOnly {
    async fn send(&mut self, _: &NetworkRequest) -> ConnectorResult<Vec<u8>> {
        Err(ironrdp_connector::general_err!(
            "Kerberos isn't supported, only NTLM"
        ))
    }
}

/// Copy `rect` of `image` (rows `stride` bytes long) to the frame, clipped to both.
fn show(frame: &mut Frame, image: &[u8], stride: usize, rect: &InclusiveRectangle) {
    let (width, height) = (stride / 4, image.len().checked_div(stride).unwrap_or(0));
    let (x, y) = (usize::from(rect.left), usize::from(rect.top));
    let w = (usize::from(rect.right) + 1).min(width).saturating_sub(x);
    let h = (usize::from(rect.bottom) + 1).min(height).saturating_sub(y);
    if w == 0 || h == 0 {
        return;
    }
    let mut block = Vec::with_capacity(w * h * 4);
    for row in y..y + h {
        let at = row * stride + x * 4;
        block.extend_from_slice(&image[at..at + w * 4]);
    }
    frame.put(x, y, w, h, &block);
}

struct Session<S> {
    framed: TokioFramed<S>,
    stage: ActiveStage,
    image: DecodedImage,
    activation: ConnectionActivationFactory,
    frame: Arc<Mutex<Frame>>,
    input: Database,
    controls: Controls,
    /// How the server lets the client ask to see the whole desktop again: Refresh Rect, and
    /// Suppress Output (pausing and resuming updates).
    refresh_rect: bool,
    suppress_output: bool,
    clipboard: Clipboard,
    /// The size the tab asked for, sent to the server once it has stayed put until then.
    resize: Option<((u16, u16), Instant)>,
}

/// What woke the session up.
enum Wake {
    Pdu(std::io::Result<(ironrdp_pdu::Action, ironrdp_tokio::bytes::BytesMut)>),
    Input(Option<Input>),
    Resize,
}

impl<S> Session<S>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + Sync,
{
    async fn run(
        mut self,
        mut input: mpsc::Receiver<Input>,
        events: &mpsc::Sender<Event>,
    ) -> Result<()> {
        loop {
            let resize_at = self.resize.map(|(_, at)| at);
            let wake = tokio::select! {
                pdu = self.framed.read_pdu() => Wake::Pdu(pdu),
                msg = input.recv() => Wake::Input(msg),
                () = tokio::time::sleep_until(resize_at.unwrap_or_else(Instant::now)),
                    if resize_at.is_some() => Wake::Resize,
            };
            let outputs = match wake {
                Wake::Pdu(pdu) => {
                    let (action, payload) = pdu?;
                    let at = self.framed.last_read_at();
                    self.stage.process(&mut self.image, action, &payload, at)
                }
                Wake::Input(None) => return Ok(()),
                Wake::Input(Some(Input::Clipboard(text))) => {
                    self.copy(&text).await?;
                    continue;
                }
                Wake::Input(Some(Input::Resize { width, height })) => {
                    self.resize = Some(((width, height), Instant::now() + RESIZE_DELAY));
                    continue;
                }
                Wake::Input(Some(msg)) => {
                    let ops = self.controls.operations(msg);
                    let fast = self.input.apply(ops);
                    self.stage.process_fastpath_input(&mut self.image, &fast)
                }
                Wake::Resize => {
                    self.send_resize().await?;
                    continue;
                }
            }
            .map_err(rdp_err)?;
            if self.stage.take_bitmap_recovery_request() {
                self.redraw().await?;
            }
            for out in outputs {
                match out {
                    ActiveStageOutput::ResponseFrame(bytes) => {
                        self.framed.write_all(&bytes).await?
                    }
                    ActiveStageOutput::GraphicsUpdate(rect) => {
                        show(
                            &mut locked(&self.frame),
                            self.image.data(),
                            self.image.stride(),
                            &rect,
                        );
                        let _ = events.try_send(Event::Frame);
                    }
                    ActiveStageOutput::DeactivateAll => self.reactivate().await?,
                    ActiveStageOutput::Terminate(GracefulDisconnectReason::Other(why)) => {
                        return Err(Error::Desktop(why));
                    }
                    ActiveStageOutput::Terminate(_) => return Ok(()),
                    _ => {}
                }
            }
            self.answer_clipboard(events).await?;
        }
    }

    /// Offer locally copied `text` to the server.
    async fn copy(&mut self, text: &str) -> Result<()> {
        let Some(channel) = self.stage.get_svc_processor_mut::<CliprdrClient>() else {
            return Ok(());
        };
        if let Some(msgs) = self.clipboard.copy(text, channel)? {
            let bytes = self
                .stage
                .process_svc_processor_messages(msgs)
                .map_err(rdp_err)?;
            self.framed.write_all(&bytes).await?;
        }
        Ok(())
    }

    /// Answer the clipboard questions the last message brought, and pass on text copied on
    /// the server.
    async fn answer_clipboard(&mut self, events: &mpsc::Sender<Event>) -> Result<()> {
        let Some(channel) = self.stage.get_svc_processor_mut::<CliprdrClient>() else {
            return Ok(());
        };
        let (messages, copied) = self.clipboard.answer(channel)?;
        for msgs in messages {
            let bytes = self
                .stage
                .process_svc_processor_messages(msgs)
                .map_err(rdp_err)?;
            self.framed.write_all(&bytes).await?;
        }
        for text in copied {
            let _ = events.send(Event::Clipboard(text)).await;
        }
        Ok(())
    }

    /// Ask the server to change the desktop to the size the tab settled on. A server
    /// without the display control channel keeps its size, and the tab scales the desktop.
    async fn send_resize(&mut self) -> Result<()> {
        let Some(((width, height), _)) = self.resize.take() else {
            return Ok(());
        };
        if (width, height) == (self.image.width(), self.image.height()) {
            return Ok(());
        }
        match self
            .stage
            .encode_resize(width.into(), height.into(), None, None)
        {
            Some(bytes) => self.framed.write_all(&bytes.map_err(rdp_err)?).await?,
            // The channel is still opening: try again in a moment.
            None if self.stage.display_control_ready() == Some(false) => {
                self.resize = Some(((width, height), Instant::now() + RESIZE_DELAY));
            }
            None => {}
        }
        Ok(())
    }

    /// Ask the server for the whole desktop again, after an update IronRDP couldn't read.
    async fn redraw(&mut self) -> Result<()> {
        let (width, height) = (self.image.width(), self.image.height());
        let frames = self
            .stage
            .request_full_redraw(width, height, self.refresh_rect, self.suppress_output)
            .map_err(rdp_err)?;
        for bytes in frames {
            self.framed.write_all(&bytes).await?;
        }
        Ok(())
    }

    /// Run the server's Deactivation-Reactivation Sequence, after which the desktop may
    /// have a new size.
    async fn reactivate(&mut self) -> Result<()> {
        let mut sequence = self.activation.create();
        let mut buf = WriteBuf::new();
        loop {
            let written =
                ironrdp_tokio::single_sequence_step_read(&mut self.framed, &mut sequence, &mut buf)
                    .await
                    .map_err(connector_err)?;
            if let Some(n) = written.size() {
                self.framed.write_all(&buf[..n]).await?;
            }
            if let ConnectionActivationState::Finalized {
                desktop_size,
                share_id,
                enable_server_pointer,
                pointer_software_rendering,
                static_channel_chunk_size,
                refresh_rect_support,
                suppress_output_support,
                ..
            } = sequence.connection_activation_state()
            {
                let DesktopSize { width, height } = desktop_size;
                self.image = DecodedImage::new(FORMAT, width, height);
                (self.refresh_rect, self.suppress_output) =
                    (refresh_rect_support, suppress_output_support);
                locked(&self.frame).resize(width.into(), height.into());
                if !self.stage.reactivate(
                    sequence.io_channel_id(),
                    sequence.user_channel_id(),
                    share_id,
                    enable_server_pointer,
                    pointer_software_rendering,
                    static_channel_chunk_size,
                ) {
                    return Err(Error::Desktop(
                        "RDP: the server sent an invalid channel size".into(),
                    ));
                }
                return Ok(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_rectangle_is_copied_and_a_bad_one_ignored() {
        let image: Vec<u8> = (0..4 * 3 * 4).map(|i| i as u8).collect();
        let mut frame = Frame::default();
        frame.resize(4, 3);
        let rect = |left, top, right, bottom| InclusiveRectangle {
            left,
            top,
            right,
            bottom,
        };
        show(&mut frame, &image, 16, &rect(1, 1, 2, 2));
        assert_eq!(frame.pixels[20..28], image[20..28]);
        assert_eq!(frame.pixels[36..44], image[36..44]);
        assert_eq!(frame.pixels[16..20], [0; 4]);

        let serial = frame.serial;
        show(&mut frame, &image, 16, &rect(3, 2, 1, 0));
        show(&mut frame, &image, 16, &rect(9, 9, 20, 20));
        assert_eq!(frame.serial, serial);
        show(&mut frame, &image, 16, &rect(3, 0, 50, 50));
        assert_eq!(frame.pixels[12..16], image[12..16]);
    }

    #[test]
    fn fast_asks_for_fewer_colors_and_no_eye_candy() {
        let host = Host {
            protocol: crate::config::Protocol::Rdp,
            ..Host::new(
                "w",
                "win.example",
                3389,
                "u",
                crate::config::AuthMethod::Password,
            )
        };
        let full = config(&host, String::new(), 800, 600, Quality::Full);
        assert!(full.bitmap.is_none());
        assert!(
            !full
                .performance_flags
                .contains(PerformanceFlags::DISABLE_WALLPAPER)
        );
        let fast = config(&host, String::new(), 800, 600, Quality::Fast);
        assert_eq!(fast.bitmap.map(|b| b.color_depth), Some(16));
        assert!(
            fast.performance_flags
                .contains(PerformanceFlags::DISABLE_WALLPAPER | PerformanceFlags::DISABLE_THEMING)
        );
        assert!(
            !fast
                .performance_flags
                .contains(PerformanceFlags::ENABLE_FONT_SMOOTHING)
        );
    }
}
