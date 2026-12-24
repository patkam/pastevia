use std::collections::{HashMap, HashSet};
use std::io;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, sleep_until, timeout};
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

use super::tls::relay_client;
use super::{
    Config, Fingerprint, Identity, Peers, PinSet, Tls, TransportError, WsLink, dial_stream,
};
use crate::settings::Relay;
use pastevia_proto::link::io_err;
pub use pastevia_proto::relay::Room;
pub(crate) use pastevia_proto::relay::{
    Frame, MAX_FRAME, MAX_HELLO, Mux, Spawn, Task, decode, encode,
};
use pastevia_proto::room::RoomCode;

pub(crate) const ALPN: &[u8] = b"pastevia-relay/1";
pub(crate) const PING_AFTER: Duration = Duration::from_secs(30);

fn bad() -> io::Error {
    io::Error::from(io::ErrorKind::InvalidData)
}

pub(crate) async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, f: &Frame) -> io::Result<()> {
    let body = encode(f);
    let len = u32::try_from(body.len()).map_err(|_| bad())?;
    w.write_all(&len.to_be_bytes()).await?;
    w.write_all(&body).await?;
    w.flush().await
}

pub(crate) async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<Frame> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len).await?;
    let len = u32::from_be_bytes(len) as usize;
    if len == 0 || len > MAX_FRAME {
        return Err(bad());
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).await?;
    decode(&body)
}

fn server_name(host: &str) -> Result<ServerName<'static>, TransportError> {
    match host.parse::<IpAddr>() {
        Ok(ip) => Ok(ServerName::IpAddress(ip.into())),
        Err(_) => ServerName::try_from(host.to_owned()).map_err(|_| TransportError::Io),
    }
}

pub(crate) async fn connect(
    relay: &Relay,
    identity: &Identity,
    peers: &[Fingerprint],
    cfg: &Config,
) -> Result<TlsStream<TcpStream>, TransportError> {
    let pin = Fingerprint(relay.pin_bytes());
    let hello = Frame::Hello(peers.iter().take(MAX_HELLO).map(|p| p.0).collect());
    let run = async {
        let tcp = TcpStream::connect((relay.host(), relay.port()))
            .await
            .map_err(|_| TransportError::Io)?;
        let mut tls = TlsConnector::from(relay_client(identity, pin, ALPN))
            .connect(server_name(relay.host())?, tcp)
            .await
            .map_err(io_err)?;
        write_frame(&mut tls, &hello)
            .await
            .map_err(|_| TransportError::Io)?;
        Ok(tls)
    };
    timeout(cfg.connect_timeout, run)
        .await
        .map_err(|_| TransportError::Timeout)?
}

pub(crate) struct Tokio;

impl Spawn for Tokio {
    fn spawn(&self, task: Task) {
        tokio::spawn(task);
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub type Callers = mpsc::Sender<(Fingerprint, DuplexStream)>;

#[derive(Default)]
struct Guests {
    turn: u64,
    list: Vec<Fingerprint>,
    callers: Option<Callers>,
}

#[derive(Default)]
pub struct RelayLinks {
    session: Mutex<Option<Mux>>,
    nacks: Mutex<HashMap<[u8; 32], u8>>,
    guests: Mutex<Guests>,
}

pub struct Visit {
    links: Arc<RelayLinks>,
    control: Arc<RelayControl>,
    turn: u64,
}

impl Drop for Visit {
    fn drop(&mut self) {
        {
            let mut guests = lock(&self.links.guests);
            if guests.turn != self.turn {
                return;
            }
            guests.list.clear();
            guests.callers = None;
        }
        self.control.relist();
    }
}

#[derive(Debug)]
struct Admitted {
    peers: Peers,
    guests: Vec<Fingerprint>,
}

impl PinSet for Admitted {
    fn contains(&self, fp: &Fingerprint) -> bool {
        self.guests.contains(fp) || self.peers.contains(fp)
    }
}

impl RelayLinks {
    pub async fn dial(
        &self,
        peer: Fingerprint,
        own_id: &str,
        tls: &Tls,
        cfg: &Config,
    ) -> Result<WsLink<DuplexStream>, TransportError> {
        let mux = lock(&self.session).clone().ok_or(TransportError::Closed)?;
        dial_stream(mux.dial(peer), own_id, tls, cfg).await
    }

    pub fn invite(
        self: &Arc<Self>,
        control: &Arc<RelayControl>,
        list: Vec<Fingerprint>,
        callers: Option<Callers>,
    ) -> Visit {
        let turn = {
            let mut guests = lock(&self.guests);
            guests.turn += 1;
            guests.list = list;
            guests.callers = callers;
            guests.turn
        };
        control.relist();
        Visit {
            links: Arc::clone(self),
            control: Arc::clone(control),
            turn,
        }
    }

    pub fn stream(&self, peer: Fingerprint) -> Option<DuplexStream> {
        lock(&self.session).as_ref().map(|mux| mux.dial(peer))
    }

    fn hello(&self, peers: &Peers) -> Vec<Fingerprint> {
        let mut fps = lock(&self.guests).list.clone();
        for p in peers.list() {
            if !fps.contains(&p.fingerprint) {
                fps.push(p.fingerprint);
            }
        }
        fps
    }

    pub fn take_nack(&self, peer: &Fingerprint) -> Option<u8> {
        lock(&self.nacks).remove(&peer.0)
    }

    pub fn open_room(&self, code: &RoomCode) -> Result<Room, TransportError> {
        let mux = lock(&self.session).clone().ok_or(TransportError::Closed)?;
        mux.open_room(code)
    }

    pub fn join_room(&self, code: &RoomCode) -> Result<Room, TransportError> {
        let mux = lock(&self.session).clone().ok_or(TransportError::Closed)?;
        mux.join_room(code)
    }
}

fn route<A: Fn(Fingerprint, DuplexStream)>(
    frame: Frame,
    mux: &Mux,
    links: &RelayLinks,
    peers: &Peers,
    on_accept: &A,
) {
    let (guests, callers) = {
        let g = lock(&links.guests);
        (g.list.clone(), g.callers.clone())
    };
    let admitted = Admitted {
        peers: peers.clone(),
        guests,
    };
    let accept = |from, io| {
        if peers.contains(&from) {
            on_accept(from, io);
        } else if let Some(callers) = &callers {
            let _ = callers.try_send((from, io));
        }
    };
    mux.route(frame, &admitted, &accept, &|peer, reason| {
        lock(&links.nacks).insert(peer, reason);
    });
}

pub(crate) async fn run_session<S, A>(
    io: S,
    links: Arc<RelayLinks>,
    peers: Peers,
    on_accept: A,
    cfg: &Config,
) -> TransportError
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    A: Fn(Fingerprint, DuplexStream),
{
    let (mut rd, mut wr) = tokio::io::split(io);
    let (frames_tx, mut frames) = mpsc::channel(16);
    let reader = tokio::spawn(async move {
        while let Ok(f) = read_frame(&mut rd).await {
            if frames_tx.send(f).await.is_err() {
                break;
            }
        }
    });
    let (session, mut out) = Mux::new(Arc::new(Tokio));
    *lock(&links.session) = Some(session.clone());
    let _cleanup = Cleanup {
        links: &links,
        session: session.clone(),
        reader,
    };
    let idle = PING_AFTER + cfg.reply_timeout;
    let mut last_read = Instant::now();
    let mut last_write = Instant::now();
    let mut last_ping = last_write;
    loop {
        tokio::select! {
            f = frames.recv() => {
                let Some(f) = f else { break TransportError::Io };
                last_read = Instant::now();
                route(f, &session, &links, &peers, &on_accept);
            }
            Some(frame) = out.recv() => {
                if write_frame(&mut wr, &frame).await.is_err() {
                    break TransportError::Io;
                }
                last_write = Instant::now();
            }
            () = sleep_until(last_write.min(last_read.max(last_ping)) + PING_AFTER) => {
                if write_frame(&mut wr, &Frame::Ping).await.is_err() {
                    break TransportError::Io;
                }
                last_write = Instant::now();
                last_ping = last_write;
            }
            () = sleep_until(last_read + idle) => break TransportError::Timeout,
        }
    }
}

struct Cleanup<'a> {
    links: &'a RelayLinks,
    session: Mux,
    reader: JoinHandle<()>,
}

impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        self.reader.abort();
        let mut current = lock(&self.links.session);
        if current.as_ref().is_some_and(|c| c.is(&self.session)) {
            *current = None;
        }
        self.session.end();
    }
}

