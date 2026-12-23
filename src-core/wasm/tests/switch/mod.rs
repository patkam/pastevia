#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use pastevia_lib::budget::Budget;
use pastevia_lib::commands::RelayTry;
use pastevia_lib::settings::relay_input;
use pastevia_lib::sync::send_relay;
use pastevia_lib::transport::pairing::PairError;
use pastevia_lib::transport::room::pair_web;
use pastevia_lib::transport::{
    Config, Delivery, Kind, Peer, Peers, RelayControl, RelayLinks, TransportError, accept_stream,
    run_receiver, run_relay,
};
use pastevia_proto::relay::{Frame, Spawn, Task, auth_message, decode, encode};
use pastevia_proto::tls::{Fingerprint, Identity, Tls};
use pastevia_wasm::{Event, Runtime, WebPins, WebSession};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::timeout;
use uuid::Uuid;

pub const ORIGIN: &str = "https://localhost";
pub const NONCE: [u8; 32] = [3; 32];

#[derive(Clone)]
pub struct Rt;

impl Runtime for Rt {
    type Sleep = tokio::time::Sleep;

    fn sleep(&self, d: Duration) -> Self::Sleep {
        tokio::time::sleep(d)
    }

    fn spawn(&self, task: Pin<Box<dyn Future<Output = ()>>>) {
        tokio::task::spawn_local(task);
    }
}

pub struct Tok;

impl Spawn for Tok {
    fn spawn(&self, task: Task) {
        tokio::spawn(task);
    }
}

pub async fn local<F: Future>(f: F) -> F::Output {
    tokio::task::LocalSet::new().run_until(f).await
}

const P256_SPKI: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a,
    0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];

pub fn verifies(cert: &[u8], nonce: &[u8; 32], origin: &str, sig: &[u8]) -> bool {
    let Some(at) = cert.windows(P256_SPKI.len()).position(|w| w == P256_SPKI) else {
        return false;
    };
    let point = &cert[at + P256_SPKI.len()..at + P256_SPKI.len() + 65];
    ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, point)
        .verify(&auth_message(nonce, origin), sig)
        .is_ok()
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[derive(Clone)]
enum Route {
    Web(UnboundedSender<Vec<u8>>),
    Desk(UnboundedSender<Frame>),
}

impl Route {
    fn send(&self, f: Frame) {
        match self {
            Route::Web(tx) => {
                let _ = tx.send(encode(&f));
            }
            Route::Desk(tx) => {
                let _ = tx.send(f);
            }
        }
    }
}

#[derive(Clone, Default)]
pub struct Switch(
    Rc<RefCell<HashMap<[u8; 32], Route>>>,
    Rc<RefCell<HashMap<[u8; 8], [u8; 32]>>>,
    Rc<RefCell<HashMap<[u8; 32], [u8; 32]>>>,
);

pub struct Web {
    pub session: WebSession<Rt>,
    pub pins: WebPins,
    pub fp: Fingerprint,
    to_web: UnboundedSender<Vec<u8>>,
    events: tokio::sync::Mutex<UnboundedReceiver<Event>>,
    sent: Rc<RefCell<Vec<Frame>>>,
}

impl Web {
    pub fn inject(&self, f: Frame) {
        let _ = self.to_web.send(encode(&f));
    }

    pub async fn login(&self) {
        self.inject(Frame::Challenge(NONCE));
        assert_eq!(self.event().await, Event::Ready);
    }

    pub async fn event(&self) -> Event {
        timeout(Duration::from_secs(10), self.events.lock().await.recv())
            .await
            .expect("event in time")
            .expect("events open")
    }

    pub fn no_event(&self) -> bool {
        self.events.try_lock().unwrap().try_recv().is_err()
    }

    pub fn sent(&self) -> Vec<Frame> {
        self.sent.borrow().clone()
    }

    pub fn sends(&self) -> usize {
        self.sent()
            .iter()
            .filter(|f| matches!(f, Frame::Send(..)))
            .count()
    }
}

pub struct Desk {
    pub id: Identity,
    pub fp: Fingerprint,
    pub peers: Peers,
    pub links: Arc<RelayLinks>,
    tls: Rc<Tls>,
    got: mpsc::Receiver<Delivery>,
}

impl Desk {
    pub async fn send(&self, to: Fingerprint, id: Uuid, text: &str) -> Result<(), RelayTry> {
        let own = self.id.device_id();
        let cfg = Config::default();
        send_relay(&self.links, to, &own, &self.tls, id, text.into(), &cfg).await
    }

    pub async fn pair(&self, show: impl FnOnce(String)) -> Result<Peer, PairError> {
        pair_web(&self.links, &self.id, "desk", &self.peers, show).await
    }

    pub async fn next(&mut self) -> Delivery {
        timeout(Duration::from_secs(10), self.got.recv())
            .await
            .expect("delivery in time")
            .expect("receiver open")
    }

    pub fn nothing(&mut self) -> bool {
        self.got.try_recv().is_err()
    }
}

impl Switch {
    pub fn swap(&self, a: Fingerprint, b: Fingerprint) {
        self.2.borrow_mut().extend([(a.0, b.0), (b.0, a.0)]);
    }

    fn label(&self, id: [u8; 32]) -> [u8; 32] {
        self.2.borrow().get(&id).copied().unwrap_or(id)
    }

