//! Transport: carries protocol v1 envelopes between two devices.
//! The lifecycle here is portable and tested with a mock link; the
//! WebSocket adapter lives in `ws.rs`.

use std::collections::VecDeque;
use std::convert::Infallible;
use std::fmt;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::{Notify, mpsc};
use tokio::time::{sleep, timeout};
use uuid::Uuid;

use crate::protocol::{Body, Envelope, MAX_TEXT_BYTES, Reason};

pub mod pairing;
mod peers;
mod tls;
mod ws;
pub(crate) use peers::valid_name;
pub use peers::{Peer, Peers, PeersError};
pub use tls::{Fingerprint, Identity, Tls};
pub use ws::{Listener, PairingLink, PairingListener, WsLink, dial, dial_pairing};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    pub connect_timeout: Duration,
    pub reply_timeout: Duration,
    pub heartbeat: Duration,
    pub backoff: Backoff,
    pub queue_cap: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(5),
            reply_timeout: Duration::from_secs(5),
            heartbeat: Duration::from_secs(15),
            backoff: Backoff {
                base: Duration::from_millis(500),
                cap: Duration::from_secs(30),
                max_attempts: 8,
            },
            queue_cap: 32,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Backoff {
    pub base: Duration,
    pub cap: Duration,
    pub max_attempts: u32,
}

impl Backoff {
    /// The wait after `failures` (≥ 1) failures in a row, or `None` to give up.
    pub fn delay(&self, failures: u32) -> Option<Duration> {
        if failures >= self.max_attempts {
            return None;
        }
        let factor = 1u32
            .checked_shl(failures.saturating_sub(1))
            .unwrap_or(u32::MAX);
        Some(self.base.saturating_mul(factor).min(self.cap))
    }
}

/// Fixed labels only, so no address or clipboard text reaches a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportError {
    Untrusted,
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

/// Clipboard texts waiting for an ACK. The id is fixed at push, so a resend
/// carries the same messageId. The lock is never held across an await.
pub struct Outbox {
    cap: usize,
    queue: Mutex<VecDeque<(Uuid, String)>>,
    notify: Notify,
}

impl Outbox {
    pub fn new(cap: usize) -> Self {
        Self {
            cap,
            queue: Mutex::new(VecDeque::new()),
            notify: Notify::new(),
        }
    }

    /// Queues `text`; `Ok(true)` when the oldest entry was dropped to fit.
    /// Text over the protocol limit is refused here: the peer would cut the
    /// link without a reject, and the entry would block the queue for good.
    pub fn push(&self, text: String) -> Result<bool, TransportError> {
        if text.len() > MAX_TEXT_BYTES {
            return Err(TransportError::Rejected(Reason::TooLarge));
        }
        let dropped = {
            let mut q = self.lock();
            let full = q.len() >= self.cap;
            if full {
                q.pop_front();
            }
            q.push_back((Uuid::new_v4(), text));
            full
        };
        self.notify.notify_one();
        Ok(dropped)
    }

    pub fn front(&self) -> Option<(Uuid, String)> {
        self.lock().front().cloned()
    }