pub struct RelayControl(watch::Sender<(Option<Relay>, u64)>);

impl RelayControl {
    pub fn new(relay: Option<Relay>) -> Self {
        Self(watch::channel((relay, 0)).0)
    }

    pub fn set(&self, relay: Option<Relay>) {
        self.0.send_modify(|s| {
            s.0 = relay;
            s.1 += 1;
        });
    }

    pub fn restart(&self) {
        self.0.send_modify(|s| s.1 += 1);
    }

    pub fn relist(&self) {
        self.0.send_modify(|_| {});
    }

    pub fn current(&self) -> Option<Relay> {
        self.0.borrow().0.clone()
    }
}

pub async fn run_relay<C, F, S, A>(
    control: &RelayControl,
    peers: Peers,
    mut connect: C,
    links: Arc<RelayLinks>,
    on_accept: A,
    cfg: Config,
) where
    C: FnMut(Relay, Vec<Fingerprint>) -> F,
    F: Future<Output = Result<S, TransportError>>,
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    A: Fn(Fingerprint, DuplexStream),
{
    let mut rx = control.0.subscribe();
    let mut failures = 0u32;
    loop {
        let (relay, round) = rx.borrow_and_update().clone();
        let fps = links.hello(&peers);
        let listed: HashSet<Fingerprint> = fps.iter().copied().collect();
        let Some(relay) = relay else {
            if rx.changed().await.is_err() {
                return;
            }
            continue;
        };
        let same = |now: &(Option<Relay>, u64)| {
            now.1 == round && links.hello(&peers).into_iter().collect::<HashSet<_>>() == listed
        };
        let changed = async {
            while rx.changed().await.is_ok() {
                if !same(&rx.borrow_and_update()) {
                    return true;
                }
            }
            false
        };
        let attempt = async {
            let io = connect(relay, fps).await.ok()?;
            let started = Instant::now();
            run_session(io, Arc::clone(&links), peers.clone(), &on_accept, &cfg).await;
            Some(started.elapsed() >= PING_AFTER)
        };
        tokio::select! {
            ran = attempt => failures = if ran == Some(true) { 1 } else { failures + 1 },
            changed = changed => {
                if !changed {
                    return;
                }
                failures = 0;
                continue;
            }
        }
        tokio::select! {
            () = sleep(cfg.backoff.capped(failures)) => {}
            changed = rx.changed() => {
                if changed.is_err() {
                    return;
                }
                failures = 0;
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::settings::relay_input;
    use crate::transport::tls::Trust;
    use crate::transport::{Config, Identity, Tls};
    use pastevia_proto::relay::{
        DUPLEX, HEADER, LINK_QUEUE, MAX_CHUNK, ROLE_ACCEPTOR, ROLE_DIALER,
    };
    use pastevia_proto::room::RoomReason;
    use std::net::SocketAddr;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::net::TcpListener;
    use tokio_rustls::TlsAcceptor;
    use tokio_rustls::server::TlsStream as ServerTls;

    type OpenRoom = ([u8; 8], [u8; 32]);

    pub(crate) struct FakeRelay {
        pub(crate) addr: SocketAddr,
        pub(crate) pin: Fingerprint,
        listener: TcpListener,
        acceptor: TlsAcceptor,
    }

    impl FakeRelay {
        pub(crate) async fn start() -> Self {
            let id = Identity::generate();
            let mut server = (*Tls::new(&id, Trust::Pairing).server()).clone();
            server.alpn_protocols = vec![ALPN.to_vec()];
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            Self {
                addr: listener.local_addr().unwrap(),
                pin: id.fingerprint(),
                listener,
                acceptor: TlsAcceptor::from(Arc::new(server)),
            }
        }

        pub(crate) fn relay(&self) -> Relay {
            relay_input(&self.addr.to_string(), &hex(&self.pin.0)).unwrap()
        }

        pub(crate) async fn accept(&self) -> ServerTls<tokio::net::TcpStream> {
            let (tcp, _) = self.listener.accept().await.unwrap();
            self.acceptor.accept(tcp).await.unwrap()
        }
    }

    pub(crate) fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    fn all_frames() -> Vec<Frame> {
        vec![
            Frame::Hello(vec![[1; 32], [2; 32]]),
            Frame::Send([3; 32], vec![9, 8, 7]),
            Frame::Deliver([4; 32], vec![1]),
            Frame::Ping,
            Frame::Pong,
            Frame::Nack([5; 32], 2),
            Frame::RoomOpen(*b"0123ABCZ"),
            Frame::RoomJoin(*b"0123ABCZ"),
            Frame::RoomPeer([6; 32]),
            Frame::RoomError(3),
        ]
    }

    #[tokio::test]
    async fn frames_round_trip() {
        for f in all_frames() {
            let mut buf = Vec::new();
            write_frame(&mut buf, &f).await.unwrap();
            let back = read_frame(&mut buf.as_slice()).await.unwrap();
            assert_eq!(back, f);
        }
    }

    async fn read_raw(bytes: &[u8]) -> std::io::Result<Frame> {
        read_frame(&mut &bytes[..]).await
    }

    fn raw(kind: u8, body: &[u8]) -> Vec<u8> {
        let len = u32::try_from(body.len() + 1).unwrap();
        let mut v = len.to_be_bytes().to_vec();
        v.push(kind);
        v.extend_from_slice(body);
        v
    }

    fn invalid(r: std::io::Result<Frame>) -> bool {
        matches!(r, Err(e) if e.kind() == std::io::ErrorKind::InvalidData)
    }

    #[tokio::test]
    async fn zero_length_frame_is_rejected() {
        assert!(invalid(read_raw(&[0, 0, 0, 0]).await));
    }

    #[tokio::test]
    async fn oversized_frame_is_rejected() {
        let len = u32::try_from(MAX_FRAME + 1).unwrap().to_be_bytes();
        assert!(invalid(read_raw(&len).await));
    }

    #[tokio::test]
    async fn unknown_kind_is_rejected() {
        assert!(invalid(read_raw(&raw(0x0d, &[])).await));
    }

    #[tokio::test]
    async fn malformed_bodies_are_rejected() {
        for bad in [
            raw(0x01, &[0; 31]),
            raw(0x01, &[0; 32 * 65]),
            raw(0x02, &[0; 32]),
            raw(0x03, &[0; 32]),
            raw(0x04, &[1]),
            raw(0x05, &[1]),
            raw(0x06, &[0; 32]),
            raw(0x06, &[0; 34]),
            raw(0x07, &[b'0'; 7]),
            raw(0x07, &[b'0'; 9]),
            raw(0x08, &[b'0'; 7]),
            raw(0x08, &[b'0'; 9]),
            raw(0x09, &[0; 31]),
            raw(0x09, &[0; 33]),
            raw(0x0a, &[]),
            raw(0x0a, &[1, 2]),
        ] {
            assert!(invalid(read_raw(&bad).await), "{bad:?}");
        }
    }

    #[tokio::test]
    async fn empty_hello_is_valid() {
        assert_eq!(
            read_raw(&raw(0x01, &[])).await.unwrap(),
            Frame::Hello(vec![])
        );
    }

    #[tokio::test]
    async fn truncated_frame_is_an_io_error() {
        assert!(read_raw(&raw(0x04, &[])[..4]).await.is_err());
    }

    async fn connect_with(peers: &[Fingerprint]) -> (Identity, Frame, Vec<u8>, Vec<u8>) {
        let fake = FakeRelay::start().await;
        let me = Identity::generate();
        let relay = fake.relay();
        let cfg = Config::default();
        let (client, server) = tokio::join!(connect(&relay, &me, peers, &cfg), fake.accept());
        let _client = client.unwrap();
        let mut server = server;
        let (_, conn) = server.get_ref();
        let alpn = conn.alpn_protocol().unwrap().to_vec();
        let cert = conn.peer_certificates().unwrap()[0].to_vec();
        let hello = read_frame(&mut server).await.unwrap();
        (me, hello, alpn, cert)
    }

    #[tokio::test]
    async fn hello_lists_full_fingerprints() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (_, hello, _, _) = connect_with(&[a.fingerprint(), b.fingerprint()]).await;
        assert_eq!(
            hello,
            Frame::Hello(vec![a.fingerprint().0, b.fingerprint().0])
        );
    }

    #[tokio::test]
    async fn hello_is_capped_at_64() {
        let fps: Vec<Fingerprint> = (0..70u8).map(|i| Fingerprint([i; 32])).collect();
        let (_, hello, _, _) = connect_with(&fps).await;
        let Frame::Hello(ids) = hello else {
            panic!("not a hello")
        };
        assert_eq!(ids.len(), MAX_HELLO);
        assert_eq!(ids[63], [63; 32]);
    }

    #[tokio::test]
    async fn client_cert_is_device_identity_and_alpn_is_relay() {
        let (me, _, alpn, cert) = connect_with(&[Fingerprint([1; 32])]).await;
        assert_eq!(Fingerprint::of(&cert), me.fingerprint());
        assert_eq!(alpn, ALPN);
    }

    #[tokio::test]
    async fn wrong_pin_is_untrusted() {
        let fake = FakeRelay::start().await;
        let mut relay = fake.relay();
        relay.pin = hex(&Identity::generate().fingerprint().0);
        let me = Identity::generate();
        let cfg = Config::default();
        let (r, _) = tokio::join!(connect(&relay, &me, &[Fingerprint([1; 32])], &cfg), async {
            let (tcp, _) = fake.listener.accept().await.unwrap();
            let _ = fake.acceptor.accept(tcp).await;
        });
        assert_eq!(r.err(), Some(TransportError::Untrusted));
    }

    #[tokio::test]
    async fn refused_port_is_io() {
        let fake = FakeRelay::start().await;
        let relay = fake.relay();
        drop(fake);
        let r = connect(
            &relay,
            &Identity::generate(),
            &[Fingerprint([1; 32])],
            &Config::default(),
        )
        .await;
        assert_eq!(r.err(), Some(TransportError::Io));
    }

    #[tokio::test]
    async fn silent_relay_times_out() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let relay =
            relay_input(&listener.local_addr().unwrap().to_string(), &hex(&[7; 32])).unwrap();
        let cfg = Config {
            connect_timeout: Duration::from_millis(200),
            ..Config::default()
        };
        let r = connect(&relay, &Identity::generate(), &[Fingerprint([1; 32])], &cfg).await;
        assert_eq!(r.err(), Some(TransportError::Timeout));
        drop(listener);
    }

    use crate::picture::Picture;
    use crate::sync::{send_content_once, send_once};
    use crate::transport::{Delivery, Link, Peer, Peers, run_receiver};
    use std::sync::Mutex as StdMutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, DuplexStream, duplex};
    use tokio::sync::mpsc;
    use uuid::Uuid;

    pub(crate) fn peers_of(list: &[&Identity]) -> Peers {
        let d = std::env::temp_dir().join(format!("pastevia-relay-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        let peers = Peers::load(d.join("peers.json")).unwrap();
        for id in list {
            peers
                .add(Peer {
                    fingerprint: id.fingerprint(),
                    name: "peer".into(),
                    kind: crate::transport::Kind::App,
                    origin: crate::transport::Origin::Lan,
                })
                .unwrap();
        }
        peers
    }

    #[derive(Clone, Default)]
    pub(crate) struct Wire {
        pub(crate) payloads: Arc<StdMutex<Vec<usize>>>,
        pub(crate) pings: Arc<AtomicUsize>,
        pub(crate) nack_a: Arc<StdMutex<Option<u8>>>,
        pub(crate) inject_b: Arc<StdMutex<Option<mpsc::Sender<Frame>>>>,
        room: Arc<StdMutex<Option<OpenRoom>>>,
        tasks: Arc<StdMutex<Vec<tokio::task::JoinHandle<()>>>>,
    }

    impl Wire {
        pub(crate) fn cut(&self) {
            for t in self.tasks.lock().unwrap().drain(..) {
                t.abort();
            }
        }

        pub(crate) async fn inject_b(&self, f: Frame) {
            let tx = self.inject_b.lock().unwrap().clone().unwrap();
            tx.send(f).await.unwrap();
        }
    }

    fn side(
        wire: &Wire,
        io: DuplexStream,
        me: [u8; 32],
        to_other: mpsc::Sender<Frame>,
        nack: bool,
    ) -> mpsc::Sender<Frame> {
        let (tx, mut rx) = mpsc::channel::<Frame>(64);
        let (mut rd, mut wr) = tokio::io::split(io);
        let w = wire.clone();
        let back = tx.clone();
        let reader = tokio::spawn(async move {
            while let Ok(f) = read_frame(&mut rd).await {
                match f {
                    Frame::Send(to, p) => {
                        w.payloads.lock().unwrap().push(p.len());
                        let refused = if nack {
                            *w.nack_a.lock().unwrap()
                        } else {
                            None
                        };
                        let out = match refused {
                            Some(r) => back.send(Frame::Nack(to, r)).await,
                            None => to_other.send(Frame::Deliver(me, p)).await,
                        };
                        if out.is_err() {
                            break;
                        }
                    }
                    Frame::Ping => {
                        w.pings.fetch_add(1, Ordering::SeqCst);
                        let _ = back.send(Frame::Pong).await;
                    }
                    Frame::RoomOpen(code) => *w.room.lock().unwrap() = Some((code, me)),
                    Frame::RoomJoin(code) => {
                        let opened = *w.room.lock().unwrap();
                        match opened {
                            Some((c, opener)) if c == code && opener != me => {
                                let _ = back.send(Frame::RoomPeer(opener)).await;
                                let _ = to_other.send(Frame::RoomPeer(me)).await;
                            }
                            _ => {
                                let _ = back.send(Frame::RoomError(1)).await;
                            }
                        }
                    }
                    _ => {}
                }
            }
        });
        let writer = tokio::spawn(async move {
            while let Some(f) = rx.recv().await {
                if write_frame(&mut wr, &f).await.is_err() {
                    break;
                }
            }
        });
        wire.tasks.lock().unwrap().extend([reader, writer]);
        tx
    }

    pub(crate) fn wire(a: &Identity, b: &Identity) -> (DuplexStream, DuplexStream, Wire) {
        let wire = Wire::default();
        let (a_near, a_far) = duplex(1 << 20);
        let (b_near, b_far) = duplex(1 << 20);
        let (to_b_tx, mut to_b_rx) = mpsc::channel::<Frame>(64);
        let (to_a_tx, mut to_a_rx) = mpsc::channel::<Frame>(64);
        let a_out = side(&wire, a_far, a.fingerprint().0, to_b_tx, true);
        let b_out = side(&wire, b_far, b.fingerprint().0, to_a_tx, false);
        *wire.inject_b.lock().unwrap() = Some(b_out.clone());
        let fwd_b = tokio::spawn(async move {
            while let Some(f) = to_b_rx.recv().await {
                if b_out.send(f).await.is_err() {
                    break;
                }
            }
        });
        let fwd_a = tokio::spawn(async move {
            while let Some(f) = to_a_rx.recv().await {
                if a_out.send(f).await.is_err() {
                    break;
                }
            }
        });
        wire.tasks.lock().unwrap().extend([fwd_a, fwd_b]);
        (a_near, b_near, wire)
    }

    pub(crate) struct Node {
        pub(crate) id: Identity,
        pub(crate) tls: Tls,
        pub(crate) links: Arc<RelayLinks>,
        pub(crate) got: mpsc::Receiver<Delivery>,
        pub(crate) accepted: Arc<AtomicUsize>,
        pub(crate) session: tokio::task::JoinHandle<TransportError>,
        pub(crate) peers: Peers,
    }

    pub(crate) fn receiving(
        own: &Identity,
        tls: Tls,
        cfg: Config,
    ) -> (
        impl Fn(Fingerprint, DuplexStream) + Send + Sync + 'static,
        mpsc::Receiver<Delivery>,
        Arc<AtomicUsize>,
    ) {
        let (tx, rx) = mpsc::channel(16);
        let count = Arc::new(AtomicUsize::new(0));
        let c = Arc::clone(&count);
        let own_id = own.device_id();
        let tls = Arc::new(tls);
        let on_accept = move |_: Fingerprint, io: DuplexStream| {
            c.fetch_add(1, Ordering::SeqCst);
            let (tx, own_id, tls) = (tx.clone(), own_id.clone(), Arc::clone(&tls));
            tokio::spawn(async move {
                if let Ok(link) = super::super::accept_stream(io, &own_id, &tls).await {
                    run_receiver(link, &own_id, &cfg, crate::budget::space, tx).await;
                }
            });
        };
        (on_accept, rx, count)
    }

    pub(crate) fn node(me: Identity, other: &Identity, io: DuplexStream, cfg: Config) -> Node {
        node_with(me, peers_of(&[other]), io, cfg)
    }

    pub(crate) fn node_with(me: Identity, peers: Peers, io: DuplexStream, cfg: Config) -> Node {
        let links = Arc::new(RelayLinks::default());
        let (on_accept, got, accepted) = receiving(&me, Tls::pinned(&me, peers.clone()), cfg);
        let l = Arc::clone(&links);
        let p = peers.clone();
        let session = tokio::spawn(async move { run_session(io, l, p, on_accept, &cfg).await });
        Node {
            tls: Tls::pinned(&me, peers.clone()),
            peers,
            id: me,
            links,
            got,
            accepted,
            session,
        }
    }

    pub(crate) async fn up(links: &RelayLinks) {
        while lock(&links.session).is_none() {
            tokio::task::yield_now().await;
        }
    }

    pub(crate) async fn pair_nodes(cfg: Config) -> (Node, Node, Wire) {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (ia, ib, w) = wire(&a, &b);
        let nb = node(b, &a, ib, cfg);
        let na = node(a, &nb.id, ia, cfg);
        up(&na.links).await;
        up(&nb.links).await;
        (na, nb, w)
    }

    async fn text_to(from: &Node, to: &Node, text: &str) -> Result<Uuid, TransportError> {
        let cfg = Config::default();
        let mut link = from
            .links
            .dial(to.id.fingerprint(), &from.id.device_id(), &from.tls, &cfg)
            .await?;
        let id = Uuid::new_v4();
        send_once(&mut link, &from.id.device_id(), id, text.into(), &cfg)
            .await
            .map_err(|e| e.error)?;
        Ok(id)
    }

    async fn next(node: &mut Node) -> Delivery {
        tokio::time::timeout(Duration::from_secs(5), node.got.recv())
            .await
            .unwrap()
            .unwrap()
    }

    #[tokio::test]
    async fn text_crosses_relay_between_two_sessions() {
        let (a, mut b, _w) = pair_nodes(Config::default()).await;
        let id = text_to(&a, &b, "over relay").await.unwrap();
        match next(&mut b).await {
            Delivery::Text { id: got, text } => {
                assert_eq!((got, text.as_str()), (id, "over relay"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn both_sides_dial_at_once() {
        let (mut a, mut b, _w) = pair_nodes(Config::default()).await;
        let (ra, rb) = tokio::join!(text_to(&a, &b, "a to b"), text_to(&b, &a, "b to a"));
        let (ra, rb) = (ra.unwrap(), rb.unwrap());
        assert!(matches!(next(&mut b).await, Delivery::Text { id, .. } if id == ra));
        assert!(matches!(next(&mut a).await, Delivery::Text { id, .. } if id == rb));
    }

    fn header(role: u8, link: u32, data: &[u8]) -> Vec<u8> {
        let mut v = vec![role];
        v.extend_from_slice(&link.to_be_bytes());
        v.extend_from_slice(data);
        v
    }

    #[tokio::test]
    async fn unknown_acceptor_link_is_dropped() {
        let (a, b, w) = pair_nodes(Config::default()).await;
        w.inject_b(Frame::Deliver(
            a.id.fingerprint().0,
            header(ROLE_ACCEPTOR, 9, b"x"),
        ))
        .await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(b.accepted.load(Ordering::SeqCst), 0);
        text_to(&a, &b, "still up").await.unwrap();
    }

    #[tokio::test]
    async fn unpaired_sender_is_dropped() {
        let (_a, b, w) = pair_nodes(Config::default()).await;
        let stranger = Identity::generate().fingerprint().0;
        w.inject_b(Frame::Deliver(stranger, header(ROLE_DIALER, 1, b"x")))
            .await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(b.accepted.load(Ordering::SeqCst), 0);
    }

    const CODE: [u8; 8] = *b"0123ABCZ";

    fn code() -> pastevia_proto::room::RoomCode {
        pastevia_proto::room::parse_pairing_string("0123ABCZ0000000000000000")
            .unwrap()
            .0
    }

    pub(crate) async fn room_pair(a_pins_b: bool) -> (Node, Node, Wire) {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (ia, ib, w) = wire(&a, &b);
        let pa = if a_pins_b {
            peers_of(&[&b])
        } else {
            peers_of(&[])
        };
        let nb = node_with(b, peers_of(&[]), ib, Config::default());
        let na = node_with(a, pa, ia, Config::default());
        up(&na.links).await;
        up(&nb.links).await;
        (na, nb, w)
    }

    #[test]
    fn test_code_is_the_wire_code() {
        assert_eq!(code().as_bytes(), &CODE);
    }

    #[tokio::test]
    async fn room_peers_learn_each_other() {
        let (a, b, _w) = room_pair(false).await;
        let mut ra = a.links.open_room(&code()).unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        let mut rb = b.links.join_room(&code()).unwrap();
        assert_eq!(ra.peer().await.unwrap(), b.id.fingerprint());
        assert_eq!(rb.peer().await.unwrap(), a.id.fingerprint());
    }

    async fn joined(a: &Node, b: &Node) -> (Room, Room) {
        let mut ra = a.links.open_room(&code()).unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        let mut rb = b.links.join_room(&code()).unwrap();
        ra.peer().await.unwrap();
        rb.peer().await.unwrap();
        (ra, rb)
    }

    #[tokio::test]
    async fn room_link_carries_bytes() {
        let (a, b, _w) = room_pair(false).await;
        let (mut ra, mut rb) = joined(&a, &b).await;
        let mut sb = rb.dial().await.unwrap();
        sb.write_all(b"hi").await.unwrap();
        let mut sa = ra.accept().await.unwrap();
        let mut buf = [0u8; 2];
        sa.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"hi");
        sa.write_all(b"yo").await.unwrap();
        sb.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"yo");
    }

    #[tokio::test]
    async fn room_peer_never_reaches_on_accept() {
        let (a, b, _w) = room_pair(true).await;
        let (mut ra, mut rb) = joined(&a, &b).await;
        let mut sb = rb.dial().await.unwrap();
        sb.write_all(b"hi").await.unwrap();
        ra.accept().await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(a.accepted.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn second_room_link_fails_the_room() {
        let (a, b, _w) = room_pair(false).await;
        let (mut ra, mut rb) = joined(&a, &b).await;
        let mut s1 = rb.dial().await.unwrap();
        s1.write_all(b"1").await.unwrap();
        ra.accept().await.unwrap();
        let mut s2 = rb.dial().await.unwrap();
        s2.write_all(b"2").await.unwrap();
        assert_eq!(ra.accept().await.unwrap_err(), RoomReason::SecondLink);
        assert_eq!(a.accepted.load(Ordering::SeqCst), 0);
    }

    async fn ends_soon(s: &mut DuplexStream) -> bool {
        let mut buf = [0u8; 8];
        matches!(
            tokio::time::timeout(Duration::from_secs(1), s.read(&mut buf)).await,
            Ok(Ok(0) | Err(_))
        )
    }

    #[tokio::test]
    async fn second_room_link_ends_the_accepted_link() {
        let (a, b, _w) = room_pair(false).await;
        let (mut ra, mut rb) = joined(&a, &b).await;
        let mut s1 = rb.dial().await.unwrap();
        s1.write_all(b"1").await.unwrap();
        let mut sa = ra.accept().await.unwrap();
        let mut one = [0u8; 1];
        sa.read_exact(&mut one).await.unwrap();
        let mut s2 = rb.dial().await.unwrap();
        s2.write_all(b"2").await.unwrap();
        assert!(ends_soon(&mut sa).await);
    }

    #[tokio::test]
    async fn room_error_ends_the_accepted_link() {
        let (a, b, w) = room_pair(false).await;
        let (mut ra, mut rb) = joined(&a, &b).await;
        let mut sa = ra.dial().await.unwrap();
        sa.write_all(b"1").await.unwrap();
        let mut sb = rb.accept().await.unwrap();
        let mut one = [0u8; 1];
        sb.read_exact(&mut one).await.unwrap();
        w.inject_b(Frame::RoomError(3)).await;
        assert!(ends_soon(&mut sb).await);
        assert_eq!(rb.accept().await.unwrap_err(), RoomReason::Expired);
    }

    #[tokio::test]
    async fn room_error_reasons_map() {
        let (_a, b, w) = room_pair(false).await;
        for (byte, reason) in [
            (1, RoomReason::Unknown),
            (2, RoomReason::Taken),
            (3, RoomReason::Expired),
            (9, RoomReason::Other),
        ] {
            let mut room = b.links.open_room(&code()).unwrap();
            w.inject_b(Frame::RoomError(byte)).await;
            assert_eq!(room.peer().await.unwrap_err(), reason);
        }
    }

    #[tokio::test]
    async fn ended_session_ends_room() {
        let (_a, b, _w) = room_pair(false).await;
        let mut room = b.links.open_room(&code()).unwrap();
        b.session.abort();
        assert_eq!(room.peer().await.unwrap_err(), RoomReason::Ended);
        assert_eq!(room.accept().await.unwrap_err(), RoomReason::Ended);
    }

    #[tokio::test]
    async fn route_drops_pending_peer() {
        let (a, b, w) = room_pair(false).await;
        b.peers
            .add_pending(Peer {
                fingerprint: a.id.fingerprint(),
                name: "tab".into(),
                kind: crate::transport::Kind::Web,
                origin: crate::transport::Origin::Lan,
            })
            .unwrap();
        w.inject_b(Frame::Deliver(
            a.id.fingerprint().0,
            header(ROLE_DIALER, 1, b"x"),
        ))
        .await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(b.accepted.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn one_room_at_a_time() {
        let (_a, b, _w) = room_pair(false).await;
        let first = b.links.open_room(&code()).unwrap();
        assert!(matches!(
            b.links.open_room(&code()),
            Err(TransportError::Unexpected)
        ));
        drop(first);
        assert!(b.links.join_room(&code()).is_ok());
    }

    #[test]
    fn room_without_session_is_closed() {
        let links = RelayLinks::default();
        assert!(matches!(
            links.open_room(&code()),
            Err(TransportError::Closed)
        ));
    }

    #[tokio::test]
    async fn short_payload_is_dropped() {
        let (a, b, w) = pair_nodes(Config::default()).await;
        w.inject_b(Frame::Deliver(a.id.fingerprint().0, vec![0, 0, 0]))
            .await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(b.accepted.load(Ordering::SeqCst), 0);
        text_to(&a, &b, "still up").await.unwrap();
    }

    async fn ends(io: &mut DuplexStream) -> bool {
        let mut buf = [0u8; 1024];
        loop {
            match tokio::time::timeout(Duration::from_millis(300), io.read(&mut buf)).await {
                Ok(Ok(0) | Err(_)) => return true,
                Ok(Ok(_)) => {}
                Err(_) => return false,
            }
        }
    }

    fn holding(
        b: &Identity,
        a: &Identity,
        io: DuplexStream,
    ) -> (Arc<RelayLinks>, mpsc::UnboundedReceiver<DuplexStream>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let links = Arc::new(RelayLinks::default());
        let l = Arc::clone(&links);
        let peers = peers_of(&[a]);
        let _ = b;
        tokio::spawn(async move {
            run_session(
                io,
                l,
                peers,
                move |_, d| {
                    let _ = tx.send(d);
                },
                &Config::default(),
            )
            .await
        });
        (links, rx)
    }

    #[tokio::test]
    async fn fifth_accepted_link_ends_oldest() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (_ia, ib, w) = wire(&a, &b);
        let (links, mut held) = holding(&b, &a, ib);
        up(&links).await;
        let mut ends_seen = Vec::new();
        for link in 1..=5u32 {
            w.inject_b(Frame::Deliver(
                a.fingerprint().0,
                header(ROLE_DIALER, link, b"x"),
            ))
            .await;
            ends_seen.push(held.recv().await.unwrap());
        }
        assert!(ends(&mut ends_seen[0]).await);
        assert!(!ends(&mut ends_seen[4]).await);
        assert!(!ends(&mut ends_seen[1]).await);
    }

    #[tokio::test]
    async fn full_link_queue_ends_only_that_link() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (_ia, ib, w) = wire(&a, &b);
        let (links, mut held) = holding(&b, &a, ib);
        up(&links).await;
        let chunk = vec![7u8; MAX_CHUNK];
        w.inject_b(Frame::Deliver(
            a.fingerprint().0,
            header(ROLE_DIALER, 1, b"x"),
        ))
        .await;
        let mut stalled = held.recv().await.unwrap();
        for _ in 0..(LINK_QUEUE + DUPLEX / MAX_CHUNK + 4) {
            w.inject_b(Frame::Deliver(
                a.fingerprint().0,
                header(ROLE_DIALER, 1, &chunk),
            ))
            .await;
        }
        w.inject_b(Frame::Deliver(
            a.fingerprint().0,
            header(ROLE_DIALER, 2, b"y"),
        ))
        .await;
        let mut other = held.recv().await.unwrap();
        assert!(ends(&mut stalled).await);
        assert!(!ends(&mut other).await);
    }

    #[tokio::test]
    async fn large_link_write_is_cut_at_64k() {
        let (a, mut b, w) = pair_nodes(Config::default()).await;
        let mut seed = 1u32;
        let px: Vec<u8> = (0..512 * 512 * 4)
            .map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (seed >> 16) as u8
            })
            .collect();
        let picture = Picture::from_rgba(512, 512, &px).unwrap();
        assert!(picture.bytes.len() > 1 << 20);
        let cfg = Config::default();
        let mut link = a
            .links
            .dial(b.id.fingerprint(), &a.id.device_id(), &a.tls, &cfg)
            .await
            .unwrap();
        let id = Uuid::new_v4();
        send_content_once(&mut link, &a.id.device_id(), id, &picture, &cfg)
            .await
            .unwrap();
        match next(&mut b).await {
            Delivery::Image {
                id: got,
                picture: p,
                ..
            } => {
                assert_eq!(got, id);
                assert_eq!(p.bytes, picture.bytes);
            }
            other => panic!("{other:?}"),
        }
        let sizes = w.payloads.lock().unwrap().clone();
        assert!(sizes.iter().all(|n| *n <= 5 + MAX_CHUNK));
        assert!(sizes.contains(&(5 + MAX_CHUNK)));
    }

    async fn nacked(reason: u8) {
        let (a, b, w) = pair_nodes(Config::default()).await;
        *w.nack_a.lock().unwrap() = Some(reason);
        let r = text_to(&a, &b, "x").await;
        assert!(r.is_err());
        assert_eq!(a.links.take_nack(&b.id.fingerprint()), Some(reason));
        assert_eq!(a.links.take_nack(&b.id.fingerprint()), None);
    }

    #[tokio::test]
    async fn nack1_ends_links_and_is_stored() {
        nacked(1).await;
    }

    #[tokio::test]
    async fn nack2_ends_links_and_is_stored() {
        nacked(2).await;
    }

    #[tokio::test]
    async fn session_loss_ends_links() {
        let (a, b, w) = pair_nodes(Config::default()).await;
        let cfg = Config::default();
        let mut link = a
            .links
            .dial(b.id.fingerprint(), &a.id.device_id(), &a.tls, &cfg)
            .await
            .unwrap();
        w.cut();
        let ended = tokio::time::timeout(Duration::from_secs(5), a.session).await;
        assert_eq!(ended.unwrap().unwrap(), TransportError::Io);
        let failed = tokio::time::timeout(Duration::from_secs(5), async {
            while link.recv().await.is_ok() {}
        })
        .await;
        assert!(failed.is_ok());
        assert!(
            a.links
                .dial(b.id.fingerprint(), "x", &a.tls, &cfg)
                .await
                .is_err()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn ping_after_idle() {
        let (_a, _b, w) = pair_nodes(Config::default()).await;
        tokio::time::sleep(PING_AFTER + Duration::from_secs(1)).await;
        assert!(w.pings.load(Ordering::SeqCst) >= 2);
    }

    #[tokio::test(start_paused = true)]
    async fn silent_relay_ends_session() {
        let (near, _far) = duplex(1024);
        let cfg = Config::default();
        let r = run_session(
            near,
            Arc::new(RelayLinks::default()),
            peers_of(&[]),
            |_, _| {},
            &cfg,
        )
        .await;
        assert_eq!(r, TransportError::Timeout);
    }

    #[tokio::test]
    async fn closed_relay_ends_session_with_io() {
        let (near, far) = duplex(1024);
        drop(far);
        let r = run_session(
            near,
            Arc::new(RelayLinks::default()),
            peers_of(&[]),
            |_, _| {},
            &Config::default(),
        )
        .await;
        assert_eq!(r, TransportError::Io);
    }

    #[tokio::test]
    async fn dial_without_session_is_closed() {
        let me = Identity::generate();
        let tls = Tls::pinned(&me, peers_of(&[]));
        let r = RelayLinks::default()
            .dial(Fingerprint([1; 32]), "x", &tls, &Config::default())
            .await;
        assert_eq!(r.err(), Some(TransportError::Closed));
    }

    type Calls = Arc<StdMutex<Vec<(tokio::time::Instant, Relay, Vec<Fingerprint>)>>>;
    type Connected = std::future::Ready<Result<DuplexStream, TransportError>>;

    fn counting(
        result: impl Fn() -> Result<DuplexStream, TransportError> + Send + Sync + 'static,
    ) -> (Calls, impl FnMut(Relay, Vec<Fingerprint>) -> Connected) {
        let calls: Calls = Arc::default();
        let c = Arc::clone(&calls);
        (calls, move |r, f| {
            c.lock().unwrap().push((tokio::time::Instant::now(), r, f));
            std::future::ready(result())
        })
    }

    fn other_relay() -> Relay {
        relay_input("relay.example.com:47400", &hex(&[1; 32])).unwrap()
    }

    fn spawn_relay<C, F>(
        control: Arc<RelayControl>,
        peers: Peers,
        connect: C,
    ) -> tokio::task::JoinHandle<()>
    where
        C: FnMut(Relay, Vec<Fingerprint>) -> F + Send + 'static,
        F: std::future::Future<Output = Result<DuplexStream, TransportError>> + Send,
    {
        tokio::spawn(async move {
            run_relay(
                &control,
                peers,
                connect,
                Arc::new(RelayLinks::default()),
                |_, _| {},
                Config::default(),
            )
            .await;
        })
    }

    #[tokio::test(start_paused = true)]
    async fn no_setting_makes_no_connection() {
        let (calls, connect) = counting(|| Err(TransportError::Io));
        let control = Arc::new(RelayControl::new(None));
        let _h = spawn_relay(control, peers_of(&[&Identity::generate()]), connect);
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert!(calls.lock().unwrap().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn relay_session_starts_without_peers() {
        let (calls, connect) = counting(|| Err(TransportError::Io));
        let control = Arc::new(RelayControl::new(Some(other_relay())));
        let _h = spawn_relay(control, peers_of(&[]), connect);
        tokio::time::sleep(Duration::from_secs(1)).await;
        let calls = calls.lock().unwrap();
        assert!(!calls.is_empty());
        assert!(calls.iter().all(|c| c.2.is_empty()));
    }

    #[tokio::test(start_paused = true)]
    async fn lost_session_reconnects_at_cap() {
        let (calls, connect) = counting(|| Err(TransportError::Io));
        let control = Arc::new(RelayControl::new(Some(other_relay())));
        let _h = spawn_relay(control, peers_of(&[&Identity::generate()]), connect);
        tokio::time::sleep(Duration::from_secs(400)).await;
        let times: Vec<_> = calls.lock().unwrap().iter().map(|c| c.0).collect();
        assert!(times.len() >= 12, "{}", times.len());
        let b = Config::default().backoff;
        for (k, w) in times.windows(2).enumerate().take(11) {
            assert_eq!(w[1] - w[0], b.capped(u32::try_from(k).unwrap() + 1));
        }
    }

    #[tokio::test]
    async fn clearing_setting_closes_session() {
        let (far_tx, mut far_rx) = mpsc::unbounded_channel();
        let (calls, connect) = counting(move || {
            let (near, far) = duplex(1 << 16);
            far_tx.send(far).unwrap();
            Ok(near)
        });
        let control = Arc::new(RelayControl::new(Some(other_relay())));
        let _h = spawn_relay(
            Arc::clone(&control),
            peers_of(&[&Identity::generate()]),
            connect,
        );
        let mut far = far_rx.recv().await.unwrap();
        control.set(None);
        assert!(ends(&mut far).await);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(calls.lock().unwrap().len(), 1);
        assert_eq!(control.current(), None);
    }

    #[tokio::test]
    async fn setting_change_restarts() {
        let (calls, connect) = counting(|| Ok(duplex(1 << 16).0));
        let first = relay_input("first.example:1", &hex(&[2; 32])).unwrap();
        let control = Arc::new(RelayControl::new(Some(first.clone())));
        let _h = spawn_relay(
            Arc::clone(&control),
            peers_of(&[&Identity::generate()]),
            connect,
        );
        while calls.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
        control.set(Some(other_relay()));
        for _ in 0..200 {
            if calls.lock().unwrap().len() >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let used: Vec<Relay> = calls.lock().unwrap().iter().map(|c| c.1.clone()).collect();
        assert_eq!(used[0], first);
        assert!(used[1..].contains(&other_relay()));
    }

    #[tokio::test]
    async fn revoke_restarts_with_new_list() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let peers = peers_of(&[&a, &b]);
        let (calls, connect) = counting(|| Ok(duplex(1 << 16).0));
        let control = Arc::new(RelayControl::new(Some(other_relay())));
        let _h = spawn_relay(Arc::clone(&control), peers.clone(), connect);
        while calls.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
        peers.revoke(&b.fingerprint()).unwrap();
        control.restart();
        for _ in 0..200 {
            if calls.lock().unwrap().len() >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let lists: Vec<Vec<Fingerprint>> =
            calls.lock().unwrap().iter().map(|c| c.2.clone()).collect();
        assert_eq!(lists[0].len(), 2);
        assert_eq!(lists[1], vec![a.fingerprint()]);
    }

    #[tokio::test(start_paused = true)]
    async fn relisting_reconnects_only_for_a_new_list() {
        let far_ends = Arc::new(Mutex::new(Vec::new()));
        let held = Arc::clone(&far_ends);
        let (calls, connect) = counting(move || {
            let (near, far) = duplex(1 << 16);
            held.lock().unwrap().push(far);
            Ok(near)
        });
        let (a, b) = (Identity::generate(), Identity::generate());
        let peers = peers_of(&[&a, &b]);
        let control = Arc::new(RelayControl::new(Some(other_relay())));
        let _h = spawn_relay(Arc::clone(&control), peers.clone(), connect);
        let settle = || tokio::time::sleep(Duration::from_millis(10));
        let count = || calls.lock().unwrap().len();
        settle().await;
        assert_eq!(count(), 1);
        control.relist();
        settle().await;
        assert_eq!(count(), 1);
        peers.revoke(&b.fingerprint()).unwrap();
        control.relist();
        settle().await;
        assert_eq!(count(), 2);
        control.restart();
        settle().await;
        assert_eq!(count(), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn short_lived_sessions_back_off() {
        let (calls, connect) = counting(|| Ok(duplex(1 << 16).0));
        let control = Arc::new(RelayControl::new(Some(other_relay())));
        let _h = spawn_relay(control, peers_of(&[&Identity::generate()]), connect);
        tokio::time::sleep(Duration::from_secs(400)).await;
        let times: Vec<_> = calls.lock().unwrap().iter().map(|c| c.0).collect();
        let b = Config::default().backoff;
        for (k, w) in times.windows(2).enumerate().take(8) {
            assert_eq!(w[1] - w[0], b.capped(u32::try_from(k).unwrap() + 1));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn steady_upload_keeps_session() {
        let (near, far) = duplex(1 << 20);
        let links = Arc::new(RelayLinks::default());
        let peer = Identity::generate();
        let l = Arc::clone(&links);
        let peers = peers_of(&[&peer]);
        let session = tokio::spawn(async move {
            run_session(near, l, peers, |_, _| {}, &Config::default()).await
        });
        tokio::spawn(async move {
            let (mut rd, mut wr) = tokio::io::split(far);
            while let Ok(f) = read_frame(&mut rd).await {
                if f == Frame::Ping && write_frame(&mut wr, &Frame::Pong).await.is_err() {
                    break;
                }
            }
        });
        up(&links).await;
        let out = lock(&links.session).clone().unwrap().queue();
        for _ in 0..8 {
            out.send(Frame::Send(peer.fingerprint().0, vec![0; 10]))
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
        assert!(!session.is_finished());
    }

    fn bare_session() -> Mux {
        Mux::new(Arc::new(Tokio)).0
    }

    #[test]
    fn nack_for_unpaired_peer_is_not_kept() {
        let paired = Identity::generate();
        let peers = peers_of(&[&paired]);
        let links = RelayLinks::default();
        let session = bare_session();
        route(
            Frame::Nack([7; 32], 1),
            &session,
            &links,
            &peers,
            &|_, _| {},
        );
        assert!(lock(&links.nacks).is_empty());
        route(
            Frame::Nack(paired.fingerprint().0, 1),
            &session,
            &links,
            &peers,
            &|_, _| {},
        );
        assert_eq!(links.take_nack(&paired.fingerprint()), Some(1));
    }

    #[tokio::test]
    async fn oversized_deliver_is_dropped() {
        let paired = Identity::generate();
        let peers = peers_of(&[&paired]);
        let links = RelayLinks::default();
        let session = bare_session();
        let accepted = std::sync::atomic::AtomicUsize::new(0);
        let count = |_: Fingerprint, _: DuplexStream| {
            accepted.fetch_add(1, Ordering::SeqCst);
        };
        let deliver = |id: u8, len: usize| {
            let mut p = vec![ROLE_DIALER, 0, 0, 0, id];
            p.resize(HEADER + len, 1);
            Frame::Deliver(paired.fingerprint().0, p)
        };
        route(deliver(1, MAX_CHUNK + 1), &session, &links, &peers, &count);
        assert_eq!(accepted.load(Ordering::SeqCst), 0);
        route(deliver(2, MAX_CHUNK), &session, &links, &peers, &count);
        assert_eq!(accepted.load(Ordering::SeqCst), 1);
    }
}
