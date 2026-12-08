use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::Serialize;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::transport::pairing::{self, Code, Confirm, PairError};
use crate::transport::{Config, Identity, PairingListener, Peer, Peers};

pub const PAIR_PORT: u16 = 47322;

const ALREADY_RUNNING: &str = "pairing already running";
const PORT_IN_USE: &str = "pairing port in use";
const CANCELLED: &str = "cancelled";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Status {
    #[default]
    Idle,
    Waiting,
    Connecting,
    Code {
        code: String,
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
                inner.generation += 1;
                Ok(inner.generation)
            }
            _ => Err(ALREADY_RUNNING.to_owned()),
        }
    }

    fn finish(&self, generation: u64, result: Result<Peer, PairError>) {
        let mut inner = self.lock();
        if inner.generation != generation {
            return;
        }
        let paired = result.is_ok();
        inner.status = match result {
            Ok(peer) => Status::Paired { peer: peer.name },
            Err(e) => Status::Failed {
                reason: e.to_string(),
            },
        };
        inner.answer = None;
        drop(inner);
        if let (true, Some(run)) = (paired, &self.on_paired) {
            run();
        }
    }

    fn show_code(
        &self,
        generation: u64,
        code: String,
        peer: String,
    ) -> Option<oneshot::Receiver<bool>> {
        let mut inner = self.lock();
        if inner.generation != generation {
            return None;
        }
        let (tx, rx) = oneshot::channel();
        inner.status = Status::Code { code, peer };
        inner.answer = Some(tx);
        Some(rx)
    }

    pub async fn start_wait(
        &self,
        identity: Arc<Identity>,
        peers: Peers,
        name: String,
    ) -> Result<(), String> {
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
        let me = self.clone();
        let task = tokio::spawn(async move {
            let mut confirm = UiConfirm(me.clone(), generation);
            let r = pairing::wait(listener, &name, &mut confirm, &peers, &Config::default()).await;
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
        let task = tokio::spawn(async move {
            let mut confirm = UiConfirm(me.clone(), generation);
            let cfg = Config::default();
            let r = pairing::connect(addr, &identity, &name, &mut confirm, &peers, &cfg).await;
            me.finish(generation, r);
        });
        self.keep(generation, task);
        Ok(())
    }

    fn keep(&self, generation: u64, task: JoinHandle<()>) {
        let mut inner = self.lock();
        if inner.generation != generation {
            task.abort();
        }
        inner.task = Some(task);
    }

    pub fn status(&self) -> Status {
        self.lock().status.clone()
    }

    pub fn answer(&self, accept: bool) -> Result<(), String> {
        let mut inner = self.lock();
        if !matches!(inner.status, Status::Code { .. }) {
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
            Status::Waiting | Status::Connecting => {
                if let Some(task) = &inner.task {
                    task.abort();
                }
                inner.generation += 1;
                inner.status = Status::Failed {
                    reason: CANCELLED.to_owned(),
                };
                Ok(())
            }
            Status::Code { .. } => {
                drop(inner);
                self.answer(false)
            }
            _ => Err("cannot cancel now".to_owned()),
        }
    }
}

struct UiConfirm(PairingSession, u64);

impl Confirm for UiConfirm {
    async fn confirm(&mut self, code: Code, peer_name: &str) -> bool {
        match self
            .0
            .show_code(self.1, code.to_string(), peer_name.to_owned())
        {
            Some(rx) => rx.await.unwrap_or(false),
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::time::Duration;

    fn free_port() -> u16 {
        TcpListener::bind("0.0.0.0:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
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

    async fn armed_pair() -> (Side, Side) {
        let port = free_port();
        let (a, b) = (side(port), side(port));
        a.session
            .start_wait(a.identity.clone(), a.peers.clone(), "A".into())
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
            a.session
                .start_wait(a.identity.clone(), a.peers.clone(), "A".into())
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
            .start_wait(a.identity.clone(), a.peers.clone(), "A".into())
            .await
            .unwrap();
        assert_eq!(a.session.cancel(), Ok(()));
        assert_eq!(
            a.session.status(),
            Status::Failed {
                reason: "cancelled".into()
            }
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(TcpListener::bind(("0.0.0.0", port)).is_ok());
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
            .start_wait(a.identity.clone(), a.peers.clone(), "A".into())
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
            a.session
                .start_wait(a.identity.clone(), a.peers.clone(), "A".into())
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
        assert!(s.show_code(old, "000001".into(), "x".into()).is_none());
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
        };
        let g = s.begin(Status::Connecting).unwrap();
        s.finish(g, Err(PairError::Rejected));
        assert_eq!(count.load(Ordering::SeqCst), 0);
        let g = s.begin(Status::Connecting).unwrap();
        s.finish(g - 1, Ok(peer()));
        assert_eq!(count.load(Ordering::SeqCst), 0);
        s.finish(g, Ok(peer()));
        assert_eq!(count.load(Ordering::SeqCst), 1);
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
}
