//! WebSocket adapter over `tokio-tungstenite`, always inside mutually
//! authenticated TLS 1.3 (`tls.rs`). There is no plaintext path: a link
//! exists only once the peer's certificate is trusted and proven.

use std::io::{self, ErrorKind};
use std::net::SocketAddr;

use futures_util::{SinkExt, StreamExt};
use rustls::AlertDescription;
use rustls::pki_types::ServerName;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;
use tokio::time::timeout;
use tokio_rustls::{TlsAcceptor, TlsConnector, TlsStream};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::error::{Error as WsError, ProtocolError};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{WebSocketStream, accept_async_with_config, client_async_with_config};

use super::tls::{Fingerprint, Identity, SERVER_NAME, Tls, Trust, peer_fingerprint};
use super::{Config, Link, Peers, TransportError};
use crate::protocol::{Envelope, MAX_FRAME, decode, encode};

fn ws_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(MAX_FRAME))
        .max_frame_size(Some(MAX_FRAME))
}

/// True when TLS failed because a certificate was refused, by us or (through
/// an alert) by the peer.
fn untrusted(io: &io::Error) -> bool {
    matches!(
        io.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>()),
        Some(
            rustls::Error::InvalidCertificate(_)
                | rustls::Error::NoCertificatesPresented
                | rustls::Error::AlertReceived(
                    AlertDescription::BadCertificate
                        | AlertDescription::CertificateRequired
                        | AlertDescription::UnknownCA
                )
        )
    )
}

/// Maps I/O and TLS errors to fixed labels; their text is dropped.
fn io_err(io: io::Error) -> TransportError {
    if untrusted(&io) {
        TransportError::Untrusted
    } else {
        TransportError::Io
    }
}

