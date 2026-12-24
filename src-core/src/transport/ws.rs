use std::future::ready;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use pastevia_proto::link::{self, io_err, tls_client, ws_client, ws_server};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;
use tokio::time::timeout;
use tokio_rustls::{TlsAcceptor, TlsStream};

use super::gate::Gate;
use super::tls::{Identity, Tls, Trust};
use super::{Config, Pins, TransportError};

pub type WsLink<S = TcpStream> = link::WsLink<S>;
pub type PairingLink<S = TcpStream> = link::PairingLink<S>;

pub(crate) async fn tls_connect(
    addr: SocketAddr,
    tls: &Tls,
) -> Result<tokio_rustls::client::TlsStream<TcpStream>, TransportError> {
    let tcp = TcpStream::connect(addr)
        .await
        .map_err(|_| TransportError::Io)?;
    tls_client(tcp, tls).await
}

pub async fn dial(
    addr: SocketAddr,
    own_id: &str,
    tls: &Tls,
    cfg: &Config,
) -> Result<WsLink, TransportError> {
    let connect = async {
        let stream = TlsStream::Client(tls_connect(addr, tls).await?);
        ws_client(stream, own_id, tls).await
    };
    timeout(cfg.connect_timeout, connect)
        .await
        .map_err(|_| TransportError::Timeout)?
}

pub async fn dial_stream<S: AsyncRead + AsyncWrite + Unpin>(
    io: S,
    own_id: &str,
    tls: &Tls,
    cfg: &Config,
) -> Result<WsLink<S>, TransportError> {
    timeout(cfg.relay_timeout, link::client(io, own_id, tls))
        .await
        .map_err(|_| TransportError::Timeout)?
}

pub async fn accept_stream<S: AsyncRead + AsyncWrite + Unpin>(
    io: S,
    own_id: &str,
    tls: &Tls,
) -> Result<WsLink<S>, TransportError> {
    link::server(io, own_id, tls).await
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

fn source(addr: SocketAddr) -> IpAddr {
    addr.ip().to_canonical()
}

struct Front<T> {
    tcp: TcpListener,
    addr: SocketAddr,
    acceptor: TlsAcceptor,
    gate: Gate<IpAddr>,
    pending: tokio::sync::Mutex<JoinSet<Result<T, TransportError>>>,
}

impl<T: Send + 'static> Front<T> {
    async fn bind(addr: SocketAddr, tls: &Tls) -> Result<Self, TransportError> {
        let tcp = TcpListener::bind(addr)
            .await
            .map_err(|_| TransportError::Io)?;
        let addr = tcp.local_addr().map_err(|_| TransportError::Io)?;
        Ok(Self {
            tcp,
            addr,
            acceptor: TlsAcceptor::from(tls.server()),
            gate: Gate::default(),
            pending: tokio::sync::Mutex::new(JoinSet::new()),
        })
    }

    async fn accept<F>(
        &self,
        limit: Duration,
        finish: impl Fn(TlsStream<TcpStream>) -> F + Clone + Send + 'static,
    ) -> Result<T, TransportError>
    where
        F: Future<Output = Result<T, TransportError>> + Send + 'static,
    {
        let mut pending = self.pending.lock().await;
        loop {
            tokio::select! {
                Some(done) = pending.join_next() => return done.unwrap_or(Err(TransportError::Io)),
                r = self.tcp.accept() => {
                    let (tcp, from) = r.map_err(|_| TransportError::Io)?;
                    let Some(pass) = self.gate.enter(source(from)) else {
                        continue;
                    };
                    let tls = self.acceptor.accept(tcp);
                    let finish = finish.clone();
                    pending.spawn(pass.run(limit, async move {
                        let stream = tls.await.map_err(io_err)?;
                        finish(TlsStream::Server(stream)).await
                    }));
                }
            }
        }
    }
}

pub struct PairingListener(Front<PairingLink>);

impl PairingListener {
    pub async fn bind(addr: SocketAddr, identity: &Identity) -> Result<Self, TransportError> {
        Front::bind(addr, &Tls::new(identity, Trust::Pairing))
            .await
            .map(Self)
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.0.addr
    }

