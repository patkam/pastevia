use std::fmt;
use std::io::{self, ErrorKind};

use futures_util::{SinkExt, StreamExt};
use rustls::AlertDescription;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_rustls::{TlsAcceptor, TlsConnector, TlsStream};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::error::{Error as WsError, ProtocolError};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{WebSocketStream, accept_async_with_config, client_async_with_config};

use crate::protocol::{Envelope, MAX_FRAME, Reason, decode, encode};
use crate::tls::{Fingerprint, Pins, SERVER_NAME, Tls, peer_fingerprint};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportError {
    Untrusted,
    Refused,
    Timeout,
    Closed,
    Io,
    Rejected(Reason),
    Unexpected,
    GaveUp,
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Untrusted => "untrusted peer",
            Self::Refused => "refused by peer",
            Self::Timeout => "timed out",
            Self::Closed => "closed",
            Self::Io => "i/o error",
            Self::Rejected(_) => "rejected",
            Self::Unexpected => "unexpected message",
            Self::GaveUp => "gave up",
        })
    }
}

impl std::error::Error for TransportError {}

#[allow(async_fn_in_trait)]
pub trait Link {
    async fn send(&mut self, e: &Envelope) -> Result<(), TransportError>;
    async fn recv(&mut self) -> Result<Envelope, TransportError>;
}

fn ws_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(MAX_FRAME))
        .max_frame_size(Some(MAX_FRAME))
}

fn trust_err(io: &io::Error) -> Option<TransportError> {
    match io.get_ref()?.downcast_ref::<rustls::Error>()? {
        rustls::Error::InvalidCertificate(_) | rustls::Error::NoCertificatesPresented => {
            Some(TransportError::Untrusted)
        }
        rustls::Error::AlertReceived(
            AlertDescription::BadCertificate
            | AlertDescription::CertificateRequired
            | AlertDescription::UnknownCA,
        ) => Some(TransportError::Refused),
        _ => None,
    }
}

pub fn io_err(io: io::Error) -> TransportError {
    trust_err(&io).unwrap_or(TransportError::Io)
}

fn map_err(e: WsError) -> TransportError {
    match e {
        WsError::ConnectionClosed
        | WsError::AlreadyClosed
        | WsError::Protocol(ProtocolError::ResetWithoutClosingHandshake) => TransportError::Closed,
        WsError::Io(io) if let Some(e) = trust_err(&io) => e,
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

pub struct WsLink<S> {
    ws: WebSocketStream<TlsStream<S>>,
    own_id: String,
    peer: Fingerprint,
    peers: Pins,
}

impl<S: AsyncRead + AsyncWrite + Unpin> WsLink<S> {
    fn new(
        ws: WebSocketStream<TlsStream<S>>,
        own_id: &str,
        peers: Option<Pins>,
    ) -> Result<Self, TransportError> {
        let peer = peer_fingerprint(ws.get_ref().get_ref().1.peer_certificates())
            .ok_or(TransportError::Untrusted)?;
        Ok(Self {
            ws,
            own_id: own_id.to_owned(),
            peer,
            peers: peers.ok_or(TransportError::Untrusted)?,
        })
    }

    pub fn peer_fingerprint(&self) -> Fingerprint {
        self.peer
    }

    pub fn tls_mut(&mut self) -> &mut TlsStream<S> {
        self.ws.get_mut()
    }

    pub async fn close(&mut self) {
        let _ = self.ws.close(None).await;
    }

    async fn still_trusted(&mut self) -> Result<(), TransportError> {
        if self.peers.contains(&self.peer) {
            return Ok(());
        }
        self.close().await;
        Err(TransportError::Untrusted)
    }
}

pub async fn tls_client<S: AsyncRead + AsyncWrite + Unpin>(
    io: S,
    tls: &Tls,
) -> Result<tokio_rustls::client::TlsStream<S>, TransportError> {
    let name = ServerName::try_from(SERVER_NAME).expect("fixed name is valid");
    TlsConnector::from(tls.client())
        .connect(name, io)
        .await
        .map_err(io_err)
}

pub async fn ws_client<S: AsyncRead + AsyncWrite + Unpin>(
    stream: TlsStream<S>,
    own_id: &str,
    tls: &Tls,
) -> Result<WsLink<S>, TransportError> {
    let (ws, _) =
        client_async_with_config(format!("wss://{SERVER_NAME}/"), stream, Some(ws_config()))
            .await
            .map_err(map_err)?;
    WsLink::new(ws, own_id, tls.peers())
}

pub async fn ws_server<S: AsyncRead + AsyncWrite + Unpin>(
    stream: TlsStream<S>,
    own_id: &str,
    peers: Option<Pins>,
) -> Result<WsLink<S>, TransportError> {
    let ws = accept_async_with_config(stream, Some(ws_config()))
        .await
        .map_err(map_err)?;
    WsLink::new(ws, own_id, peers)
}

pub async fn client<S: AsyncRead + AsyncWrite + Unpin>(
    io: S,
    own_id: &str,
    tls: &Tls,
) -> Result<WsLink<S>, TransportError> {
    let stream = TlsStream::Client(tls_client(io, tls).await?);
    ws_client(stream, own_id, tls).await
}

pub async fn server<S: AsyncRead + AsyncWrite + Unpin>(
    io: S,
    own_id: &str,
    tls: &Tls,
) -> Result<WsLink<S>, TransportError> {
    let stream = TlsAcceptor::from(tls.server())
        .accept(io)
        .await
        .map_err(io_err)?;
    ws_server(TlsStream::Server(stream), own_id, tls.peers()).await
}

const PAIR_LABEL: &[u8] = b"EXPORTER-pastevia-pair-v1";

pub struct PairingLink<S> {
    pub stream: TlsStream<S>,
    binding: [u8; 32],
    peer: Fingerprint,
}

impl<S: AsyncRead + AsyncWrite + Unpin> PairingLink<S> {
    pub fn new(stream: TlsStream<S>) -> Result<Self, TransportError> {
        let mut exporter = [0; 32];
        let (peer, exported) = match &stream {
            TlsStream::Client(s) => {
                let c = s.get_ref().1;
                (
                    peer_fingerprint(c.peer_certificates()),
                    c.export_keying_material(&mut exporter, PAIR_LABEL, None)
                        .is_ok(),
                )
            }
            TlsStream::Server(s) => {
                let c = s.get_ref().1;
                (
                    peer_fingerprint(c.peer_certificates()),
                    c.export_keying_material(&mut exporter, PAIR_LABEL, None)
                        .is_ok(),
                )
            }
        };
        if !exported {
            return Err(TransportError::Io);
        }
        Ok(Self {
            stream,
            binding: exporter,
            peer: peer.ok_or(TransportError::Untrusted)?,
        })
    }

    pub fn channel_binding(&self) -> [u8; 32] {
        self.binding
    }

    pub fn peer_fingerprint(&self) -> Fingerprint {
        self.peer
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send> Link for WsLink<S> {
    async fn send(&mut self, e: &Envelope) -> Result<(), TransportError> {
        self.still_trusted().await?;
        let json = String::from_utf8(encode(e)).expect("serde_json writes UTF-8");
        self.ws.send(Message::text(json)).await.map_err(map_err)
    }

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
            self.still_trusted().await?;
            return match decoded {
                Ok(e) if e.origin_device_id != self.peer.device_id() => {
                    Err(TransportError::Untrusted)
                }
                Ok(e) => Ok(e),
                Err(r) => {
                    self.send(&r.reply(&self.own_id, 0)).await?;
                    Err(TransportError::Rejected(r.reason))
                }
            };
        }
    }
}