    pub fn remove(&self, id: Uuid) -> bool {
        let mut q = self.lock();
        let before = q.len();
        q.retain(|(i, _)| *i != id);
        q.len() != before
    }

    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub(crate) async fn changed(&self) {
        self.notify.notified().await;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<(Uuid, String)>> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One connection carrying envelopes, real or mock.
#[allow(async_fn_in_trait)]
pub trait Link {
    async fn send(&mut self, e: &Envelope) -> Result<(), TransportError>;
    async fn recv(&mut self) -> Result<Envelope, TransportError>;
}

/// Builds our next envelope on a link and advances its sequence.
fn next(own_id: &str, seq: &mut u64, message_id: Uuid, body: Body) -> Envelope {
    let e = Envelope {
        message_id,
        origin_device_id: own_id.to_owned(),
        sequence: *seq,
        body,
    };
    *seq += 1;
    e
}

async fn recv_within<L: Link>(link: &mut L, t: Duration) -> Result<Envelope, TransportError> {
    timeout(t, link.recv())
        .await
        .map_err(|_| TransportError::Timeout)?
}

/// Both sides send `hello` and expect one back. A `hello` with our own id
/// means we dialed ourselves.
pub async fn greet<L: Link>(
    link: &mut L,
    own_id: &str,
    seq: &mut u64,
    t: Duration,
) -> Result<(), TransportError> {
    link.send(&next(own_id, seq, Uuid::new_v4(), Body::Hello))
        .await?;
    let e = recv_within(link, t).await?;
    if e.body != Body::Hello || e.origin_device_id == own_id {
        return Err(TransportError::Unexpected);
    }
    Ok(())
}

/// Client lifecycle: dial, greet, send the outbox one entry at a time, ping
/// when idle, and reconnect with backoff. Returns `Untrusted` at once when
/// the peer is not trusted (fail closed), otherwise only `GaveUp`; stop it
/// early by dropping the future.
pub async fn run_sender<L, D, F>(
    mut dial: D,
    outbox: &Outbox,
    own_id: &str,
    cfg: &Config,
) -> TransportError
where
    L: Link,
    D: FnMut() -> F,
    F: Future<Output = Result<L, TransportError>>,
{
    let mut failures = 0;
    loop {
        let dialed = timeout(cfg.connect_timeout, dial())
            .await
            .unwrap_or(Err(TransportError::Timeout));
        if let Err(TransportError::Untrusted) =
            session(dialed, outbox, own_id, cfg, &mut failures).await
        {
            return TransportError::Untrusted;
        }
        failures += 1;
        match cfg.backoff.delay(failures) {
            Some(d) => sleep(d).await,
            None => return TransportError::GaveUp,
        }
    }
}

async fn session<L: Link>(
    dialed: Result<L, TransportError>,
    outbox: &Outbox,
    own_id: &str,
    cfg: &Config,
    failures: &mut u32,
) -> Result<Infallible, TransportError> {
    let mut link = dialed?;
    let mut seq = 0;
    greet(&mut link, own_id, &mut seq, cfg.reply_timeout).await?;
    loop {
        if let Some((id, text)) = outbox.front() {
            let sync = next(own_id, &mut seq, id, Body::ClipboardSync { text });
            link.send(&sync).await?;
            match recv_within(&mut link, cfg.reply_timeout).await?.body {
                Body::Ack { message_id }
                | Body::Reject {
                    message_id: Some(message_id),
                    ..
                } if message_id == id => {
                    outbox.remove(id);
                    *failures = 0;
                }
                _ => return Err(TransportError::Unexpected),
            }
        } else {
            tokio::select! {
                () = outbox.changed() => continue,
                () = sleep(cfg.heartbeat) => {}
            }
            link.send(&next(own_id, &mut seq, Uuid::new_v4(), Body::Ping))
                .await?;
            if recv_within(&mut link, cfg.reply_timeout).await?.body != Body::Pong {
                return Err(TransportError::Unexpected);
            }
            *failures = 0;
        }
    }
}

/// Server side after accept: answers `ping`, delivers `clipboard.sync` text
/// to `delivered` and ACKs only once it is handed over. Returns the first
/// error, including a silent peer (no frame for heartbeat + reply timeout).
pub async fn run_receiver<L: Link>(
    mut link: L,
    own_id: &str,
    cfg: &Config,
    delivered: mpsc::Sender<(Uuid, String)>,
) -> TransportError {
    match receive(&mut link, own_id, cfg, &delivered).await {
        Err(e) => e,
        Ok(never) => match never {},
    }
}

async fn receive<L: Link>(
    link: &mut L,
    own_id: &str,
    cfg: &Config,
    delivered: &mpsc::Sender<(Uuid, String)>,
) -> Result<Infallible, TransportError> {
    let mut seq = 0;
    greet(link, own_id, &mut seq, cfg.reply_timeout).await?;
    loop {
        let e = recv_within(link, cfg.heartbeat + cfg.reply_timeout).await?;
        let reply = match e.body {
            Body::Ping => Body::Pong,
            Body::ClipboardSync { text } => {
                delivered
                    .send((e.message_id, text))
                    .await
                    .map_err(|_| TransportError::Closed)?;
                Body::Ack {
                    message_id: e.message_id,
                }
            }
            _ => continue,
        };
        link.send(&next(own_id, &mut seq, Uuid::new_v4(), reply))
            .await?;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_to_cap_then_gives_up() {
        let b = Config::default().backoff;
        let ms: Vec<_> = (1..=7).map(|f| b.delay(f).unwrap().as_millis()).collect();
        assert_eq!(ms, [500, 1000, 2000, 4000, 8000, 16000, 30000]);
        assert_eq!(b.delay(8), None);
    }

    #[test]
    fn outbox_drops_oldest_and_removes_by_id() {
        let o = Outbox::new(2);
        assert!(!o.push("a".into()).unwrap());
        let (a, _) = o.front().unwrap();
        assert!(!o.push("b".into()).unwrap());
        assert!(o.push("c".into()).unwrap()); // "a" dropped
        assert!(!o.remove(a)); // a late id removes nothing
        assert_eq!(o.front().unwrap().1, "b");
        let (b, _) = o.front().unwrap();
        assert!(o.remove(b));
        assert_eq!(o.len(), 1);
    }

    use tokio::time::Instant;

    pub(crate) const ID: &str = "0123456789abcdef0123456789abcdef";
    pub(crate) const PEER: &str = "fedcba9876543210fedcba9876543210";

    type Inbound = mpsc::UnboundedSender<Result<Envelope, TransportError>>;

    pub(crate) struct MockLink {
        rx: mpsc::UnboundedReceiver<Result<Envelope, TransportError>>,
        tx: mpsc::UnboundedSender<Envelope>,
    }

    impl Link for MockLink {
        async fn send(&mut self, e: &Envelope) -> Result<(), TransportError> {
            let _ = self.tx.send(e.clone());
            Ok(())
        }
        async fn recv(&mut self) -> Result<Envelope, TransportError> {
            self.rx.recv().await.unwrap_or(Err(TransportError::Closed))
        }
    }

    /// The far end of a mock link, driven by the test.
    pub(crate) struct Peer {
        pub(crate) to_link: Inbound,
        pub(crate) from_link: mpsc::UnboundedReceiver<Envelope>,
    }

    impl Peer {
        pub(crate) async fn next(&mut self) -> Envelope {
            self.from_link.recv().await.expect("link sent nothing")
        }
        pub(crate) fn send(&self, e: Envelope) {
            self.to_link.send(Ok(e)).unwrap();
        }
        pub(crate) fn reply(&self, body: Body) {
            self.send(from(PEER, body));
        }
        pub(crate) async fn greet(&mut self) {
            assert_eq!(self.next().await.body, Body::Hello);
            self.reply(Body::Hello);
        }
    }

    pub(crate) fn from(origin: &str, body: Body) -> Envelope {
        Envelope {
            message_id: Uuid::new_v4(),
            origin_device_id: origin.to_owned(),
            sequence: 0,
            body,
        }
    }

    pub(crate) fn pair() -> (MockLink, Peer) {
        let (to_link, rx) = mpsc::unbounded_channel();
        let (tx, from_link) = mpsc::unbounded_channel();
        (MockLink { rx, tx }, Peer { to_link, from_link })
    }

    /// A link whose inbound side is fixed in advance and then closes.
    fn scripted(inbound: Vec<Envelope>) -> MockLink {
        let (link, peer) = pair();
        for e in inbound {
            peer.send(e);
        }
        link
    }

    /// Hands out the given links in order (`None` = dial fails), then fails.
    struct Dialer {
        links: Mutex<VecDeque<Option<MockLink>>>,
        calls: Mutex<Vec<Instant>>,
    }

    impl Dialer {
        fn new(links: Vec<Option<MockLink>>) -> Self {
            Self {
                links: Mutex::new(links.into()),
                calls: Mutex::new(Vec::new()),
            }
        }
        fn dial(&self) -> impl Future<Output = Result<MockLink, TransportError>> + use<> {
            self.calls.lock().unwrap().push(Instant::now());
            let link = self.links.lock().unwrap().pop_front().flatten();
            async move { link.ok_or(TransportError::Io) }
        }
        fn gaps_ms(&self) -> Vec<u128> {
            let c = self.calls.lock().unwrap();
            c.windows(2).map(|w| (w[1] - w[0]).as_millis()).collect()
        }
        fn count(&self) -> usize {
            self.calls.lock().unwrap().len()
        }
    }

    /// Runs the sender beside `body`; the sender must outlive it.
    async fn with_sender(dialer: &Dialer, outbox: &Outbox, body: impl Future<Output = ()>) {
        let cfg = Config::default();
        tokio::select! {
            e = run_sender(|| dialer.dial(), outbox, ID, &cfg) => panic!("sender ended: {e}"),
            () = body => {}
        }
    }

    #[tokio::test(start_paused = true)]
    async fn sends_then_removes_on_ack() {
        let (link, mut peer) = pair();
        let dialer = Dialer::new(vec![Some(link)]);
        let o = Outbox::new(4);
        o.push("x".into()).unwrap();
        with_sender(&dialer, &o, async {
            peer.greet().await;
            let sync = peer.next().await;
            assert_eq!(sync.body, Body::ClipboardSync { text: "x".into() });
            peer.reply(Body::Ack {
                message_id: sync.message_id,
            });
            assert_eq!(peer.next().await.body, Body::Ping);
            assert!(o.is_empty());
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn keeps_entry_and_reconnects_on_timeout() {
        let (l1, mut p1) = pair();
        let (l2, mut p2) = pair();
        let dialer = Dialer::new(vec![Some(l1), Some(l2)]);
        let o = Outbox::new(4);
        o.push("x".into()).unwrap();
        with_sender(&dialer, &o, async {
            p1.greet().await;
            let first = p1.next().await; // never answered
            p2.greet().await;
            let second = p2.next().await;
            assert_eq!(first.message_id, second.message_id);
            p2.reply(Body::Ack {
                message_id: second.message_id,
            });
            assert_eq!(p2.next().await.body, Body::Ping);
            assert!(o.is_empty());
        })
        .await;
        assert_eq!(dialer.gaps_ms(), [5500]);
    }

    #[tokio::test(start_paused = true)]
    async fn removes_on_reject() {
        let (link, mut peer) = pair();
        let dialer = Dialer::new(vec![Some(link)]);
        let o = Outbox::new(4);
        o.push("x".into()).unwrap();
        with_sender(&dialer, &o, async {
            peer.greet().await;
            let sync = peer.next().await;
            peer.reply(Body::Reject {
                message_id: Some(sync.message_id),
                reason: Reason::TooLarge,
            });
            assert_eq!(peer.next().await.body, Body::Ping);
            assert!(o.is_empty());
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn backoff_delays_then_gives_up() {
        let dialer = Dialer::new(vec![]);
        let o = Outbox::new(4);
        let e = run_sender(|| dialer.dial(), &o, ID, &Config::default()).await;
        assert_eq!(e, TransportError::GaveUp);
        assert_eq!(dialer.count(), 8);
        assert_eq!(
            dialer.gaps_ms(),
            [500, 1000, 2000, 4000, 8000, 16000, 30000]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn flapping_peer_gives_up() {
        let links = (0..10)
            .map(|_| Some(scripted(vec![from(PEER, Body::Hello)])))
            .collect();
        let dialer = Dialer::new(links);
        let o = Outbox::new(4);
        o.push("x".into()).unwrap();
        let e = run_sender(|| dialer.dial(), &o, ID, &Config::default()).await;
        assert_eq!(e, TransportError::GaveUp);
        assert_eq!(dialer.count(), 8);
        assert_eq!(o.len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn good_reply_resets_failures() {
        let o = Outbox::new(4);
        o.push("x".into()).unwrap();
        let id = o.front().unwrap().0;
        let good = scripted(vec![
            from(PEER, Body::Hello),
            from(PEER, Body::Ack { message_id: id }),
        ]);
        let dialer = Dialer::new(vec![None, None, None, Some(good)]);
        let e = run_sender(|| dialer.dial(), &o, ID, &Config::default()).await;
        assert_eq!(e, TransportError::GaveUp);
        // After the ACK: 15 s idle, ping, closed, then the first delay again.
        assert_eq!(dialer.gaps_ms()[..4], [500, 1000, 2000, 15500]);
    }

    #[tokio::test(start_paused = true)]
    async fn untrusted_dial_stops_at_once() {
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let o = Outbox::new(4);
        o.push("x".into()).unwrap();
        let dial = || {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            async { Err::<MockLink, _>(TransportError::Untrusted) }
        };
        let e = run_sender(dial, &o, ID, &Config::default()).await;
        assert_eq!(e, TransportError::Untrusted);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(o.len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn untrusted_mid_session_stops_at_once() {
        let (link, peer) = pair();
        peer.reply(Body::Hello);
        // A revoke while the sync waits for its ACK.
        peer.to_link.send(Err(TransportError::Untrusted)).unwrap();
        let dialer = Dialer::new(vec![Some(link)]);
        let o = Outbox::new(4);
        o.push("x".into()).unwrap();
        let e = run_sender(|| dialer.dial(), &o, ID, &Config::default()).await;
        assert_eq!(e, TransportError::Untrusted);
        assert_eq!(dialer.count(), 1);
        assert_eq!(o.len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn self_connect_is_a_failure() {
        let dialer = Dialer::new(vec![Some(scripted(vec![from(ID, Body::Hello)]))]);
        let o = Outbox::new(4);
        run_sender(|| dialer.dial(), &o, ID, &Config::default()).await;
        assert_eq!(dialer.gaps_ms()[0], 500);
    }

    #[tokio::test(start_paused = true)]
    async fn heartbeat_pings_and_reconnects_without_pong() {
        let (link, mut peer) = pair();
        let dialer = Dialer::new(vec![Some(link)]);
        let o = Outbox::new(4);
        let start = Instant::now();
        with_sender(&dialer, &o, async {
            peer.greet().await;
            assert_eq!(peer.next().await.body, Body::Ping);
            assert_eq!(start.elapsed().as_millis(), 15000);
            sleep(Duration::from_secs(6)).await; // no pong
        })
        .await;
        assert_eq!(dialer.gaps_ms()[0], 20500);
    }

    #[tokio::test(start_paused = true)]
    async fn push_wakes_idle_sender() {
        let (link, mut peer) = pair();
        let dialer = Dialer::new(vec![Some(link)]);
        let o = Outbox::new(4);
        let start = Instant::now();
        with_sender(&dialer, &o, async {
            peer.greet().await;
            sleep(Duration::from_secs(1)).await;
            o.push("x".into()).unwrap();
            let sync = peer.next().await;
            assert!(matches!(sync.body, Body::ClipboardSync { .. }));
            assert!(start.elapsed() < Duration::from_secs(2));
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn late_ack_after_overflow_removes_nothing() {
        let (link, mut peer) = pair();
        let dialer = Dialer::new(vec![Some(link)]);
        let o = Outbox::new(1);
        o.push("a".into()).unwrap();
        with_sender(&dialer, &o, async {
            peer.greet().await;
            let a = peer.next().await;
            assert!(o.push("b".into()).unwrap()); // drops "a" while it is in flight
            peer.reply(Body::Ack {
                message_id: a.message_id,
            });
            let b = peer.next().await;
            assert_eq!(b.body, Body::ClipboardSync { text: "b".into() });
            assert_eq!(o.len(), 1);
        })
        .await;
    }

    async fn with_receiver(
        link: MockLink,
        delivered: mpsc::Sender<(Uuid, String)>,
        body: impl Future<Output = ()>,
    ) {
        let cfg = Config::default();
        tokio::select! {
            e = run_receiver(link, ID, &cfg, delivered) => panic!("receiver ended: {e}"),
            () = body => {}
        }
    }

    #[tokio::test(start_paused = true)]
    async fn receiver_delivers_message_id() {
        let (link, mut peer) = pair();
        let (tx, mut rx) = mpsc::channel(4);
        with_receiver(link, tx, async {
            peer.greet().await;
            let sync = from(PEER, Body::ClipboardSync { text: "x".into() });
            let id = sync.message_id;
            // The same envelope twice: the transport delivers both; `serve` dedupes.
            for _ in 0..2 {
                peer.send(sync.clone());
                assert_eq!(rx.recv().await.unwrap(), (id, "x".to_owned()));
                assert_eq!(peer.next().await.body, Body::Ack { message_id: id });
            }
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn receiver_acks_and_delivers() {
        let (link, mut peer) = pair();
        let (tx, mut rx) = mpsc::channel(4);
        with_receiver(link, tx, async {
            peer.greet().await;
            let sync = from(
                PEER,
                Body::ClipboardSync {
                    text: "สวัสดี".into(),
                },
            );
            let id = sync.message_id;
            peer.send(sync);
            assert_eq!(rx.recv().await.unwrap().1, "สวัสดี");
            assert_eq!(peer.next().await.body, Body::Ack { message_id: id });
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn receiver_answers_ping() {
        let (link, mut peer) = pair();
        let (tx, _rx) = mpsc::channel(4);
        with_receiver(link, tx, async {
            peer.greet().await;
            peer.reply(Body::Ping);
            assert_eq!(peer.next().await.body, Body::Pong);
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn receiver_acks_only_after_delivery() {
        let (link, mut peer) = pair();
        let (tx, mut rx) = mpsc::channel(1);
        tx.send((Uuid::nil(), "old".into())).await.unwrap();
        with_receiver(link, tx, async {
            peer.greet().await;
            peer.reply(Body::ClipboardSync { text: "new".into() });
            sleep(Duration::from_secs(1)).await;
            assert!(peer.from_link.try_recv().is_err()); // no ACK yet
            assert_eq!(rx.recv().await.unwrap().1, "old");
            assert!(matches!(peer.next().await.body, Body::Ack { .. }));
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn receiver_returns_on_close() {
        let link = scripted(vec![from(PEER, Body::Hello)]);
        let (tx, _rx) = mpsc::channel(4);
        let e = run_receiver(link, ID, &Config::default(), tx).await;
        assert_eq!(e, TransportError::Closed);
    }

    #[test]
    fn outbox_refuses_oversized_text() {
        let o = Outbox::new(2);
        let big = "a".repeat(crate::protocol::MAX_TEXT_BYTES + 1);
        assert_eq!(o.push(big), Err(TransportError::Rejected(Reason::TooLarge)));
        assert!(o.is_empty());
        let max = "a".repeat(crate::protocol::MAX_TEXT_BYTES);
        assert_eq!(o.push(max), Ok(false));
    }

    #[tokio::test(start_paused = true)]
    async fn ack_for_another_id_is_a_failure() {
        let (l1, mut p1) = pair();
        let (l2, mut p2) = pair();
        let dialer = Dialer::new(vec![Some(l1), Some(l2)]);
        let o = Outbox::new(4);
        o.push("x".into()).unwrap();
        with_sender(&dialer, &o, async {
            p1.greet().await;
            p1.next().await;
            p1.reply(Body::Ack {
                message_id: Uuid::new_v4(),
            });
            p2.greet().await;
        })
        .await;
        // Dropped at once and redialed after the first backoff, not resent.
        assert_eq!(dialer.gaps_ms(), [500]);
    }

    #[test]
    fn errors_show_fixed_labels() {
        assert_eq!(TransportError::Untrusted.to_string(), "untrusted peer");
        assert_eq!(
            TransportError::Rejected(Reason::TooLarge).to_string(),
            "rejected"
        );
    }
}