    pub async fn accept(&self, cfg: &Config) -> Result<PairingLink, TransportError> {
        let finish = |stream| ready(PairingLink::new(stream));
        self.0.accept(cfg.accept_timeout, finish).await
    }
}

pub struct Listener {
    front: Front<WsLink>,
    peers: Option<Pins>,
}

impl Listener {
    pub async fn bind(addr: SocketAddr, tls: &Tls) -> Result<Self, TransportError> {
        Ok(Self {
            front: Front::bind(addr, tls).await?,
            peers: tls.peers(),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.front.addr
    }

    pub async fn accept(&self, own_id: &str, cfg: &Config) -> Result<WsLink, TransportError> {
        let (own_id, peers) = (own_id.to_owned(), self.peers.clone());
        let finish = move |stream| {
            let (own_id, peers) = (own_id.clone(), peers.clone());
            async move { ws_server(stream, &own_id, peers).await }
        };
        self.front.accept(cfg.accept_timeout, finish).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::budget::space;
    use crate::protocol::{Body, Envelope, Reason, decode, encode};
    use crate::transport::peers::pins;
    use crate::transport::tls::{Fingerprint, Identity, SERVER_NAME, Tls, Trust, Verifier};
    use crate::transport::{Config, Link, Outbox, run_receiver, run_sender};
    use crate::transport::{PairingListener, dial_pairing};
    use crate::transport::{Peer, Peers};
    use futures_util::{SinkExt, StreamExt};
    use rustls::client::ResolvesClientCert;
    use rustls::pki_types::ServerName;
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
            run_receiver(link, &idb, &cfg, space, tx).await
        });
        let outbox = Outbox::new(4);
        outbox.push("สวัสดี\r\n🙂".into()).unwrap();
        let body = async {
            let got = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await;
            assert_eq!(got.unwrap().unwrap().text(), "สวัสดี\r\n🙂");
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
            kind: crate::transport::Kind::App,
            origin: crate::transport::Origin::Lan,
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
            Err(TransportError::Refused)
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
            Err(TransportError::Refused)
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
            run_receiver(link, &idb, &cfg, space, tx1).await
        });
        let outbox = Outbox::new(4);
        outbox.push("secret".into()).unwrap();
        let body = async {
            assert_eq!(rx.recv().await.unwrap().text(), "secret");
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
        let second = tokio::spawn(async move {
            match listener.accept(&idb2, &cfg).await {
                Ok(link) => run_receiver(link, &idb2, &cfg, space, tx).await,
                Err(e) => e,
            }
        });
        let mut replay = TcpStream::connect(target).await.unwrap();
        let _ = replay.write_all(&recorded).await;
        let ended = tokio::time::timeout(Duration::from_secs(2), second).await;
        assert!(ended.expect("replay was not refused").is_ok());
        assert!(rx.try_recv().is_err(), "replay delivered a message");
    }

    fn contains(haystack: &[u8], needle: &[u8]) -> bool {
        haystack.windows(needle.len()).any(|w| w == needle)
    }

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
        let tls = [
            0x16, 0x03, 0x01, 0x00, 0x02, 0xaa, 0xbb, 0x17, 0x03, 0x03, 0x00, 0x01, 0xcc, 0x17,
            0x03, 0x03, 0x00, 0x09, 0xdd,
        ];
        assert!(only_tls_records(&tls));
        assert!(!only_tls_records(b""));
        assert!(!only_tls_records(br#"{"type":"clipboard.sync"}"#));
        assert!(!only_tls_records(&[
            0x81, 0x05, b'h', b'e', b'l', b'l', b'o'
        ]));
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
            run_receiver(link, &idb2, &cfg, space, tx).await
        });
        let outbox = Outbox::new(4);
        outbox.push(MARKER.into()).unwrap();
        let body = async {
            assert_eq!(rx.recv().await.unwrap().text(), MARKER);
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
        let _silent = TcpStream::connect(addr).await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        let client = tokio::time::timeout(Duration::from_secs(1), dial(addr, ID, &ta, &cfg)).await;
        assert!(client.expect("dial blocked by a silent peer").is_ok());
        let accepted = tokio::time::timeout(Duration::from_secs(1), server).await;
        assert!(accepted.expect("accept blocked").unwrap().is_ok());
    }

