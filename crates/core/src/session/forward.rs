//! Forwarding over a connection: local ports (`ssh -L`), a SOCKS5 proxy (`-D`), ports on the
//! server (`-R`) and the ssh-agent (`-A`). Channels the server opens on its own are refused
//! unless this side asked for them.

use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use russh::client::{self, ChannelOpenHandle, Msg};
use russh::{Channel, ChannelOpenFailure};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, copy_bidirectional};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

use super::{Connection, Handler, agent};
use crate::Result;
use crate::config::Forward;

/// Ports the server listens on for this connection (`-R`), and where each one leads.
pub(super) type Remote = Arc<Mutex<HashMap<u32, (String, u16)>>>;

impl Connection {
    /// Start `forward`; it runs as long as this connection. A local port that is taken or a
    /// server that refuses to listen is an error.
    pub async fn forward(&self, forward: &Forward) -> Result<()> {
        let (listen, to) = match forward.clone() {
            Forward::Local { listen, host, port } => (listen, Some((host, port))),
            Forward::Dynamic { listen } => (listen, None),
            Forward::Remote { listen, host, port } => {
                let port_on_server = u32::from(listen);
                // Listed first: the server may connect as soon as it answers.
                self.remote_ports().insert(port_on_server, (host, port));
                let r = self.handle.tcpip_forward("localhost", port_on_server).await;
                if r.is_err() {
                    self.remote_ports().remove(&port_on_server);
                }
                r?;
                return Ok(());
            }
        };
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, listen)).await?;
        let task = tokio::spawn(serve(
            listener,
            Arc::downgrade(&self.handle),
            self.ended.clone(),
            to,
        ));
        self.tasks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(task.abort_handle());
        Ok(())
    }

    fn remote_ports(&self) -> std::sync::MutexGuard<'_, HashMap<u32, (String, u16)>> {
        self.remote.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Connection {
    /// Close the local ports along with the connection.
    fn drop(&mut self) {
        for t in self
            .tasks
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
        {
            t.abort();
        }
    }
}

/// Take connections on a local port and carry each to `to`, or to where the SOCKS client
/// asks with `None`. Stops when the session ends, so a reconnect can take the port again
/// while a tab still holds the old connection. Holds the connection only while opening a
/// channel, so a closed tab still ends it.
async fn serve(
    listener: TcpListener,
    handle: Weak<client::Handle<Handler>>,
    mut ended: watch::Receiver<()>,
    to: Option<(String, u16)>,
) {
    loop {
        let accepted = tokio::select! {
            a = listener.accept() => a,
            _ = ended.changed() => return,
        };
        let Ok((mut sock, peer)) = accepted else {
            // Out of file handles, say: wait instead of spinning.
            tokio::time::sleep(Duration::from_millis(200)).await;
            continue;
        };
        let (handle, to) = (handle.clone(), to.clone());
        tokio::spawn(async move {
            let socks = to.is_none();
            let (host, port) = match to {
                Some(t) => t,
                None => match socks_request(&mut sock).await {
                    Ok(t) => t,
                    Err(_) => return,
                },
            };
            // Only now: a client that never asks must not keep the session alive.
            let Some(handle) = handle.upgrade() else {
                return;
            };
            let channel = handle
                .channel_open_direct_tcpip(
                    host,
                    port.into(),
                    peer.ip().to_string(),
                    peer.port().into(),
                )
                .await;
            drop(handle);
            if socks {
                let code = if channel.is_ok() { 0 } else { 5 };
                if socks_reply(&mut sock, code).await.is_err() {
                    return;
                }
            }
            if let Ok(channel) = channel {
                let _ = copy_bidirectional(&mut sock, &mut channel.into_stream()).await;
            }
        });
    }
}

/// The server connected to a port it listens on for us: carry it to the local target, or
/// refuse a port this side never asked for.
pub(super) fn open_remote(
    remote: &Remote,
    channel: Channel<Msg>,
    port: u32,
    reply: ChannelOpenHandle,
) {
    let to = remote
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&port)
        .cloned();
    tokio::spawn(async move {
        let Some((host, port)) = to else {
            return reply
                .reject(ChannelOpenFailure::AdministrativelyProhibited)
                .await;
        };
        match TcpStream::connect((host.as_str(), port)).await {
            Ok(mut sock) => {
                reply.accept().await;
                let _ = copy_bidirectional(&mut sock, &mut channel.into_stream()).await;
            }
            Err(_) => reply.reject(ChannelOpenFailure::ConnectFailed).await,
        }
    });
}

