//! WebSocket adapter over `tokio-tungstenite`. Plaintext `ws://`, so every
//! address must be loopback until PV-08 adds TLS and pairing.

use std::io::ErrorKind;
use std::net::SocketAddr;

use futures_util::{SinkExt, StreamExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::error::{Error as WsError, ProtocolError};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{WebSocketStream, accept_async_with_config, client_async_with_config};

use super::{Config, Link, TransportError};
use crate::protocol::{Envelope, MAX_FRAME, decode, encode};

fn ws_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(MAX_FRAME))
        .max_frame_size(Some(MAX_FRAME))
}

/// The plaintext barrier: nothing but loopback until the link is encrypted.
fn loopback_only(addr: SocketAddr) -> Result<(), TransportError> {
    if addr.ip().is_loopback() {
        Ok(())
    } else {
        Err(TransportError::Insecure)
    }
}

/// Maps tungstenite errors to fixed labels; their text is dropped.
fn map_err(e: WsError) -> TransportError {
    match e {
        WsError::ConnectionClosed
        | WsError::AlreadyClosed
        | WsError::Protocol(ProtocolError::ResetWithoutClosingHandshake) => TransportError::Closed,
        WsError::Io(io)
            if matches!(
                io.kind(),
                ErrorKind::ConnectionReset
                    | ErrorKind::ConnectionAborted
                    | ErrorKind::UnexpectedEof
                    | ErrorKind::BrokenPipe
            ) =>
        {
            TransportError::Closed
        }
        _ => TransportError::Io,
    }
}

pub struct WsLink {
    ws: WebSocketStream<TcpStream>,
    own_id: String,
}

pub async fn dial(addr: SocketAddr, own_id: &str, cfg: &Config) -> Result<WsLink, TransportError> {
    loopback_only(addr)?;
    let connect = async {
        let tcp = TcpStream::connect(addr)
            .await
            .map_err(|_| TransportError::Io)?;
        let (ws, _) = client_async_with_config(format!("ws://{addr}/"), tcp, Some(ws_config()))
            .await
            .map_err(map_err)?;
        Ok(ws)
    };
    let ws = timeout(cfg.connect_timeout, connect)
        .await
        .map_err(|_| TransportError::Timeout)??;
    Ok(WsLink {
        ws,
        own_id: own_id.to_owned(),
    })
}

pub struct Listener {
    tcp: TcpListener,
    addr: SocketAddr,
}

impl Listener {
    pub async fn bind(addr: SocketAddr) -> Result<Self, TransportError> {
        loopback_only(addr)?;
        let tcp = TcpListener::bind(addr)
            .await
            .map_err(|_| TransportError::Io)?;
        let addr = tcp.local_addr().map_err(|_| TransportError::Io)?;
        Ok(Self { tcp, addr })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Waits for a client, then runs the handshake under `connect_timeout`.
    pub async fn accept(&self, own_id: &str, cfg: &Config) -> Result<WsLink, TransportError> {
        let (tcp, _) = self.tcp.accept().await.map_err(|_| TransportError::Io)?;
        let ws = timeout(
            cfg.connect_timeout,
            accept_async_with_config(tcp, Some(ws_config())),
        )
        .await
        .map_err(|_| TransportError::Timeout)?
        .map_err(map_err)?;
        Ok(WsLink {
            ws,
            own_id: own_id.to_owned(),
        })
    }
}

impl Link for WsLink {
    async fn send(&mut self, e: &Envelope) -> Result<(), TransportError> {
        let json = String::from_utf8(encode(e)).expect("serde_json writes UTF-8");
        self.ws.send(Message::text(json)).await.map_err(map_err)
    }