    async fn closed(mut tcp: TcpStream, within: Duration) -> bool {
        use tokio::io::AsyncReadExt;
        let read = tokio::time::timeout(within, tcp.read(&mut [0; 1])).await;
        matches!(read, Ok(Ok(0) | Err(_)))
    }

    fn keep_accepting(listener: Listener, cfg: Config) -> mpsc::UnboundedReceiver<WsLink> {
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            loop {
                if let Ok(link) = listener.accept(PEER, &cfg).await {
                    let _ = tx.send(link);
                }
            }
        });
        rx
    }

    async fn delayed(
        mut from: impl AsyncRead + Unpin + Send + 'static,
        mut to: impl AsyncWrite + Unpin + Send + 'static,
        delay: Duration,
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (tx, mut rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Some((due, bytes)) = rx.recv().await {
                tokio::time::sleep_until(due).await;
                let bytes: Vec<u8> = bytes;
                if to.write_all(&bytes).await.is_err() {
                    return;
                }
            }
        });
        let mut buf = vec![0; 16 * 1024];
        while let Ok(n @ 1..) = from.read(&mut buf).await {
            let due = tokio::time::Instant::now() + delay;
            if tx.send((due, buf[..n].to_vec())).is_err() {
                return;
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn slow_relay_handshake_completes() {
        let one_way = Duration::from_millis(150 + 1_350);
        let (_, _, ta, tb) = pinned_pair();
        let cfg = Config::default();
        let (near, a) = duplex(64 * 1024);
        let (far, b) = duplex(64 * 1024);
        let ((ar, aw), (br, bw)) = (tokio::io::split(a), tokio::io::split(b));
        tokio::spawn(delayed(ar, bw, one_way));
        tokio::spawn(delayed(br, aw, one_way));
        let start = tokio::time::Instant::now();
        let pass = Gate::default().enter(1).unwrap();
        let (dialed, accepted) = tokio::join!(
            dial_stream(near, ID, &ta, &cfg),
            pass.run(cfg.relay_timeout, accept_stream(far, PEER, &tb))
        );
        assert!(dialed.is_ok() && accepted.is_ok());
        let took = start.elapsed();
        assert!(took > Duration::from_secs(5) && took < Duration::from_secs(10));
    }

    #[test]
    fn source_is_the_full_canonical_address() {
        let of = |s: &str| super::source(s.parse().unwrap());
        assert_eq!(of("[::ffff:192.168.1.5]:1"), of("192.168.1.5:2"));
        assert_ne!(of("[fe80::1]:1"), of("[fe80::2]:1"));
    }

    #[tokio::test]
    async fn third_pending_connection_from_one_address_is_closed() {
        let (_, _, _, tb) = pinned_pair();
        let listener = Listener::bind(local(), &tb).await.unwrap();
        let addr = listener.local_addr();
        let _links = keep_accepting(listener, Config::default());
        let one = TcpStream::connect(addr).await.unwrap();
        let _two = TcpStream::connect(addr).await.unwrap();
        let three = TcpStream::connect(addr).await.unwrap();
        assert!(closed(three, Duration::from_millis(500)).await);
        assert!(!closed(one, Duration::from_millis(100)).await);
    }

    #[tokio::test]
    async fn peer_stalled_before_websocket_does_not_block_accept() {
        let cfg = Config::default();
        let (_, _, ta, tb) = pinned_pair();
        let listener = Listener::bind(local(), &tb).await.unwrap();
        let addr = listener.local_addr();
        let mut links = keep_accepting(listener, cfg);
        let _stalled = tls_connect(addr, &ta).await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        let client = tokio::time::timeout(Duration::from_secs(1), dial(addr, ID, &ta, &cfg)).await;
        assert!(client.expect("blocked by a stalled peer").is_ok());
        assert!(links.recv().await.is_some());
    }

    #[tokio::test]
    async fn stalled_handshakes_are_closed_at_the_deadline() {
        use tokio::io::AsyncWriteExt;
        let cfg = Config {
            accept_timeout: Duration::from_millis(200),
            ..Config::default()
        };
        let (_, _, _, tb) = pinned_pair();
        let listener = Listener::bind(local(), &tb).await.unwrap();
        let addr = listener.local_addr();
        let _links = keep_accepting(listener, cfg);
        let silent = TcpStream::connect(addr).await.unwrap();
        let mut half = TcpStream::connect(addr).await.unwrap();
        half.write_all(&[0x16, 3, 1, 2, 0, 1]).await.unwrap();
        let within = Duration::from_secs(1);
        let ended = tokio::join!(closed(silent, within), closed(half, within));
        assert_eq!(ended, (true, true));
    }

    use tokio::io::{AsyncRead, AsyncWrite, DuplexStream, duplex};

    const RELAY_BUF: usize = 64 * 1024;

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    enum Act {
        #[default]
        Pass,
        Flip,
        Repeat,
        Drop,
        Swap,
        Close,
    }

    #[derive(Clone, Default)]
    struct Relay {
        up: Log,
        down: Log,
        act: Arc<std::sync::Mutex<Act>>,
        held: Arc<std::sync::Mutex<Option<Vec<u8>>>>,
    }

    impl Relay {
        fn arm(&self, act: Act) {
            *self.act.lock().unwrap() = act;
        }

        fn apply(&self, mut record: Vec<u8>) -> Option<Vec<Vec<u8>>> {
            if record[0] != 0x17 {
                return Some(vec![record]);
            }
            let mut held = self.held.lock().unwrap();
            if let Some(first) = held.take() {
                return Some(vec![record, first]);
            }
            let act = std::mem::take(&mut *self.act.lock().unwrap());
            match act {
                Act::Pass => Some(vec![record]),
                Act::Flip => {
                    record[5] ^= 1;
                    Some(vec![record])
                }
                Act::Repeat => Some(vec![record.clone(), record]),
                Act::Drop => Some(vec![]),
                Act::Swap => {
                    *held = Some(record);
                    Some(vec![])
                }
                Act::Close => None,
            }
        }
    }

    fn relay_ends(buf: usize) -> (DuplexStream, DuplexStream, DuplexStream, DuplexStream) {
        let (a, a_relay) = duplex(buf);
        let (b_relay, b) = duplex(buf);
        (a, a_relay, b_relay, b)
    }

    async fn read_record(from: &mut (impl AsyncRead + Unpin)) -> Option<Vec<u8>> {
        use tokio::io::AsyncReadExt;
        let mut record = vec![0; 5];
        from.read_exact(&mut record).await.ok()?;
        let len = usize::from(u16::from_be_bytes([record[3], record[4]]));
        record.resize(5 + len, 0);
        from.read_exact(&mut record[5..]).await.ok()?;
        Some(record)
    }

    async fn forward_records(
        mut from: impl AsyncRead + Unpin,
        mut to: impl AsyncWrite + Unpin,
        relay: Relay,
    ) {
        use tokio::io::AsyncWriteExt;
        while let Some(record) = read_record(&mut from).await {
            relay.up.lock().unwrap().extend_from_slice(&record);
            let Some(outs) = relay.apply(record) else {
                let _ = to.shutdown().await;
                return;
            };
            for out in outs {
                if to.write_all(&out).await.is_err() {
                    return;
                }
            }
        }
    }

    async fn relayed_pair(
        ta: &Tls,
        tb: &Tls,
        ida: &str,
        idb: &str,
        relay: &Relay,
        buf: usize,
    ) -> (WsLink<DuplexStream>, WsLink<DuplexStream>) {
        let cfg = Config::default();
        let (a, a_relay, b_relay, b) = relay_ends(buf);
        let (ar, aw) = tokio::io::split(a_relay);
        let (br, bw) = tokio::io::split(b_relay);
        tokio::spawn(forward_records(ar, bw, relay.clone()));
        tokio::spawn(copy_recording(br, aw, relay.down.clone()));
        let (la, lb) = tokio::join!(dial_stream(a, ida, ta, &cfg), accept_stream(b, idb, tb));
        (la.unwrap(), lb.unwrap())
    }

    fn text_from(from: &str, text: &str) -> Envelope {
        Envelope {
            message_id: uuid::Uuid::new_v4(),
            origin_device_id: from.to_owned(),
            sequence: 0,
            body: Body::ClipboardSync {
                text: text.to_owned(),
            },
        }
    }

    fn text_of(e: &Envelope) -> &str {
        match &e.body {
            Body::ClipboardSync { text } => text,
            other => panic!("not a text envelope: {other:?}"),
        }
    }

    #[tokio::test]
    async fn relay_round_trip_both_ways() {
        let (a, b, ta, tb) = pinned_pair();
        let (ida, idb) = (a.device_id(), b.device_id());
        let relay = Relay::default();
        let (mut la, mut lb) = relayed_pair(&ta, &tb, &ida, &idb, &relay, RELAY_BUF).await;
        assert_eq!(la.peer_fingerprint(), b.fingerprint());
        assert_eq!(lb.peer_fingerprint(), a.fingerprint());
        la.send(&text_from(&ida, "pv27-a-to-b")).await.unwrap();
        assert_eq!(text_of(&lb.recv().await.unwrap()), "pv27-a-to-b");
        lb.send(&text_from(&idb, "pv27-b-to-a")).await.unwrap();
        assert_eq!(text_of(&la.recv().await.unwrap()), "pv27-b-to-a");
    }

    #[tokio::test]
    async fn silent_stream_times_out() {
        let cfg = Config {
            relay_timeout: Duration::from_millis(100),
            ..Config::default()
        };
        let (_, _, ta, _) = pinned_pair();
        let (a, _held_a) = duplex(1024);
        let dialed = tokio::time::timeout(Duration::from_secs(1), dial_stream(a, ID, &ta, &cfg));
        assert!(matches!(
            dialed.await.expect("dial_stream ignored its timeout"),
            Err(TransportError::Timeout)
        ));
    }

    #[tokio::test]
    async fn large_envelope_over_small_buffer() {
        let (a, b, ta, tb) = pinned_pair();
        let (ida, idb) = (a.device_id(), b.device_id());
        let relay = Relay::default();
        let (mut la, mut lb) = relayed_pair(&ta, &tb, &ida, &idb, &relay, 4096).await;
        let big = "a".repeat(crate::protocol::MAX_TEXT_BYTES);
        let envelope = text_from(&ida, &big);
        let send = la.send(&envelope);
        let (sent, got) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(send, lb.recv())
        })
        .await
        .expect("large envelope stalled");
        sent.unwrap();
        assert_eq!(text_of(&got.unwrap()), big);
    }

    async fn armed_outcome(act: Act, sends: usize) -> (usize, TransportError) {
        let (a, b, ta, tb) = pinned_pair();
        let (ida, idb) = (a.device_id(), b.device_id());
        let relay = Relay::default();
        let (mut la, mut lb) = relayed_pair(&ta, &tb, &ida, &idb, &relay, RELAY_BUF).await;
        la.send(&text_from(&ida, "control")).await.unwrap();
        assert_eq!(text_of(&lb.recv().await.unwrap()), "control");
        relay.arm(act);
        for i in 0..sends {
            la.send(&text_from(&ida, &format!("armed-{i}")))
                .await
                .unwrap();
        }
        let outcome = async {
            let mut delivered = 0;
            loop {
                match lb.recv().await {
                    Ok(_) => delivered += 1,
                    Err(e) => return (delivered, e),
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(2), outcome)
            .await
            .expect("receiver neither failed nor closed")
    }

    #[tokio::test]
    async fn tampered_record_is_rejected() {
        assert_eq!(armed_outcome(Act::Flip, 1).await.0, 0);
    }

    #[tokio::test]
    async fn replayed_record_is_rejected() {
        let (delivered, e) = armed_outcome(Act::Repeat, 1).await;
        assert!(delivered <= 1);
        assert_ne!(e, TransportError::Closed);
    }

    #[tokio::test]
    async fn dropped_record_is_rejected() {
        let (delivered, e) = armed_outcome(Act::Drop, 2).await;
        assert_eq!(delivered, 0);
        assert_ne!(e, TransportError::Closed);
    }

    #[tokio::test]
    async fn reordered_records_are_rejected() {
        let (delivered, e) = armed_outcome(Act::Swap, 2).await;
        assert_eq!(delivered, 0);
        assert_ne!(e, TransportError::Closed);
    }

    #[tokio::test]
    async fn relay_close_ends_link() {
        let (delivered, _) = armed_outcome(Act::Close, 1).await;
        assert_eq!(delivered, 0);
    }

    #[tokio::test]
    async fn relay_sees_only_tls_records() {
        const MARKER: &str = "pv27-plaintext-marker";
        let (a, b, ta, tb) = pinned_pair();
        let (ida, idb) = (a.device_id(), b.device_id());
        let relay = Relay::default();
        let (mut la, mut lb) = relayed_pair(&ta, &tb, &ida, &idb, &relay, RELAY_BUF).await;
        la.send(&text_from(&ida, MARKER)).await.unwrap();
        assert_eq!(text_of(&lb.recv().await.unwrap()), MARKER);
        lb.send(&text_from(&idb, MARKER)).await.unwrap();
        assert_eq!(text_of(&la.recv().await.unwrap()), MARKER);
        let needles = [MARKER, "clipboard.sync", ida.as_str(), idb.as_str()];
        for (side, log) in [("up", &relay.up), ("down", &relay.down)] {
            let bytes = log.lock().unwrap().clone();
            assert!(
                only_tls_records(&bytes),
                "{side} bytes are not all TLS records"
            );
            for n in needles {
                assert!(!contains(&bytes, n.as_bytes()), "{n} in {side} bytes");
            }
        }
    }

    #[tokio::test]
    async fn relay_check_bites_without_tls() {
        const MARKER: &str = "pv27-plaintext-marker";
        let (a, a_relay, b_relay, b) = relay_ends(RELAY_BUF);
        let (up, down) = (Log::default(), Log::default());
        let (ar, aw) = tokio::io::split(a_relay);
        let (br, bw) = tokio::io::split(b_relay);
        tokio::spawn(copy_recording(ar, bw, up));
        tokio::spawn(copy_recording(br, aw, down.clone()));
        let (client, server) = tokio::join!(
            tokio_tungstenite::client_async(format!("wss://{SERVER_NAME}/"), a),
            tokio_tungstenite::accept_async(b)
        );
        let (mut client, mut server) = (client.unwrap().0, server.unwrap());
        let json = String::from_utf8(encode(&text_from(ID, MARKER))).unwrap();
        server.send(Message::text(json)).await.unwrap();
        assert!(client.next().await.unwrap().is_ok());
        let bytes = down.lock().unwrap().clone();
        assert!(contains(&bytes, MARKER.as_bytes()));
        assert!(!only_tls_records(&bytes));
    }

    #[tokio::test]
    async fn relay_with_own_identity_is_refused() {
        let cfg = Config::default();
        let (a, b, ta, tb) = pinned_pair();
        let m = Identity::generate();
        let m_to_a = Tls::pinned(&m, pins(&[a.fingerprint()]));
        let m_to_b = Tls::pinned(&m, pins(&[b.fingerprint()]));
        let (at_a, a_relay, b_relay, at_b) = relay_ends(RELAY_BUF);
        let (idm, ida, idb) = (m.device_id(), a.device_id(), b.device_id());
        let (from_a, to_b, dialed, accepted) = tokio::join!(
            accept_stream(a_relay, &idm, &m_to_a),
            dial_stream(b_relay, &idm, &m_to_b, &cfg),
            dial_stream(at_a, &ida, &ta, &cfg),
            accept_stream(at_b, &idb, &tb)
        );
        assert!(from_a.is_err() && to_b.is_err());
        assert!(matches!(dialed, Err(TransportError::Untrusted)));
        assert!(matches!(accepted, Err(TransportError::Untrusted)));
    }

    #[tokio::test]
    async fn replayed_session_is_refused() {
        let (a, b, ta, tb) = pinned_pair();
        let (ida, idb) = (a.device_id(), b.device_id());
        let relay = Relay::default();
        let (mut la, mut lb) = relayed_pair(&ta, &tb, &ida, &idb, &relay, RELAY_BUF).await;
        la.send(&text_from(&ida, "secret")).await.unwrap();
        assert_eq!(text_of(&lb.recv().await.unwrap()), "secret");
        let recorded = relay.up.lock().unwrap().clone();
        let (mut attacker, victim) = duplex(RELAY_BUF);
        tokio::io::AsyncWriteExt::write_all(&mut attacker, &recorded)
            .await
            .unwrap();
        let replay = accept_stream(victim, &idb, &tb);
        let result = tokio::time::timeout(Duration::from_secs(2), replay).await;
        assert!(matches!(
            result.expect("replay neither failed nor timed out"),
            Err(TransportError::Io | TransportError::Untrusted)
        ));
    }

    fn app_records(bytes: &[u8]) -> usize {
        let mut rest = bytes;
        let mut count = 0;
        while let Some(len) = rest.get(3..5) {
            count += usize::from(rest[0] == 0x17);
            let end = 5 + usize::from(u16::from_be_bytes([len[0], len[1]]));
            rest = rest.get(end..).unwrap_or_default();
        }
        count
    }

    #[tokio::test]
    async fn key_update_keeps_link() {
        let (a, b, ta, tb) = pinned_pair();
        let (ida, idb) = (a.device_id(), b.device_id());
        let relay = Relay::default();
        let (mut la, mut lb) = relayed_pair(&ta, &tb, &ida, &idb, &relay, RELAY_BUF).await;
        let sent = |relay: &Relay| app_records(&relay.up.lock().unwrap());
        let start = sent(&relay);
        la.send(&text_from(&ida, "before")).await.unwrap();
        assert_eq!(text_of(&lb.recv().await.unwrap()), "before");
        let per_envelope = sent(&relay) - start;
        match la.tls_mut() {
            TlsStream::Client(s) => s.get_mut().1.refresh_traffic_keys().unwrap(),
            TlsStream::Server(_) => panic!("dialer is the TLS client"),
        }
        for round in 0..2 {
            let text = format!("after-{round}");
            let start = sent(&relay);
            la.send(&text_from(&ida, &text)).await.unwrap();
            assert_eq!(text_of(&lb.recv().await.unwrap()), text);
            let key_update = usize::from(round == 0);
            assert_eq!(sent(&relay) - start, per_envelope + key_update);
            lb.send(&text_from(&idb, &text)).await.unwrap();
            assert_eq!(text_of(&la.recv().await.unwrap()), text);
        }
    }

    #[tokio::test]
    async fn revoke_applies_over_relay() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let pb = pins(&[a.fingerprint()]);
        let ta = Tls::pinned(&a, pins(&[b.fingerprint()]));
        let tb = Tls::pinned(&b, pb.clone());
        let (ida, idb) = (a.device_id(), b.device_id());
        let relay = Relay::default();
        let (mut la, mut lb) = relayed_pair(&ta, &tb, &ida, &idb, &relay, RELAY_BUF).await;
        assert_eq!(pb.revoke(&a.fingerprint()), Ok(true));
        la.send(&text_from(&ida, "after revoke")).await.unwrap();
        assert!(matches!(lb.recv().await, Err(TransportError::Untrusted)));
    }

    #[tokio::test]
    async fn garbage_before_handshake_is_refused() {
        let (_, _, _, tb) = pinned_pair();
        let (mut attacker, victim) = duplex(RELAY_BUF);
        tokio::io::AsyncWriteExt::write_all(&mut attacker, b"GET / HTTP/1.1\r\n\r\n")
            .await
            .unwrap();
        let accepted = accept_stream(victim, PEER, &tb);
        let result = tokio::time::timeout(Duration::from_secs(2), accepted).await;
        assert!(result.expect("garbage stalled the handshake").is_err());
    }
}