    fn route(&self, from: [u8; 32], f: Frame, back: &Route) {
        match f {
            Frame::Send(to, p) => {
                let target = self.0.borrow().get(&self.label(to)).cloned();
                match target {
                    Some(r) => r.send(Frame::Deliver(self.label(from), p)),
                    None => back.send(Frame::Nack(to, 1)),
                }
            }
            Frame::Ping => back.send(Frame::Pong),
            Frame::RoomOpen(code) => {
                self.1.borrow_mut().insert(code, from);
            }
            Frame::RoomJoin(code) => {
                let opener = self.1.borrow_mut().remove(&code);
                let target = opener.and_then(|o| self.0.borrow().get(&o).cloned().map(|r| (o, r)));
                if let Some((opener, route)) = target {
                    route.send(Frame::RoomPeer(from));
                    back.send(Frame::RoomPeer(opener));
                }
            }
            _ => {}
        }
    }

    pub fn web(&self, identity: Identity, trusted: &[(Fingerprint, &str)]) -> Web {
        let pins = WebPins::new(trusted.iter().map(|(f, n)| (*f, n.to_string())).collect());
        self.web_with(identity, pins)
    }

    pub fn web_with(&self, identity: Identity, pins: WebPins) -> Web {
        let fp = identity.fingerprint();
        let (to_web, mut inbox) = unbounded_channel::<Vec<u8>>();
        let (out_tx, mut outbox) = unbounded_channel::<Vec<u8>>();
        let (ev_tx, events) = unbounded_channel();
        let session = WebSession::new(
            identity,
            pins.clone(),
            ORIGIN.into(),
            Rt,
            Arc::new(Tok),
            Box::new(move |b| {
                let _ = out_tx.send(b);
            }),
            Box::new(move |e| {
                let _ = ev_tx.send(e);
            }),
        );
        let s = session.clone();
        tokio::task::spawn_local(async move {
            while let Some(b) = inbox.recv().await {
                s.receive(&b);
            }
        });
        let sent = Rc::new(RefCell::new(Vec::new()));
        let (sw, log, back) = (self.clone(), sent.clone(), Route::Web(to_web.clone()));
        tokio::task::spawn_local(async move {
            let mut me = None;
            while let Some(b) = outbox.recv().await {
                let f = decode(&b).expect("web sends valid frames");
                log.borrow_mut().push(f.clone());
                match (f, me) {
                    (Frame::Auth { cert, sig }, None) if verifies(&cert, &NONCE, ORIGIN, &sig) => {
                        let id = Fingerprint::of(&cert).0;
                        sw.0.borrow_mut().insert(id, back.clone());
                        me = Some(id);
                    }
                    (other, Some(id)) => sw.route(id, other, &back),
                    _ => {}
                }
            }
        });
        Web {
            session,
            pins,
            fp,
            to_web,
            events: tokio::sync::Mutex::new(events),
            sent,
        }
    }

    fn attach(&self, id: [u8; 32]) -> DuplexStream {
        let (near, far) = duplex(1 << 20);
        let (mut rd, mut wr) = tokio::io::split(far);
        let (tx, mut rx) = unbounded_channel::<Frame>();
        let back = Route::Desk(tx);
        self.0.borrow_mut().insert(id, back.clone());
        tokio::task::spawn_local(async move {
            while let Some(f) = rx.recv().await {
                let b = encode(&f);
                let len = u32::try_from(b.len()).unwrap().to_be_bytes();
                if wr.write_all(&len).await.is_err() || wr.write_all(&b).await.is_err() {
                    break;
                }
            }
        });
        let sw = self.clone();
        tokio::task::spawn_local(async move {
            loop {
                let mut len = [0u8; 4];
                if rd.read_exact(&mut len).await.is_err() {
                    break;
                }
                let mut b = vec![0u8; u32::from_be_bytes(len) as usize];
                if rd.read_exact(&mut b).await.is_err() {
                    break;
                }
                let Ok(f) = decode(&b) else { break };
                sw.route(id, f, &back);
            }
        });
        near
    }

    pub async fn desktop(&self, pinned: &[(Fingerprint, &str, Kind)]) -> Desk {
        let id = Identity::generate();
        let fp = id.fingerprint();
        let dir = std::env::temp_dir().join(format!("pastevia-wasm-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let peers = Peers::load(dir.join("peers.json")).unwrap();
        for (f, n, k) in pinned {
            peers
                .add(Peer {
                    fingerprint: *f,
                    name: n.to_string(),
                    kind: *k,
                    origin: pastevia_lib::transport::Origin::Lan,
                })
                .unwrap();
        }
        let cfg = Config::default();
        let tls = Rc::new(Tls::pinned(&id, peers.clone()));
        let links = Arc::new(RelayLinks::default());
        let (got_tx, got) = mpsc::channel(8);
        let relay = relay_input("relay.example.com:47400", &"01".repeat(32)).unwrap();
        let control = RelayControl::new(Some(relay));
        let sw = self.clone();
        let connect = move |_, _| {
            let near = sw.attach(fp.0);
            async move { Ok::<_, TransportError>(near) }
        };
        let (own, accept_tls) = (id.device_id(), tls.clone());
        let budget = Arc::new(Budget::default());
        let on_accept = move |from: Fingerprint, stream: DuplexStream| {
            let (own, tls, tx) = (own.clone(), accept_tls.clone(), got_tx.clone());
            let budget = budget.clone();
            tokio::task::spawn_local(async move {
                if let Ok(link) = accept_stream(stream, &own, &tls).await {
                    let Some(_slot) = budget.link(from) else {
                        return;
                    };
                    run_receiver(
                        link,
                        &own,
                        &cfg,
                        |_, _, n| budget.charge(from, n).into(),
                        tx,
                    )
                    .await;
                }
            });
        };
        let (p, l) = (peers.clone(), links.clone());
        tokio::task::spawn_local(async move {
            run_relay(&control, p, connect, l, on_accept, cfg).await;
        });
        while !self.0.borrow().contains_key(&fp.0) {
            tokio::task::yield_now().await;
        }
        Desk {
            id,
            fp,
            peers,
            links,
            tls,
            got,
        }
    }
}