    /// The next envelope. A bad frame is answered with a `reject` here and
    /// surfaced as `Rejected`; WebSocket ping/pong frames are skipped.
    async fn recv(&mut self) -> Result<Envelope, TransportError> {
        loop {
            let msg = match self.ws.next().await {
                None => return Err(TransportError::Closed),
                Some(m) => m.map_err(map_err)?,
            };
            let decoded = match &msg {
                Message::Text(t) => decode(t.as_bytes()),
                Message::Binary(b) => decode(b),
                Message::Close(_) => return Err(TransportError::Closed),
                _ => continue,
            };
            return match decoded {
                Ok(e) => Ok(e),
                Err(r) => {
                    self.send(&r.reply(&self.own_id, 0)).await?;
                    Err(TransportError::Rejected(r.reason))
                }
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Body, Reason, decode};
    use crate::transport::{Config, Link, Outbox, run_receiver, run_sender};
    use futures_util::{SinkExt, StreamExt};
    use std::time::Duration;
    use tokio::net::TcpStream;
    use tokio::sync::mpsc;
    use tokio_tungstenite::tungstenite::Message;

    const ID: &str = "0123456789abcdef0123456789abcdef";
    const PEER: &str = "fedcba9876543210fedcba9876543210";

    fn local() -> SocketAddr {
        "127.0.0.1:0".parse().unwrap()
    }

    async fn raw_client(addr: SocketAddr) -> tokio_tungstenite::WebSocketStream<TcpStream> {
        let tcp = TcpStream::connect(addr).await.unwrap();
        tokio_tungstenite::client_async(format!("ws://{addr}/"), tcp)
            .await
            .unwrap()
            .0
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn round_trip_over_loopback() {
        let cfg = Config::default();
        let listener = Listener::bind(local()).await.unwrap();
        let addr = listener.local_addr();
        let (tx, mut rx) = mpsc::channel(4);
        tokio::spawn(async move {
            let link = listener.accept(PEER, &cfg).await.unwrap();
            run_receiver(link, PEER, &cfg, tx).await
        });
        let outbox = Outbox::new(4);
        outbox.push("สวัสดี\r\n🙂".into()).unwrap();
        let body = async {
            let got = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await;
            assert_eq!(got.unwrap().unwrap(), "สวัสดี\r\n🙂");
            while !outbox.is_empty() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::select! {
            e = run_sender(|| dial(addr, ID, &cfg), &outbox, ID, &cfg) => panic!("{e}"),
            () = body => {}
        }
    }

    #[tokio::test]
    async fn rejects_non_loopback() {
        let cfg = Config::default();
        let lan = "192.168.1.5:47321".parse().unwrap();
        assert!(matches!(
            dial(lan, ID, &cfg).await,
            Err(TransportError::Insecure)
        ));
        let any = "0.0.0.0:0".parse().unwrap();
        assert!(matches!(
            Listener::bind(any).await,
            Err(TransportError::Insecure)
        ));
    }

    #[tokio::test]
    async fn dial_times_out_on_silent_server() {
        let cfg = Config {
            connect_timeout: Duration::from_millis(200),
            ..Config::default()
        };
        // Bound but never accepted: TCP connects, the handshake never answers.
        let silent = tokio::net::TcpListener::bind(local()).await.unwrap();
        let addr = silent.local_addr().unwrap();
        assert!(matches!(
            dial(addr, ID, &cfg).await,
            Err(TransportError::Timeout)
        ));
    }

    #[tokio::test]
    async fn closed_when_peer_drops() {
        let cfg = Config::default();
        let listener = Listener::bind(local()).await.unwrap();
        let addr = listener.local_addr();
        let server = tokio::spawn(async move {
            drop(listener.accept(PEER, &cfg).await.unwrap());
        });
        let mut client = dial(addr, ID, &cfg).await.unwrap();
        server.await.unwrap();
        assert!(matches!(client.recv().await, Err(TransportError::Closed)));
    }

    #[tokio::test]
    async fn malformed_frame_gets_reject() {
        let cfg = Config::default();
        let listener = Listener::bind(local()).await.unwrap();
        let addr = listener.local_addr();
        let server = tokio::spawn(async move {
            let mut link = listener.accept(PEER, &cfg).await.unwrap();
            link.recv().await
        });
        let mut raw = raw_client(addr).await;
        raw.send(Message::text("{")).await.unwrap();
        assert!(matches!(
            server.await.unwrap(),
            Err(TransportError::Rejected(Reason::Malformed))
        ));
        let Some(Ok(Message::Text(reply))) = raw.next().await else {
            panic!("no reject frame");
        };
        let reject = decode(reply.as_bytes()).unwrap();
        assert!(matches!(
            reject.body,
            Body::Reject {
                reason: Reason::Malformed,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn oversized_frame_is_refused() {
        let cfg = Config::default();
        let listener = Listener::bind(local()).await.unwrap();
        let addr = listener.local_addr();
        let server = tokio::spawn(async move {
            let mut link = listener.accept(PEER, &cfg).await.unwrap();
            link.recv().await
        });
        let mut raw = raw_client(addr).await;
        let big = "a".repeat(crate::protocol::MAX_FRAME + 1);
        let _ = raw.send(Message::text(big)).await;
        assert!(server.await.unwrap().is_err());
    }
}