/// Maps tungstenite errors to fixed labels; their text is dropped.
fn map_err(e: WsError) -> TransportError {
    match e {
        WsError::ConnectionClosed
        | WsError::AlreadyClosed
        | WsError::Protocol(ProtocolError::ResetWithoutClosingHandshake) => TransportError::Closed,
        WsError::Io(io) if untrusted(&io) => TransportError::Untrusted,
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
    ws: WebSocketStream<TlsStream<TcpStream>>,
    own_id: String,
    peer: Fingerprint,
    peers: Peers,
}

impl WsLink {
    fn new(
        ws: WebSocketStream<TlsStream<TcpStream>>,
        own_id: &str,
        peers: Option<Peers>,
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

    /// The fingerprint of the certificate the peer proved it holds.
    pub fn peer_fingerprint(&self) -> Fingerprint {
        self.peer
    }

    /// Closes the link once the peer has been revoked.
    async fn still_trusted(&mut self) -> Result<(), TransportError> {
        if self.peers.contains(&self.peer) {
            return Ok(());
        }
        let _ = self.ws.close(None).await;
        Err(TransportError::Untrusted)
    }
}

/// TCP and the TLS client handshake; shared with pairing links.
pub(crate) async fn tls_connect(
    addr: SocketAddr,
    tls: &Tls,
) -> Result<tokio_rustls::client::TlsStream<TcpStream>, TransportError> {
    let tcp = TcpStream::connect(addr)
        .await
        .map_err(|_| TransportError::Io)?;
    let name = ServerName::try_from(SERVER_NAME).expect("fixed name is valid");
    TlsConnector::from(tls.client())
        .connect(name, tcp)
        .await
        .map_err(io_err)
}

pub async fn dial(
    addr: SocketAddr,
    own_id: &str,
    tls: &Tls,
    cfg: &Config,
) -> Result<WsLink, TransportError> {
    let connect = async {
        let stream = TlsStream::Client(tls_connect(addr, tls).await?);
        let (ws, _) =
            client_async_with_config(format!("wss://{SERVER_NAME}/"), stream, Some(ws_config()))
                .await
                .map_err(map_err)?;
        WsLink::new(ws, own_id, tls.peers.clone())
    };
    timeout(cfg.connect_timeout, connect)
        .await
        .map_err(|_| TransportError::Timeout)?
}

/// Exporter label for the pairing channel binding; both sides use the same.
const PAIR_LABEL: &[u8] = b"EXPORTER-pastevia-pair-v1";

/// A TLS link opened in pairing mode: any certificate, so no `Link` impl and
/// no envelopes. It exposes the channel binding PV-09 must feed into a
/// commit-then-reveal comparison code (ADR 0001); the binding alone must not
/// be shown to users as a short code, since a man in the middle can grind it.
pub struct PairingLink {
    pub(crate) stream: TlsStream<TcpStream>,
    binding: [u8; 32],
    peer: Fingerprint,
}

impl PairingLink {
    pub(crate) fn new(stream: TlsStream<TcpStream>) -> Result<Self, TransportError> {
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

    /// 32 bytes of the TLS exporter: equal on both ends only when no one
    /// sits in the middle.
    pub fn channel_binding(&self) -> [u8; 32] {
        self.binding
    }

    pub fn peer_fingerprint(&self) -> Fingerprint {
        self.peer
    }
}

pub async fn dial_pairing(
    addr: SocketAddr,
    identity: &Identity,
    cfg: &Config,
) -> Result<PairingLink, TransportError> {
    let tls = Tls::new(identity, Trust::Pairing);
    let stream = timeout(cfg.connect_timeout, tls_connect(addr, &tls))
        .await
        .map_err(|_| TransportError::Timeout)??;
    PairingLink::new(TlsStream::Client(stream))
}

/// Accepts pairing links only; it has no way to produce a `WsLink`.
pub struct PairingListener(pub(crate) Listener);

impl PairingListener {
    pub async fn bind(addr: SocketAddr, identity: &Identity) -> Result<Self, TransportError> {
        Listener::bind(addr, &Tls::new(identity, Trust::Pairing))
            .await
            .map(Self)
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.0.local_addr()
    }

    pub async fn accept(&self, cfg: &Config) -> Result<PairingLink, TransportError> {
        PairingLink::new(TlsStream::Server(self.0.tls_accept(cfg).await?))
    }
}

/// TLS handshakes a listener runs at once; a silent peer holds one slot for
/// at most `connect_timeout`, not the whole listener.
const MAX_HANDSHAKES: usize = 16;

type Handshake = Result<tokio_rustls::server::TlsStream<TcpStream>, TransportError>;

pub struct Listener {
    tcp: TcpListener,
    addr: SocketAddr,
    acceptor: TlsAcceptor,
    peers: Option<Peers>,
    pending: tokio::sync::Mutex<JoinSet<Handshake>>,
}

impl Listener {
    /// Any address: the link is authenticated TLS or nothing.
    pub async fn bind(addr: SocketAddr, tls: &Tls) -> Result<Self, TransportError> {
        let tcp = TcpListener::bind(addr)
            .await
            .map_err(|_| TransportError::Io)?;
        let addr = tcp.local_addr().map_err(|_| TransportError::Io)?;
        Ok(Self {
            tcp,
            addr,
            acceptor: TlsAcceptor::from(tls.server()),
            peers: tls.peers.clone(),
            pending: tokio::sync::Mutex::new(JoinSet::new()),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// The next finished TLS server handshake, ok or not; shared with
    /// pairing links. Handshakes run side by side, each under
    /// `connect_timeout`, so one slow peer cannot stall the others.
    pub(crate) async fn tls_accept(&self, cfg: &Config) -> Handshake {
        let mut pending = self.pending.lock().await;
        loop {
            let room = pending.len() < MAX_HANDSHAKES;
            tokio::select! {
                Some(done) = pending.join_next() => return done.unwrap_or(Err(TransportError::Io)),
                r = self.tcp.accept(), if room => {
                    let (tcp, _) = r.map_err(|_| TransportError::Io)?;
                    let acceptor = self.acceptor.clone();
                    let limit = cfg.connect_timeout;
                    pending.spawn(async move {
                        timeout(limit, acceptor.accept(tcp))
                            .await
                            .map_err(|_| TransportError::Timeout)?
                            .map_err(io_err)
                    });
                }
            }
        }
    }

    /// Waits for a client, then runs TLS and WebSocket under `connect_timeout`.
    pub async fn accept(&self, own_id: &str, cfg: &Config) -> Result<WsLink, TransportError> {
        let stream = TlsStream::Server(self.tls_accept(cfg).await?);
        let ws = timeout(
            cfg.connect_timeout,
            accept_async_with_config(stream, Some(ws_config())),
        )
        .await
        .map_err(|_| TransportError::Timeout)?
        .map_err(map_err)?;
        WsLink::new(ws, own_id, self.peers.clone())
    }
}

impl Link for WsLink {
    async fn send(&mut self, e: &Envelope) -> Result<(), TransportError> {
        self.still_trusted().await?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Body, Reason, decode};
    use crate::transport::peers::pins;
    use crate::transport::tls::{Identity, Tls, Trust, Verifier};
    use crate::transport::{Config, Link, Outbox, run_receiver, run_sender};
    use crate::transport::{PairingListener, dial_pairing};
    use crate::transport::{Peer, Peers};
    use futures_util::{SinkExt, StreamExt};
    use rustls::client::ResolvesClientCert;
    use rustls::sign::CertifiedKey;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::net::TcpStream;
    use tokio::sync::mpsc;
    use tokio_rustls::TlsConnector;
    use tokio_tungstenite::tungstenite::Message;

    const ID: &str = "0123456789abcdef0123456789abcdef";
    const PEER: &str = "fedcba9876543210fedcba9876543210";

    fn local() -> SocketAddr {
        "127.0.0.1:0".parse().unwrap()
    }

    /// Client `a` and server `b`, each pinning the other.
    fn pinned_pair() -> (Identity, Identity, Tls, Tls) {
        let (a, b) = (Identity::generate(), Identity::generate());
        let ta = Tls::pinned(&a, pins(&[b.fingerprint()]));
        let tb = Tls::pinned(&b, pins(&[a.fingerprint()]));
        (a, b, ta, tb)
    }

    async fn raw_client(
        addr: SocketAddr,
        tls: &Tls,
    ) -> tokio_tungstenite::WebSocketStream<tokio_rustls::client::TlsStream<TcpStream>> {
        let tcp = TcpStream::connect(addr).await.unwrap();
        let name = ServerName::try_from(SERVER_NAME).unwrap();
        let stream = TlsConnector::from(tls.client())
            .connect(name, tcp)
            .await
            .unwrap();
        tokio_tungstenite::client_async(format!("wss://{SERVER_NAME}/"), stream)
            .await
            .unwrap()
            .0
    }

    /// A TLS 1.3 client that trusts any server and uses `resolver` for its
    /// own certificate.
    fn custom_client(resolver: Arc<dyn ResolvesClientCert>) -> Arc<rustls::ClientConfig> {
        let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Verifier::new(Trust::Pairing)))
        .with_client_cert_resolver(resolver);
        Arc::new(cfg)
    }

    /// Presents one fixed certificate and key, without checking they match.
    #[derive(Debug)]
    struct Fixed(Option<Arc<CertifiedKey>>);

    impl ResolvesClientCert for Fixed {
        fn resolve(&self, _: &[&[u8]], _: &[rustls::SignatureScheme]) -> Option<Arc<CertifiedKey>> {
            self.0.clone()
        }
        fn has_certs(&self) -> bool {
            self.0.is_some()
        }
    }

    /// Runs a TLS client handshake and one read, so the server gets to check
    /// the client certificate. The client's own result does not matter here.
    async fn tls_handshake(addr: SocketAddr, cfg: Arc<rustls::ClientConfig>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let tcp = TcpStream::connect(addr).await.unwrap();
        let name = ServerName::try_from(SERVER_NAME).unwrap();
        if let Ok(mut s) = TlsConnector::from(cfg).connect(name, tcp).await {
            let _ = s.write_all(b"GET / HTTP/1.1\r\n\r\n").await;
            let _ = s.read(&mut [0; 16]).await;
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn round_trip_over_tls() {
        let cfg = Config::default();
        let (a, b, ta, tb) = pinned_pair();
        let (ida, idb) = (a.device_id(), b.device_id());
        let listener = Listener::bind(local(), &tb).await.unwrap();
        let addr = listener.local_addr();
        let (tx, mut rx) = mpsc::channel(4);
        tokio::spawn(async move {
            let link = listener.accept(&idb, &cfg).await.unwrap();
            run_receiver(link, &idb, &cfg, tx).await
        });
        let outbox = Outbox::new(4);
        outbox.push("สวัสดี\r\n🙂".into()).unwrap();
        let body = async {
            let got = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await;
            assert_eq!(got.unwrap().unwrap().1, "สวัสดี\r\n🙂");
            while !outbox.is_empty() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::select! {
            e = run_sender(|| dial(addr, &ida, &ta, &cfg), &outbox, &ida, &cfg) => panic!("{e}"),
            () = body => {}
        }
    }

    #[tokio::test]
    async fn link_reports_peer_fingerprint() {
        let cfg = Config::default();
        let (a, b, ta, tb) = pinned_pair();
        let listener = Listener::bind(local(), &tb).await.unwrap();
        let addr = listener.local_addr();
        let server = tokio::spawn(async move { listener.accept(PEER, &cfg).await.unwrap() });
        let client = dial(addr, ID, &ta, &cfg).await.unwrap();
        assert_eq!(client.peer_fingerprint(), b.fingerprint());
        assert_eq!(server.await.unwrap().peer_fingerprint(), a.fingerprint());
    }

    fn named(fp: Fingerprint) -> Peer {
        Peer {
            fingerprint: fp,
            name: "test".to_owned(),
        }
    }

    #[tokio::test]
    async fn revoke_refuses_next_handshake() {
        let cfg = Config::default();
        let (a, b) = (Identity::generate(), Identity::generate());
        let ta = Tls::pinned(&a, pins(&[b.fingerprint()]));
        let b_peers = pins(&[a.fingerprint()]);
        let tb = Tls::pinned(&b, b_peers.clone());
        let listener = Listener::bind(local(), &tb).await.unwrap();
        let addr = listener.local_addr();
        tokio::spawn(async move {
            loop {
                let _ = listener.accept(PEER, &cfg).await;
            }
        });
        assert!(dial(addr, ID, &ta, &cfg).await.is_ok());
        assert_eq!(b_peers.revoke(&a.fingerprint()), Ok(true));
        assert!(matches!(
            dial(addr, ID, &ta, &cfg).await,
            Err(TransportError::Untrusted)
        ));
    }

    fn ping(from: &str) -> Envelope {
        Envelope {
            message_id: uuid::Uuid::new_v4(),
            origin_device_id: from.to_owned(),
            sequence: 0,
            body: Body::Ping,
        }
    }

    /// A connected pinned pair: (client link, server link, client peers,
    /// server peers, client id, server id).
    async fn open_pair() -> (WsLink, WsLink, Peers, Peers, String, String) {
        let cfg = Config::default();
        let (a, b) = (Identity::generate(), Identity::generate());
        let (pa, pb) = (pins(&[b.fingerprint()]), pins(&[a.fingerprint()]));
        let (ta, tb) = (Tls::pinned(&a, pa.clone()), Tls::pinned(&b, pb.clone()));
        let listener = Listener::bind(local(), &tb).await.unwrap();
        let addr = listener.local_addr();
        let idb = b.device_id();
        let server = tokio::spawn(async move { listener.accept(&idb, &cfg).await.unwrap() });
        let client = dial(addr, &a.device_id(), &ta, &cfg).await.unwrap();
        (
            client,
            server.await.unwrap(),
            pa,
            pb,
            a.device_id(),
            b.device_id(),
        )
    }

    #[tokio::test]
    async fn revoke_makes_open_link_untrusted() {
        let (mut client, _server, pa, _, ida, _) = open_pair().await;
        assert_eq!(pa.revoke(&pa.list()[0].fingerprint), Ok(true));
        assert!(matches!(
            client.send(&ping(&ida)).await,
            Err(TransportError::Untrusted)
        ));
    }

    #[tokio::test]
    async fn revoke_refuses_next_received_envelope() {
        let (mut client, mut server, _, pb, ida, _) = open_pair().await;
        let reader = tokio::spawn(async move { server.recv().await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(pb.revoke(&pb.list()[0].fingerprint), Ok(true));
        client.send(&ping(&ida)).await.unwrap();
        assert!(matches!(
            reader.await.unwrap(),
            Err(TransportError::Untrusted)
        ));
    }

    #[tokio::test]
    async fn envelope_with_other_device_id_is_untrusted() {
        let (mut client, mut server, _, _, ida, _) = open_pair().await;
        client.send(&ping(&ida)).await.unwrap();
        assert!(server.recv().await.is_ok());
        client.send(&ping(ID)).await.unwrap();
        assert!(matches!(
            server.recv().await,
            Err(TransportError::Untrusted)
        ));
    }

    #[tokio::test]
    async fn new_peer_connects_on_existing_listener() {
        let cfg = Config::default();
        let (a, b) = (Identity::generate(), Identity::generate());
        let ta = Tls::pinned(&a, pins(&[b.fingerprint()]));
        let b_peers = pins(&[]);
        let tb = Tls::pinned(&b, b_peers.clone());
        let listener = Listener::bind(local(), &tb).await.unwrap();
        let addr = listener.local_addr();
        b_peers.add(named(a.fingerprint())).unwrap();
        let server = tokio::spawn(async move { listener.accept(PEER, &cfg).await.map(|_| ()) });
        assert!(dial(addr, ID, &ta, &cfg).await.is_ok());
        assert!(server.await.unwrap().is_ok());
    }

    #[tokio::test]
    async fn pinned_client_refuses_other_server() {
        let cfg = Config::default();
        let (_, _, _, tb) = pinned_pair();
        let other = Identity::generate();
        let tc = Tls::pinned(&Identity::generate(), pins(&[other.fingerprint()]));
        let listener = Listener::bind(local(), &tb).await.unwrap();
        let addr = listener.local_addr();
        tokio::spawn(async move { listener.accept(PEER, &cfg).await });
        assert!(matches!(
            dial(addr, ID, &tc, &cfg).await,
            Err(TransportError::Untrusted)
        ));
    }

    #[tokio::test]
    async fn unknown_client_is_untrusted_on_both_sides() {
        let cfg = Config::default();
        let (_, b, _, tb) = pinned_pair();
        let tc = Tls::pinned(&Identity::generate(), pins(&[b.fingerprint()]));
        let listener = Listener::bind(local(), &tb).await.unwrap();
        let addr = listener.local_addr();
        let server = tokio::spawn(async move { listener.accept(PEER, &cfg).await });
        assert!(matches!(
            dial(addr, ID, &tc, &cfg).await,
            Err(TransportError::Untrusted)
        ));
        assert!(matches!(
            server.await.unwrap(),
            Err(TransportError::Untrusted)
        ));
    }

    #[tokio::test]
    async fn server_refuses_client_without_cert() {
        let cfg = Config::default();
        let (_, _, _, tb) = pinned_pair();
        let listener = Listener::bind(local(), &tb).await.unwrap();
        let addr = listener.local_addr();
        let server = tokio::spawn(async move { listener.accept(PEER, &cfg).await });
        tls_handshake(addr, custom_client(Arc::new(Fixed(None)))).await;
        assert!(matches!(
            server.await.unwrap(),
            Err(TransportError::Untrusted)
        ));
    }

    #[tokio::test]
    async fn cert_without_its_key_is_refused() {
        let cfg = Config::default();
        let (a, _, _, tb) = pinned_pair();
        let thief = Identity::generate();
        let key = rustls::crypto::ring::default_provider()
            .key_provider
            .load_private_key(thief.key())
            .unwrap();
        // a's pinned certificate, signed with the thief's key.
        let stolen = CertifiedKey::new(vec![a.cert.clone()], key);
        let listener = Listener::bind(local(), &tb).await.unwrap();
        let addr = listener.local_addr();
        let server = tokio::spawn(async move { listener.accept(PEER, &cfg).await });
        tls_handshake(addr, custom_client(Arc::new(Fixed(Some(Arc::new(stolen)))))).await;
        assert!(matches!(
            server.await.unwrap(),
            Err(TransportError::Untrusted)
        ));
    }

    #[tokio::test]
    async fn plaintext_client_is_refused() {
        let cfg = Config::default();
        let (_, _, _, tb) = pinned_pair();
        let listener = Listener::bind(local(), &tb).await.unwrap();
        let addr = listener.local_addr();
        let server = tokio::spawn(async move { listener.accept(PEER, &cfg).await });
        let tcp = TcpStream::connect(addr).await.unwrap();
        assert!(
            tokio_tungstenite::client_async(format!("ws://{addr}/"), tcp)
                .await
                .is_err()
        );
        assert!(server.await.unwrap().is_err());
    }

    #[tokio::test]
    async fn binds_lan_address() {
        let (_, _, _, tb) = pinned_pair();
        let any = "0.0.0.0:0".parse().unwrap();
        assert!(Listener::bind(any, &tb).await.is_ok());
    }

    #[tokio::test]
    async fn dial_times_out_on_silent_server() {
        let cfg = Config {
            connect_timeout: Duration::from_millis(200),
            ..Config::default()
        };
        let (_, _, ta, _) = pinned_pair();
        // Bound but never accepted: TCP connects, the handshake never answers.
        let silent = tokio::net::TcpListener::bind(local()).await.unwrap();
        let addr = silent.local_addr().unwrap();
        assert!(matches!(
            dial(addr, ID, &ta, &cfg).await,
            Err(TransportError::Timeout)
        ));
    }

    #[tokio::test]
    async fn closed_when_peer_drops() {
        let cfg = Config::default();
        let (_, _, ta, tb) = pinned_pair();
        let listener = Listener::bind(local(), &tb).await.unwrap();
        let addr = listener.local_addr();
        let server = tokio::spawn(async move {
            drop(listener.accept(PEER, &cfg).await.unwrap());
        });
        let mut client = dial(addr, ID, &ta, &cfg).await.unwrap();
        server.await.unwrap();
        assert!(matches!(client.recv().await, Err(TransportError::Closed)));
    }

    #[tokio::test]
    async fn malformed_frame_gets_reject() {
        let cfg = Config::default();
        let (_, _, ta, tb) = pinned_pair();
        let listener = Listener::bind(local(), &tb).await.unwrap();
        let addr = listener.local_addr();
        let server = tokio::spawn(async move {
            let mut link = listener.accept(PEER, &cfg).await.unwrap();
            link.recv().await
        });
        let mut raw = raw_client(addr, &ta).await;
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
        let (_, _, ta, tb) = pinned_pair();
        let listener = Listener::bind(local(), &tb).await.unwrap();
        let addr = listener.local_addr();
        let server = tokio::spawn(async move {
            let mut link = listener.accept(PEER, &cfg).await.unwrap();
            link.recv().await
        });
        let mut raw = raw_client(addr, &ta).await;
        let big = "a".repeat(crate::protocol::MAX_FRAME + 1);
        let _ = raw.send(Message::text(big)).await;
        assert!(server.await.unwrap().is_err());
    }

    #[tokio::test]
    async fn honest_pair_sees_same_binding() {
        let cfg = Config::default();
        let (a, b) = (Identity::generate(), Identity::generate());
        let listener = PairingListener::bind(local(), &b).await.unwrap();
        let addr = listener.local_addr();
        let server = tokio::spawn(async move { listener.accept(&cfg).await.unwrap() });
        let client = dial_pairing(addr, &a, &cfg).await.unwrap();
        let server = server.await.unwrap();
        assert_eq!(client.channel_binding(), server.channel_binding());
        assert_eq!(client.peer_fingerprint(), b.fingerprint());
        assert_eq!(server.peer_fingerprint(), a.fingerprint());
    }

    #[tokio::test]
    async fn mitm_proxy_gets_different_bindings() {
        let cfg = Config::default();
        let (a, b, m) = (
            Identity::generate(),
            Identity::generate(),
            Identity::generate(),
        );
        let lb = PairingListener::bind(local(), &b).await.unwrap();
        let b_addr = lb.local_addr();
        let lm = PairingListener::bind(local(), &m).await.unwrap();
        let m_addr = lm.local_addr();
        let at_b = tokio::spawn(async move { lb.accept(&cfg).await.unwrap() });
        // The attacker answers A and dials B with its own identity.
        let mitm = tokio::spawn(async move {
            let to_a = lm.accept(&cfg).await.unwrap();
            let to_b = dial_pairing(b_addr, &m, &cfg).await.unwrap();
            (to_a, to_b)
        });
        let at_a = dial_pairing(m_addr, &a, &cfg).await.unwrap();
        let _held = mitm.await.unwrap();
        let at_b = at_b.await.unwrap();
        assert_ne!(at_a.channel_binding(), at_b.channel_binding());
        assert_ne!(at_a.peer_fingerprint(), b.fingerprint());
        assert_ne!(at_b.peer_fingerprint(), a.fingerprint());
    }

    type Log = Arc<std::sync::Mutex<Vec<u8>>>;

    /// Copies `from` to `to`, recording every byte into `log`.
    async fn copy_recording(
        mut from: impl tokio::io::AsyncRead + Unpin,
        mut to: impl tokio::io::AsyncWrite + Unpin,
        log: Log,
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut buf = [0; 4096];
        while let Ok(n @ 1..) = from.read(&mut buf).await {
            log.lock().unwrap().extend_from_slice(&buf[..n]);
            if to.write_all(&buf[..n]).await.is_err() {
                break;
            }
        }
    }

    /// Forwards one TCP connection to `to` and records the bytes each side
    /// sent: (proxy address, client to server, server to client).
    async fn recording_proxy(to: SocketAddr) -> (SocketAddr, Log, Log) {
        let front = tokio::net::TcpListener::bind(local()).await.unwrap();
        let addr = front.local_addr().unwrap();
        let (up, down) = (Log::default(), Log::default());
        let (rec_up, rec_down) = (up.clone(), down.clone());
        tokio::spawn(async move {
            let (client, _) = front.accept().await.unwrap();
            let server = TcpStream::connect(to).await.unwrap();
            let (cr, cw) = client.into_split();
            let (sr, sw) = server.into_split();
            tokio::spawn(copy_recording(sr, cw, rec_down));
            copy_recording(cr, sw, rec_up).await;
        });
        (addr, up, down)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn replayed_bytes_fail_handshake() {
        use tokio::io::AsyncWriteExt;
        let cfg = Config::default();
        let (a, b, ta, tb) = pinned_pair();
        let (ida, idb) = (a.device_id(), b.device_id());
        let idb2 = idb.clone();
        let listener = Arc::new(Listener::bind(local(), &tb).await.unwrap());
        let target = listener.local_addr();
        let (proxy, log, _) = recording_proxy(target).await;
        let (tx, mut rx) = mpsc::channel(4);
        let first = listener.clone();
        let tx1 = tx.clone();
        tokio::spawn(async move {
            let link = first.accept(&idb, &cfg).await.unwrap();
            run_receiver(link, &idb, &cfg, tx1).await
        });
        let outbox = Outbox::new(4);
        outbox.push("secret".into()).unwrap();
        let body = async {
            assert_eq!(rx.recv().await.unwrap().1, "secret");
            while !outbox.is_empty() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::select! {
            e = run_sender(|| dial(proxy, &ida, &ta, &cfg), &outbox, &ida, &cfg) => panic!("{e}"),
            () = body => {}
        }
        let recorded = log.lock().unwrap().clone();
        assert!(!recorded.is_empty());
        // Replay the whole recorded client side on a fresh connection.
        let second = tokio::spawn(async move {
            match listener.accept(&idb2, &cfg).await {
                Ok(link) => run_receiver(link, &idb2, &cfg, tx).await,
                Err(e) => e,
            }
        });
        let mut replay = TcpStream::connect(target).await.unwrap();
        let _ = replay.write_all(&recorded).await;
        let ended = tokio::time::timeout(Duration::from_secs(2), second).await;
        // The listener refuses the replay at once; a working replay would
        // run the receiver past this timeout.
        assert!(ended.expect("replay was not refused").is_ok());
        assert!(rx.try_recv().is_err(), "replay delivered a message");
    }

    fn contains(haystack: &[u8], needle: &[u8]) -> bool {
        haystack.windows(needle.len()).any(|w| w == needle)
    }

    /// True when `bytes` is a run of TLS records (content type, legacy
    /// version 3.x, length). The last record may be cut short by the capture.
    fn only_tls_records(bytes: &[u8]) -> bool {
        let mut rest = bytes;
        while !rest.is_empty() {
            let typed = matches!(rest[0], 0x14..=0x17);
            if !typed || rest.get(1).is_some_and(|&v| v != 0x03) {
                return false;
            }
            let Some(len) = rest.get(3..5) else {
                return true;
            };
            let end = 5 + usize::from(u16::from_be_bytes([len[0], len[1]]));
            rest = rest.get(end..).unwrap_or_default();
        }
        !bytes.is_empty()
    }

    #[test]
    fn tls_record_check_refuses_plaintext() {
        // Handshake record, then application data, then a cut-off record.
        let tls = [
            0x16, 0x03, 0x01, 0x00, 0x02, 0xaa, 0xbb, 0x17, 0x03, 0x03, 0x00, 0x01, 0xcc, 0x17,
            0x03, 0x03, 0x00, 0x09, 0xdd,
        ];
        assert!(only_tls_records(&tls));
        assert!(!only_tls_records(b""));
        assert!(!only_tls_records(br#"{"type":"clipboard.sync"}"#));
        // An unmasked WebSocket text frame from a server.
        assert!(!only_tls_records(&[
            0x81, 0x05, b'h', b'e', b'l', b'l', b'o'
        ]));
        // A valid record followed by plaintext.
        assert!(!only_tls_records(&[
            0x17, 0x03, 0x03, 0x00, 0x01, 0x00, b'G', b'E', b'T', b' ', b'/'
        ]));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn wire_carries_no_plaintext() {
        const MARKER: &str = "pv10-plaintext-marker";
        let cfg = Config::default();
        let (a, b, ta, tb) = pinned_pair();
        let (ida, idb) = (a.device_id(), b.device_id());
        let idb2 = idb.clone();
        let listener = Listener::bind(local(), &tb).await.unwrap();
        let (proxy, sent, received) = recording_proxy(listener.local_addr()).await;
        let (tx, mut rx) = mpsc::channel(4);
        tokio::spawn(async move {
            let link = listener.accept(&idb2, &cfg).await.unwrap();
            run_receiver(link, &idb2, &cfg, tx).await
        });
        let outbox = Outbox::new(4);
        outbox.push(MARKER.into()).unwrap();
        let body = async {
            assert_eq!(rx.recv().await.unwrap().1, MARKER);
            while !outbox.is_empty() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        let run = async {
            tokio::select! {
                e = run_sender(|| dial(proxy, &ida, &ta, &cfg), &outbox, &ida, &cfg) => panic!("{e}"),
                () = body => {}
            }
        };
        tokio::time::timeout(Duration::from_secs(10), run)
            .await
            .expect("sync did not finish");
        let needles = [MARKER, "clipboard.sync", ida.as_str(), idb.as_str()];
        // The JSON holds each needle. Client frames are masked (RFC 6455), so
        // the needle search alone proves little for that side; the TLS record
        // check below is what shows both sides are encrypted.
        let plain = crate::protocol::encode(&crate::protocol::Envelope {
            message_id: uuid::Uuid::new_v4(),
            origin_device_id: ida.clone(),
            sequence: 0,
            body: Body::ClipboardSync {
                text: format!("{MARKER} {idb}"),
            },
        });
        for n in needles {
            assert!(contains(&plain, n.as_bytes()), "{n} not in plaintext");
        }
        let sent = sent.lock().unwrap().clone();
        let received = received.lock().unwrap().clone();
        for (side, bytes) in [("client", &sent), ("server", &received)] {
            assert!(
                only_tls_records(bytes),
                "{side} bytes are not all TLS records"
            );
            for n in needles {
                assert!(!contains(bytes, n.as_bytes()), "{n} in {side} bytes");
            }
        }
    }

    #[tokio::test]
    async fn silent_connection_does_not_block_accept() {
        let cfg = Config::default();
        let (_, _, ta, tb) = pinned_pair();
        let listener = Listener::bind(local(), &tb).await.unwrap();
        let addr = listener.local_addr();
        let server = tokio::spawn(async move { listener.accept(PEER, &cfg).await });
        // Connects and never speaks: must not hold the listener for 5 s.
        let _silent = TcpStream::connect(addr).await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        let client = tokio::time::timeout(Duration::from_secs(1), dial(addr, ID, &ta, &cfg)).await;
        assert!(client.expect("dial blocked by a silent peer").is_ok());
        let accepted = tokio::time::timeout(Duration::from_secs(1), server).await;
        assert!(accepted.expect("accept blocked").unwrap().is_ok());
    }
}