/// A program on the server wants the agent: connect it to the local one, but only for a host
/// set to forward it.
pub(super) fn open_agent(allowed: bool, channel: Channel<Msg>, reply: ChannelOpenHandle) {
    tokio::spawn(async move {
        let agent = match allowed {
            true => agent::connect().await.ok(),
            false => None,
        };
        let Some(agent) = agent else {
            return reply
                .reject(ChannelOpenFailure::AdministrativelyProhibited)
                .await;
        };
        reply.accept().await;
        let mut agent = agent.into_inner();
        let _ = copy_bidirectional(&mut agent, &mut channel.into_stream()).await;
    });
}

/// Read a SOCKS5 greeting and CONNECT request (no login): where the client wants to go.
async fn socks_request<S: AsyncRead + AsyncWrite + Unpin>(s: &mut S) -> io::Result<(String, u16)> {
    let bad = || io::Error::new(io::ErrorKind::InvalidData, "not a SOCKS5 connect");
    let mut head = [0u8; 2];
    s.read_exact(&mut head).await?;
    if head[0] != 5 {
        return Err(bad());
    }
    let mut methods = vec![0u8; head[1].into()];
    s.read_exact(&mut methods).await?;
    if !methods.contains(&0) {
        s.write_all(&[5, 0xff]).await?;
        return Err(bad());
    }
    s.write_all(&[5, 0]).await?;
    let mut req = [0u8; 4];
    s.read_exact(&mut req).await?;
    if req[0] != 5 || req[1] != 1 {
        socks_reply(s, 7).await?;
        return Err(bad());
    }
    let host = match req[3] {
        1 => {
            let mut a = [0u8; 4];
            s.read_exact(&mut a).await?;
            Ipv4Addr::from(a).to_string()
        }
        4 => {
            let mut a = [0u8; 16];
            s.read_exact(&mut a).await?;
            Ipv6Addr::from(a).to_string()
        }
        3 => {
            let mut name = vec![0u8; s.read_u8().await?.into()];
            s.read_exact(&mut name).await?;
            String::from_utf8(name).map_err(|_| bad())?
        }
        _ => {
            socks_reply(s, 8).await?;
            return Err(bad());
        }
    };
    Ok((host, s.read_u16().await?))
}

/// Answer a SOCKS5 request with `code` (0 is success). The bound address is left empty;
/// clients don't use it for CONNECT.
async fn socks_reply<S: AsyncWrite + Unpin>(s: &mut S, code: u8) -> io::Result<()> {
    s.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0]).await
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn request(bytes: &[u8]) -> (io::Result<(String, u16)>, Vec<u8>) {
        let (mut client, mut server) = tokio::io::duplex(256);
        client.write_all(bytes).await.unwrap();
        let r = socks_request(&mut server).await;
        drop(server);
        let mut answer = Vec::new();
        client.read_to_end(&mut answer).await.unwrap();
        (r, answer)
    }

    #[tokio::test]
    async fn socks_reads_names_and_addresses() {
        let mut by_name = vec![5, 1, 0, 5, 1, 0, 3, 11];
        by_name.extend_from_slice(b"example.com");
        by_name.extend_from_slice(&443u16.to_be_bytes());
        let (r, answer) = request(&by_name).await;
        assert_eq!(r.unwrap(), ("example.com".into(), 443));
        assert_eq!(answer, [5, 0]);

        let (r, _) = request(&[5, 1, 0, 5, 1, 0, 1, 10, 0, 0, 5, 0, 22]).await;
        assert_eq!(r.unwrap(), ("10.0.0.5".into(), 22));

        let mut v6 = vec![5, 1, 0, 5, 1, 0, 4];
        v6.extend_from_slice(&Ipv6Addr::LOCALHOST.octets());
        v6.extend_from_slice(&80u16.to_be_bytes());
        assert_eq!(request(&v6).await.0.unwrap(), ("::1".into(), 80));
    }

    #[tokio::test]
    async fn socks_refuses_what_it_does_not_speak() {
        // SOCKS4.
        assert!(request(&[4, 1, 0, 80]).await.0.is_err());
        // Only username login offered.
        let (r, answer) = request(&[5, 1, 2]).await;
        assert!(r.is_err());
        assert_eq!(answer, [5, 0xff]);
        // BIND instead of CONNECT.
        let (r, answer) = request(&[5, 1, 0, 5, 2, 0, 1]).await;
        assert!(r.is_err());
        assert_eq!(answer[2..4], [5, 7]);
    }
}
