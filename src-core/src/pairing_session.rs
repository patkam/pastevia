use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::Serialize;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::pair_link::PairLink;
use crate::transport::pairing::{self, Code, Confirm, PairError};
use crate::transport::room::pair_web;
use crate::transport::{
    Config, Identity, PairingListener, Peer, Peers, RelayLinks, TransportError,
};
use pastevia_proto::room::RoomReason;

pub const PAIR_PORT: u16 = 47322;

const ALREADY_RUNNING: &str = "pairing already running";
const PORT_IN_USE: &str = "pairing port in use";
const CANCELLED: &str = "cancelled";
const SESSION_ENDED: &str = "relay session ended";
const WAIT_EXPIRED: &str = "pairing wait expired";

fn web_reason(e: &PairError) -> String {
    match e {
        PairError::Room(RoomReason::Ended) => SESSION_ENDED.to_owned(),
        PairError::Room(RoomReason::Expired) | PairError::Timeout => WAIT_EXPIRED.to_owned(),
        other => other.to_string(),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Status {
    #[default]
    Idle,
    Waiting,
    Connecting,
    Web {
        string: String,
    },
    Code {
        code: String,
        peer: String,
    },
    Approve {
        peer: String,
    },
    Confirming,
    Paired {
        peer: String,
    },
    Failed {
        reason: String,
    },
}

#[derive(Default)]
struct Inner {
    status: Status,
    answer: Option<oneshot::Sender<bool>>,
    task: Option<JoinHandle<()>>,
    generation: u64,
    qr: Option<PairLink>,
}

#[derive(Clone)]
pub struct PairingSession {
    inner: Arc<Mutex<Inner>>,
    port: u16,
    on_paired: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl PairingSession {
    pub fn new(port: u16) -> Self {
        Self {
            inner: Arc::default(),
            port,
            on_paired: None,
        }
    }

    pub fn on_paired(mut self, run: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_paired = Some(Arc::new(run));
        self
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn begin(&self, next: Status) -> Result<u64, String> {
        let mut inner = self.lock();
        match inner.status {
            Status::Idle | Status::Paired { .. } | Status::Failed { .. } => {
                inner.status = next;
                inner.answer = None;
                inner.qr = None;
                inner.generation += 1;
                Ok(inner.generation)
            }
            _ => Err(ALREADY_RUNNING.to_owned()),
        }
    }

    fn finish(&self, generation: u64, result: Result<Peer, PairError>) {
        self.finish_with(generation, result, PairError::to_string);
    }

    fn finish_with(
        &self,
        generation: u64,
        result: Result<Peer, PairError>,
        reason: fn(&PairError) -> String,
    ) {
        let mut inner = self.lock();
        let paired = result.is_ok();
        let cancelled_just_now = inner.generation == generation + 1
            && matches!(&inner.status, Status::Failed { reason } if reason == CANCELLED);
        if inner.generation == generation || (paired && cancelled_just_now) {
            inner.status = match result {
                Ok(peer) => Status::Paired { peer: peer.name },
                Err(e) => Status::Failed { reason: reason(&e) },
            };
            inner.answer = None;
            inner.qr = None;
        }
        drop(inner);
        if let (true, Some(run)) = (paired, &self.on_paired) {
            run();
        }
    }

    fn ask(&self, generation: u64, status: Status) -> Option<oneshot::Receiver<bool>> {
        let mut inner = self.lock();
        if inner.generation != generation {
            return None;
        }
        let (tx, rx) = oneshot::channel();
        inner.status = status;
        inner.answer = Some(tx);
        inner.qr = None;
        Some(rx)
    }

    pub async fn start_wait(
        &self,
        identity: Arc<Identity>,
        peers: Peers,
        name: String,
        hosts: Vec<Ipv4Addr>,
    ) -> Result<(), String> {
        let secret = pairing::QrSecret::generate().map_err(|e| e.to_string())?;
        let generation = self.begin(Status::Waiting)?;
        let old = self.lock().task.take();
        if let Some(task) = old {
            task.abort();
            let _ = task.await;
        }
        let addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, self.port));
        let Ok(listener) = PairingListener::bind(addr, &identity).await else {
            let mut inner = self.lock();
            if inner.generation == generation {
                inner.status = Status::Failed {
                    reason: PORT_IN_USE.to_owned(),
                };
            }
            return Err(PORT_IN_USE.to_owned());
        };
        {
            let mut inner = self.lock();
            if inner.generation == generation && !hosts.is_empty() {
                inner.qr = Some(PairLink {
                    hosts,
                    port: self.port,
                    fingerprint: identity.fingerprint(),
                    secret: secret.clone(),
                });
            }
        }
        let me = self.clone();
        let task = spawn(async move {
            let mut confirm = UiConfirm(me.clone(), generation);
            let cfg = Config::default();
            let r = pairing::wait_qr(listener, &name, &secret, &mut confirm, &peers, &cfg).await;
            me.finish(generation, r);
        });
        self.keep(generation, task);
        Ok(())
    }

    pub fn start_connect(
        &self,
        ip: Ipv4Addr,
        identity: Arc<Identity>,
        peers: Peers,
        name: String,
    ) -> Result<(), String> {
        let generation = self.begin(Status::Connecting)?;
        let addr = SocketAddr::V4(SocketAddrV4::new(ip, self.port));
        let me = self.clone();
        let task = spawn(async move {
            let mut confirm = UiConfirm(me.clone(), generation);
            let cfg = Config::default();
            let r = pairing::connect(addr, &identity, &name, &mut confirm, &peers, &cfg).await;
            me.finish(generation, r);
        });
        self.keep(generation, task);
        Ok(())
    }

    pub fn start_web(
        &self,
        links: Arc<RelayLinks>,
        identity: Arc<Identity>,
        peers: Peers,
        name: String,
    ) -> Result<(), String> {
        let generation = self.begin(Status::Connecting)?;
        let me = self.clone();
        let task = spawn(async move {
            let shown = me.clone();
            let show = move |string| shown.show_web(generation, string);
            let r = pair_web(&links, &identity, &name, &peers, show).await;
            me.finish_with(generation, r, web_reason);
        });
        self.keep(generation, task);
        Ok(())
    }

    fn show_web(&self, generation: u64, string: String) {
        let mut inner = self.lock();
        if inner.generation == generation {
            inner.status = Status::Web { string };
        }
    }

    fn keep(&self, generation: u64, task: JoinHandle<()>) {
        let mut inner = self.lock();
        if inner.generation != generation {
            task.abort();
        }
        inner.task = Some(task);
    }

    pub fn qr_link(&self) -> Option<PairLink> {
        let inner = self.lock();
        match inner.status {
            Status::Waiting => inner.qr.clone(),
            _ => None,
        }
    }

    pub fn start_link(
        &self,
        link: PairLink,
        identity: Arc<Identity>,
        peers: Peers,
        name: String,
    ) -> Result<(), String> {
        let generation = self.begin(Status::Connecting)?;
        let me = self.clone();
        let task = spawn(async move {
            let mut confirm = UiConfirm(me.clone(), generation);
            let cfg = Config::default();
            let mut r = Err(PairError::Transport(TransportError::Io));
            for host in &link.hosts {
                let addr = SocketAddr::V4(SocketAddrV4::new(*host, link.port));
                r = pairing::connect_qr(
                    addr,
                    &identity,
                    &name,
                    link.fingerprint,
                    &link.secret,
                    &mut confirm,
                    &peers,
                    &cfg,
                )
                .await;
                if !matches!(r, Err(PairError::Transport(_) | PairError::Mismatch)) {
                    break;
                }
            }
            me.finish(generation, r);
        });
        self.keep(generation, task);
        Ok(())
    }

    pub fn status(&self) -> Status {
        self.lock().status.clone()
    }

    pub fn answer(&self, accept: bool) -> Result<(), String> {
        let mut inner = self.lock();
        if !matches!(inner.status, Status::Code { .. } | Status::Approve { .. }) {
            return Err("no code to answer".to_owned());
        }
        let tx = inner.answer.take().ok_or("no code to answer")?;
        inner.status = Status::Confirming;
        let _ = tx.send(accept);
        Ok(())
    }

    pub fn cancel(&self) -> Result<(), String> {
        let mut inner = self.lock();
        match inner.status {
            Status::Waiting | Status::Connecting | Status::Web { .. } => {
                if let Some(task) = &inner.task {
                    task.abort();
                }
                inner.generation += 1;
                inner.status = Status::Failed {
                    reason: CANCELLED.to_owned(),
                };
                Ok(())
            }
            Status::Code { .. } | Status::Approve { .. } => {
                drop(inner);
                self.answer(false)
            }
            _ => Err("cannot cancel now".to_owned()),
        }
    }
}

struct UiConfirm(PairingSession, u64);

impl Confirm for UiConfirm {
    async fn confirm(&mut self, code: Option<Code>, peer_name: &str) -> bool {
        let peer = peer_name.to_owned();
        let status = match code {
            Some(code) => Status::Code {
                code: code.to_string(),
                peer,
            },
            None => Status::Approve { peer },
        };
        match self.0.ask(self.1, status) {
            Some(rx) => rx.await.unwrap_or(false),
            None => false,
        }
    }
}

fn spawn(task: impl Future<Output = ()> + Send + 'static) -> JoinHandle<()> {
    let tauri::async_runtime::RuntimeHandle::Tokio(runtime) = tauri::async_runtime::handle();
    runtime.spawn(task)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::time::Duration;

    fn free_port() -> u16 {
        static NEXT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(31000);
        loop {
            let port = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            assert!(port < 32000, "no free test port");
            if TcpListener::bind(("0.0.0.0", port)).is_ok() {
                return port;
            }
        }
    }

    fn store() -> Peers {
        let d = std::env::temp_dir().join(format!("pastevia-session-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        Peers::load(d.join("peers.json")).unwrap()
    }

    struct Side {
        session: PairingSession,
        identity: Arc<Identity>,
        peers: Peers,
    }

    fn side(port: u16) -> Side {
        Side {
            session: PairingSession::new(port),
            identity: Arc::new(Identity::generate()),
            peers: store(),
        }
    }

    async fn until(s: &PairingSession, ok: impl Fn(&Status) -> bool) -> Status {
        for _ in 0..500 {
            let st = s.status();
            if ok(&st) {
                return st;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("status never matched; last {:?}", s.status());
    }

    fn is_code(s: &Status) -> bool {
        matches!(s, Status::Code { .. })
    }

    fn is_final(s: &Status) -> bool {
        matches!(s, Status::Paired { .. } | Status::Failed { .. })
    }

    fn settle(s: &PairingSession) -> Status {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !is_final(&s.status()) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        s.status()
    }

    fn off_runtime(start: impl FnOnce() -> Result<(), String> + Send + 'static) {
        std::thread::spawn(start).join().unwrap().unwrap();
    }

    #[test]
    fn qr_link_starts_from_a_thread_without_runtime() {
        let b = side(free_port());
        let session = b.session.clone();
        let link = PairLink {
            hosts: vec![],
            port: free_port(),
            fingerprint: Identity::generate().fingerprint(),
            secret: crate::transport::pairing::QrSecret::from_bytes([7; 32]),
        };
        off_runtime(move || session.start_link(link, b.identity, b.peers, "B".into()));
        assert!(matches!(settle(&b.session), Status::Failed { .. }));
    }

    #[test]
    fn connect_starts_from_a_thread_without_runtime() {
        let b = side(free_port());
        let session = b.session.clone();
        off_runtime(move || {
            session.start_connect(Ipv4Addr::LOCALHOST, b.identity, b.peers, "B".into())
        });
        assert!(matches!(settle(&b.session), Status::Failed { .. }));
    }

    async fn armed_pair() -> (Side, Side) {
        let port = free_port();
        let (a, b) = (side(port), side(port));
        a.session
            .start_wait(
                a.identity.clone(),
                a.peers.clone(),
                "A".into(),
                vec![Ipv4Addr::LOCALHOST],
            )
            .await
            .unwrap();
        b.session
            .start_connect(
                Ipv4Addr::LOCALHOST,
                b.identity.clone(),
                b.peers.clone(),
                "B".into(),
            )
            .unwrap();
        (a, b)
    }

    async fn qr_armed() -> (Side, Side, PairLink) {
        let port = free_port();
        let (a, b) = (side(port), side(port));
        assert_eq!(a.session.qr_link(), None);
        a.session
            .start_wait(
                a.identity.clone(),
                a.peers.clone(),
                "A".into(),
                vec![Ipv4Addr::LOCALHOST],
            )
            .await
            .unwrap();
        let link = a.session.qr_link().unwrap();
        assert_eq!(link.hosts, [Ipv4Addr::LOCALHOST]);
        assert_eq!(link.port, port);
        assert_eq!(link.fingerprint, a.identity.fingerprint());
        b.session
            .start_link(
                link.clone(),
                b.identity.clone(),
                b.peers.clone(),
                "B".into(),
            )
            .unwrap();
        (a, b, link)
    }

    fn is_approve(s: &Status) -> bool {
        matches!(s, Status::Approve { .. })
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn qr_link_pairs_after_both_approve() {
        let (a, b, _) = qr_armed().await;
        assert_eq!(
            until(&a.session, is_approve).await,
            Status::Approve { peer: "B".into() }
        );
        assert_eq!(
            until(&b.session, is_approve).await,
            Status::Approve { peer: "A".into() }
        );
        b.session.answer(true).unwrap();
        a.session.answer(true).unwrap();
        assert_eq!(
            until(&a.session, is_final).await,
            Status::Paired { peer: "B".into() }
        );
        assert_eq!(
            until(&b.session, is_final).await,
            Status::Paired { peer: "A".into() }
        );
        assert!(a.peers.contains(&b.identity.fingerprint()));
        assert!(b.peers.contains(&a.identity.fingerprint()));
        assert_eq!(a.session.qr_link(), None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn qr_link_denied_pins_neither() {
        let (a, b, _) = qr_armed().await;
        until(&a.session, is_approve).await;
        until(&b.session, is_approve).await;
        a.session.cancel().unwrap();
        b.session.answer(true).unwrap();
        assert!(matches!(
            until(&a.session, is_final).await,
            Status::Failed { .. }
        ));
        assert!(matches!(
            until(&b.session, is_final).await,
            Status::Failed { .. }
        ));
        assert!(a.peers.list().is_empty() && b.peers.list().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn qr_link_scanner_cancel_pins_nothing() {
        let (a, b, _) = qr_armed().await;
        until(&b.session, is_approve).await;
        a.session.answer(true).unwrap();
        b.session.cancel().unwrap();
        assert!(matches!(
            until(&a.session, is_final).await,
            Status::Failed { .. }
        ));
        assert!(matches!(
            until(&b.session, is_final).await,
            Status::Failed { .. }
        ));
        assert!(a.peers.list().is_empty() && b.peers.list().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn qr_link_wrong_device_fails_visibly() {
        let port = free_port();
        let (a, b) = (side(port), side(port));
        a.session
            .start_wait(
                a.identity.clone(),
                a.peers.clone(),
                "A".into(),
                vec![Ipv4Addr::LOCALHOST],
            )
            .await
            .unwrap();
        let mut link = a.session.qr_link().unwrap();
        link.fingerprint = Identity::generate().fingerprint();
        b.session
            .start_link(link, b.identity.clone(), b.peers.clone(), "B".into())
            .unwrap();
        assert_eq!(
            until(&b.session, is_final).await,
            Status::Failed {
                reason: "pairing device mismatch".into()
            }
        );
        assert!(b.peers.list().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn qr_link_tries_the_next_host() {
        let port = free_port();
        let (a, b) = (side(port), side(port));
        a.session
            .start_wait(
                a.identity.clone(),
                a.peers.clone(),
                "A".into(),
                vec![Ipv4Addr::LOCALHOST],
            )
            .await
            .unwrap();
        let mut link = a.session.qr_link().unwrap();
        link.hosts = vec![Ipv4Addr::new(127, 0, 0, 2), Ipv4Addr::LOCALHOST];
        let closed = TcpListener::bind((Ipv4Addr::new(127, 0, 0, 2), port));
        drop(closed);
        b.session
            .start_link(link, b.identity.clone(), b.peers.clone(), "B".into())
            .unwrap();
        until(&a.session, is_approve).await;
        until(&b.session, is_approve).await;
        a.session.answer(true).unwrap();
        b.session.answer(true).unwrap();
        assert_eq!(
            until(&b.session, is_final).await,
            Status::Paired { peer: "A".into() }
        );
    }

    #[test]
    fn approve_status_json() {
        assert_eq!(
            serde_json::to_string(&Status::Approve { peer: "B".into() }).unwrap(),
            r#"{"state":"approve","peer":"B"}"#
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pairs_end_to_end() {
        let (a, b) = armed_pair().await;
        let ca = until(&a.session, is_code).await;
        let cb = until(&b.session, is_code).await;
        let (Status::Code { code: x, peer: pa }, Status::Code { code: y, peer: pb }) = (ca, cb)
        else {
            unreachable!()
        };
        assert_eq!(x, y);
        assert_eq!(x.len(), 6);
        assert_eq!((pa.as_str(), pb.as_str()), ("B", "A"));
        a.session.answer(true).unwrap();
        b.session.answer(true).unwrap();
        assert_eq!(
            until(&a.session, is_final).await,
            Status::Paired { peer: "B".into() }
        );
        assert_eq!(
            until(&b.session, is_final).await,
            Status::Paired { peer: "A".into() }
        );
        assert!(a.peers.contains(&b.identity.fingerprint()));
        assert!(b.peers.contains(&a.identity.fingerprint()));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn reject_ends_failed_and_unpinned() {
        let (a, b) = armed_pair().await;
        until(&a.session, is_code).await;
        until(&b.session, is_code).await;
        a.session.answer(true).unwrap();
        b.session.answer(false).unwrap();
        let rejected = Status::Failed {
            reason: "pairing rejected".into(),
        };
        assert_eq!(until(&a.session, is_final).await, rejected);
        assert_eq!(until(&b.session, is_final).await, rejected);
        assert!(a.peers.list().is_empty() && b.peers.list().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn second_start_is_refused() {
        let a = side(free_port());
        let start = || {
            a.session.start_wait(
                a.identity.clone(),
                a.peers.clone(),
                "A".into(),
                vec![Ipv4Addr::LOCALHOST],
            )
        };
        start().await.unwrap();
        assert_eq!(start().await, Err("pairing already running".into()));
        assert_eq!(
            a.session.start_connect(
                Ipv4Addr::LOCALHOST,
                a.identity.clone(),
                a.peers.clone(),
                "A".into()
            ),
            Err("pairing already running".into())
        );
        assert_eq!(a.session.status(), Status::Waiting);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn answer_outside_code_is_refused() {
        let a = side(free_port());
        assert_eq!(a.session.status(), Status::Idle);
        assert_eq!(a.session.answer(true), Err("no code to answer".into()));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn cancel_while_waiting() {
        let port = free_port();
        let a = side(port);
        a.session
            .start_wait(
                a.identity.clone(),
                a.peers.clone(),
                "A".into(),
                vec![Ipv4Addr::LOCALHOST],
            )
            .await
            .unwrap();
        assert_eq!(a.session.cancel(), Ok(()));
        assert_eq!(
            a.session.status(),
            Status::Failed {
                reason: "cancelled".into()
            }
        );
        let freed = async {
            while TcpListener::bind(("0.0.0.0", port)).is_err() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        let limit = Duration::from_secs(10);
        assert!(tokio::time::timeout(limit, freed).await.is_ok());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn cancel_while_code_rejects() {
        let (a, b) = armed_pair().await;
        until(&a.session, is_code).await;
        until(&b.session, is_code).await;
        b.session.answer(true).unwrap();
        assert_eq!(a.session.cancel(), Ok(()));
        let rejected = Status::Failed {
            reason: "pairing rejected".into(),
        };
        assert_eq!(until(&a.session, is_final).await, rejected);
        assert_eq!(until(&b.session, is_final).await, rejected);
        assert!(a.peers.list().is_empty() && b.peers.list().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn cancel_in_confirming_is_refused() {
        let (a, b) = armed_pair().await;
        until(&a.session, is_code).await;
        until(&b.session, is_code).await;
        a.session.answer(true).unwrap();
        assert_eq!(a.session.status(), Status::Confirming);
        assert_eq!(a.session.cancel(), Err("cannot cancel now".into()));
        b.session.answer(false).unwrap();
        until(&a.session, is_final).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn port_in_use_fails_visibly() {
        let port = free_port();
        let _held = TcpListener::bind(("0.0.0.0", port)).unwrap();
        let a = side(port);
        let r = a
            .session
            .start_wait(
                a.identity.clone(),
                a.peers.clone(),
                "A".into(),
                vec![Ipv4Addr::LOCALHOST],
            )
            .await;
        assert_eq!(r, Err("pairing port in use".into()));
        assert_eq!(
            a.session.status(),
            Status::Failed {
                reason: "pairing port in use".into()
            }
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn start_after_final_state_is_allowed() {
        let a = side(free_port());
        let start = || {
            a.session.start_wait(
                a.identity.clone(),
                a.peers.clone(),
                "A".into(),
                vec![Ipv4Addr::LOCALHOST],
            )
        };
        start().await.unwrap();
        a.session.cancel().unwrap();
        assert!(start().await.is_ok());
        assert_eq!(a.session.status(), Status::Waiting);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn stale_task_cannot_overwrite_a_new_pairing() {
        let s = PairingSession::new(free_port());
        let old = s.begin(Status::Waiting).unwrap();
        s.cancel().unwrap();
        s.begin(Status::Connecting).unwrap();
        let code = Status::Code {
            code: "000001".into(),
            peer: "x".into(),
        };
        assert!(s.ask(old, code).is_none());
        s.finish(old, Err(PairError::Rejected));
        assert_eq!(s.status(), Status::Connecting);
        assert_eq!(s.answer(true), Err("no code to answer".into()));
    }

    #[test]
    fn on_paired_runs_only_after_a_successful_pairing() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let count = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&count);
        let s = PairingSession::new(free_port()).on_paired(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        });
        let peer = || Peer {
            fingerprint: Identity::generate().fingerprint(),
            name: "PC".into(),
            kind: crate::transport::Kind::App,
            origin: crate::transport::Origin::Lan,
        };
        let g = s.begin(Status::Connecting).unwrap();
        s.finish(g, Err(PairError::Rejected));
        assert_eq!(count.load(Ordering::SeqCst), 0);
        let g = s.begin(Status::Connecting).unwrap();
        s.finish(g - 1, Ok(peer()));
        assert_eq!(s.status(), Status::Connecting);
        assert_eq!(count.load(Ordering::SeqCst), 1);
        s.finish(g, Ok(peer()));
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn on_paired_runs_after_the_session_lock_is_released() {
        use std::sync::{OnceLock, mpsc};
        let cell: Arc<OnceLock<PairingSession>> = Arc::default();
        let (tx, rx) = mpsc::channel();
        let seen = Arc::clone(&cell);
        let s = PairingSession::new(free_port()).on_paired(move || {
            let _ = tx.send(seen.get().map(PairingSession::status));
        });
        assert!(cell.set(s.clone()).is_ok());
        let g = s.begin(Status::Connecting).unwrap();
        let peer = Peer {
            fingerprint: Identity::generate().fingerprint(),
            name: "PC".into(),
            kind: crate::transport::Kind::App,
            origin: crate::transport::Origin::Lan,
        };
        std::thread::spawn(move || s.finish(g, Ok(peer)));
        let status = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("on_paired ran while the session lock was held");
        assert_eq!(status, Some(Status::Paired { peer: "PC".into() }));
    }

    #[test]
    fn status_serializes_for_the_ui() {
        let code = Status::Code {
            code: "012345".into(),
            peer: "a".into(),
        };
        assert_eq!(
            serde_json::to_value(code).unwrap(),
            serde_json::json!({"state": "code", "code": "012345", "peer": "a"})
        );
        assert_eq!(
            serde_json::to_value(Status::Idle).unwrap(),
            serde_json::json!({"state": "idle"})
        );
        assert_eq!(PAIR_PORT, 47322);
    }

    mod web {
        use super::*;
        use crate::transport::relay::tests::room_pair;
        use crate::transport::room::tests::join_with;
        use crate::transport::{Kind, RelayControl, RelayLinks, run_relay};
        use pastevia_proto::room::{confirm_room, initiate_room};
        use std::sync::atomic::{AtomicUsize, Ordering};

        fn desk_session() -> (PairingSession, Arc<AtomicUsize>) {
            let count = Arc::new(AtomicUsize::new(0));
            let c = Arc::clone(&count);
            let s = PairingSession::new(free_port()).on_paired(move || {
                c.fetch_add(1, Ordering::SeqCst);
            });
            (s, count)
        }

        fn same_identity(id: &Identity) -> Arc<Identity> {
            Arc::new(Identity::from_bytes(&id.to_bytes()).unwrap())
        }

        fn start(s: &PairingSession, links: &Arc<RelayLinks>, id: &Identity, peers: &Peers) {
            s.start_web(
                Arc::clone(links),
                same_identity(id),
                peers.clone(),
                "desk".into(),
            )
            .unwrap();
        }

        fn is_web(s: &Status) -> bool {
            matches!(s, Status::Web { .. })
        }

        async fn shown(s: &PairingSession) -> String {
            match until(s, is_web).await {
                Status::Web { string } => string,
                other => panic!("{other:?}"),
            }
        }

        fn is_pairing_string(s: &str) -> bool {
            let parts: Vec<&str> = s.split('-').collect();
            parts.len() == 6
                && parts.iter().all(|p| {
                    p.len() == 4
                        && p.chars()
                            .all(|c| c.is_ascii_digit() || c.is_ascii_uppercase())
                })
        }

        fn failed(reason: &str) -> Status {
            Status::Failed {
                reason: reason.into(),
            }
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn web_pairing_shows_string_then_pairs() {
            let (a, b, _w) = room_pair(false).await;
            let (s, paired) = desk_session();
            start(&s, &b.links, &b.id, &b.peers);
            let string = shown(&s).await;
            assert!(is_pairing_string(&string), "{string}");
            let (mut end, arming) = join_with(&a, &string).await;
            let name = initiate_room(&mut end.link, arming, "browser")
                .await
                .unwrap();
            confirm_room(&mut end.link).await.unwrap();
            assert_eq!(name, "desk");
            assert_eq!(
                until(&s, is_final).await,
                Status::Paired {
                    peer: "browser".into()
                }
            );
            assert_eq!(paired.load(Ordering::SeqCst), 1);
            assert_eq!(
                b.peers.list(),
                vec![Peer {
                    fingerprint: a.id.fingerprint(),
                    name: "browser".into(),
                    kind: Kind::Web,
                    origin: crate::transport::Origin::Lan,
                }]
            );
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn lan_and_qr_refused_during_web_pairing() {
            let (_a, b, _w) = room_pair(false).await;
            let (s, _) = desk_session();
            start(&s, &b.links, &b.id, &b.peers);
            shown(&s).await;
            let busy = Err(ALREADY_RUNNING.to_owned());
            let id = same_identity(&b.id);
            assert_eq!(
                s.start_connect(
                    Ipv4Addr::LOCALHOST,
                    Arc::clone(&id),
                    b.peers.clone(),
                    "d".into()
                ),
                busy
            );
            let link = PairLink {
                hosts: vec![Ipv4Addr::LOCALHOST],
                port: 1,
                fingerprint: Identity::generate().fingerprint(),
                secret: pairing::QrSecret::generate().unwrap(),
            };
            assert_eq!(
                s.start_link(link, Arc::clone(&id), b.peers.clone(), "d".into()),
                busy
            );
            assert_eq!(
                s.start_wait(Arc::clone(&id), b.peers.clone(), "d".into(), vec![])
                    .await,
                busy
            );
            assert_eq!(
                s.start_web(Arc::clone(&b.links), id, b.peers.clone(), "d".into()),
                busy
            );
            assert!(is_web(&s.status()));
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn web_pairing_refused_during_lan_wait() {
            let (_a, b, _w) = room_pair(false).await;
            let (s, _) = desk_session();
            s.start_wait(same_identity(&b.id), b.peers.clone(), "d".into(), vec![])
                .await
                .unwrap();
            assert_eq!(
                s.start_web(
                    Arc::clone(&b.links),
                    same_identity(&b.id),
                    b.peers.clone(),
                    "d".into()
                ),
                Err(ALREADY_RUNNING.to_owned())
            );
            assert_eq!(s.status(), Status::Waiting);
            s.cancel().unwrap();
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn web_pairing_without_session_fails_at_once() {
            let (s, _) = desk_session();
            let links = Arc::new(RelayLinks::default());
            let started = std::time::Instant::now();
            start(&s, &links, &Identity::generate(), &store());
            assert_eq!(until(&s, is_final).await, failed("relay offline"));
            assert!(started.elapsed() < Duration::from_secs(1));
        }

        fn browser_peer() -> Peer {
            Peer {
                fingerprint: Identity::generate().fingerprint(),
                name: "tab".into(),
                kind: Kind::Web,
                origin: crate::transport::Origin::Lan,
            }
        }

        #[test]
        fn pairing_that_lands_after_cancel_still_counts() {
            let (s, count) = desk_session();
            let generation = s.begin(Status::Connecting).unwrap();
            s.cancel().unwrap();
            s.finish_with(generation, Ok(browser_peer()), web_reason);
            assert_eq!(s.status(), Status::Paired { peer: "tab".into() });
            assert_eq!(count.load(Ordering::SeqCst), 1);
        }

        #[test]
        fn late_pairing_leaves_a_newer_attempt_alone() {
            let (s, count) = desk_session();
            let generation = s.begin(Status::Connecting).unwrap();
            s.cancel().unwrap();
            s.begin(Status::Connecting).unwrap();
            s.finish_with(generation, Ok(browser_peer()), web_reason);
            assert_eq!(s.status(), Status::Connecting);
            assert_eq!(count.load(Ordering::SeqCst), 1);
        }

        #[test]
        fn late_failure_after_cancel_changes_nothing() {
            let (s, count) = desk_session();
            let generation = s.begin(Status::Connecting).unwrap();
            s.cancel().unwrap();
            s.finish_with(generation, Err(PairError::Timeout), web_reason);
            assert_eq!(s.status(), failed(CANCELLED));
            assert_eq!(count.load(Ordering::SeqCst), 0);
        }

        #[test]
        fn web_pairing_starts_from_a_thread_without_runtime() {
            let (s, _) = desk_session();
            let links = Arc::new(RelayLinks::default());
            let id = Identity::generate();
            std::thread::spawn({
                let s = s.clone();
                move || start(&s, &links, &id, &store())
            })
            .join()
            .unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while !is_final(&s.status()) && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(s.status(), failed("relay offline"));
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn ended_relay_session_fails_web_pairing() {
            let (_a, b, _w) = room_pair(false).await;
            let (s, _) = desk_session();
            start(&s, &b.links, &b.id, &b.peers);
            let string = shown(&s).await;
            b.session.abort();
            assert_eq!(until(&s, is_final).await, failed("relay session ended"));
            assert!(
                !serde_json::to_string(&s.status())
                    .unwrap()
                    .contains(&string)
            );
            assert!(b.peers.list().is_empty());
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn session_end_mid_exchange_is_not_relay_offline() {
            let (a, b, _w) = room_pair(false).await;
            let (s, _) = desk_session();
            start(&s, &b.links, &b.id, &b.peers);
            let string = shown(&s).await;
            let (_end, _arming) = join_with(&a, &string).await;
            b.session.abort();
            assert_eq!(
                until(&s, is_final).await,
                failed("pairing connection failed")
            );
            assert!(b.peers.list().is_empty());
        }

        #[test]
        fn web_reasons_are_fixed_strings() {
            let cases = [
                (PairError::Offline, "relay offline"),
                (PairError::Room(RoomReason::Ended), "relay session ended"),
                (PairError::Room(RoomReason::Expired), "pairing wait expired"),
                (PairError::Timeout, "pairing wait expired"),
                (
                    PairError::Transport(TransportError::Closed),
                    "pairing connection failed",
                ),
                (PairError::Room(RoomReason::Other), "pairing room failed"),
                (PairError::Protocol, "pairing protocol error"),
                (PairError::Store, "could not save the paired device"),
            ];
            for (e, want) in cases {
                assert_eq!(web_reason(&e), want, "{e:?}");
            }
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn relay_restart_fails_web_pairing() {
            let id = Identity::generate();
            let peers = store();
            let links = Arc::new(RelayLinks::default());
            let relay =
                crate::settings::relay_input("relay.example.com:47400", &"1".repeat(64)).unwrap();
            let control = Arc::new(RelayControl::new(Some(relay)));
            let far_ends = Arc::new(std::sync::Mutex::new(Vec::new()));
            let (c, l, p, f) = (
                Arc::clone(&control),
                Arc::clone(&links),
                peers.clone(),
                Arc::clone(&far_ends),
            );
            tokio::spawn(async move {
                let connect = move |_, _| {
                    let (near, far) = tokio::io::duplex(1 << 16);
                    f.lock().unwrap().push(far);
                    std::future::ready(Ok::<_, crate::transport::TransportError>(near))
                };
                run_relay(&c, p, connect, l, |_, _| {}, Config::default()).await;
            });
            crate::transport::relay::tests::up(&links).await;
            let (s, _) = desk_session();
            start(&s, &links, &id, &peers);
            shown(&s).await;
            control.restart();
            assert_eq!(until(&s, is_final).await, failed("relay session ended"));
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn cancel_ends_web_pairing() {
            let (a, b, _w) = room_pair(false).await;
            let (s, paired) = desk_session();
            start(&s, &b.links, &b.id, &b.peers);
            let string = shown(&s).await;
            s.cancel().unwrap();
            assert_eq!(s.status(), failed(CANCELLED));
            assert!(
                !serde_json::to_string(&s.status())
                    .unwrap()
                    .contains(&string)
            );
            let (code, _) = pastevia_proto::room::parse_pairing_string(&string).unwrap();
            let attempt = async {
                let mut room = a.links.join_room(&code).ok()?;
                room.peer().await.ok()?;
                let stream = room.dial().await.ok()?;
                pastevia_proto::link::tls_client(
                    stream,
                    &crate::transport::Tls::new(&a.id, crate::transport::tls::Trust::Pairing),
                )
                .await
                .ok()
            };
            let got = tokio::time::timeout(Duration::from_secs(1), attempt).await;
            assert!(!matches!(got, Ok(Some(_))));
            assert!(b.peers.list().is_empty());
            assert_eq!(paired.load(Ordering::SeqCst), 0);
        }
    }
}
