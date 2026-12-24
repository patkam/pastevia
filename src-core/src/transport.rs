use std::collections::VecDeque;
use std::convert::Infallible;
use std::fmt;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use pastevia_rich::Doc;
use tokio::sync::{Notify, mpsc};
use tokio::time::{sleep, timeout};
use uuid::Uuid;

use crate::budget::{Charge, RICH_CHARGE, Slot, Space, empty};
use crate::files::ReceivedFile;
use crate::picture::{Mime, Picture};
use crate::protocol::{Body, Envelope, MAX_TEXT_BYTES, Members, Reason};

pub mod approval;
pub(crate) mod gate;
pub mod pairing;
mod peers;
pub mod relay;
pub mod room;
pub(crate) use pastevia_proto::tls;
mod ws;
pub use pastevia_proto::link::{Link, TransportError};
pub(crate) use peers::valid_name;
pub use peers::{Kind, Origin, Peer, Peers, PeersError};
pub use relay::{RelayControl, RelayLinks, Room, Visit, run_relay};
pub use tls::{Fingerprint, Identity, PinSet, Pins, Tls};
pub use ws::{
    Listener, PairingLink, PairingListener, WsLink, accept_stream, dial, dial_pairing, dial_stream,
};

pub const TRANSFER_LIMIT: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    pub connect_timeout: Duration,
    pub accept_timeout: Duration,
    pub relay_timeout: Duration,
    pub reply_timeout: Duration,
    pub heartbeat: Duration,
    pub chunk_pause: Duration,
    pub backoff: Backoff,
    pub queue_cap: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(5),
            accept_timeout: Duration::from_secs(2),
            relay_timeout: Duration::from_secs(10),
            reply_timeout: Duration::from_secs(5),
            heartbeat: Duration::from_secs(15),
            chunk_pause: Duration::ZERO,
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
    pub fn capped(&self, failures: u32) -> Duration {
        self.delay(failures).unwrap_or(self.cap)
    }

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

async fn send_within<L: Link>(
    link: &mut L,
    t: Duration,
    e: &Envelope,
) -> Result<(), TransportError> {
    timeout(t, link.send(e))
        .await
        .map_err(|_| TransportError::Timeout)?
}

pub async fn greet<L: Link>(
    link: &mut L,
    own_id: &str,
    seq: &mut u64,
    t: Duration,
) -> Result<(), TransportError> {
    send_within(link, t, &next(own_id, seq, Uuid::new_v4(), Body::Hello)).await?;
    let e = recv_within(link, t).await?;
    if e.body != Body::Hello || e.origin_device_id == own_id {
        return Err(TransportError::Unexpected);
    }
    Ok(())
}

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
        if let Err(e @ (TransportError::Untrusted | TransportError::Refused)) =
            session(dialed, outbox, own_id, cfg, &mut failures).await
        {
            return e;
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

pub enum Delivery {
    Members(Members),
    Text {
        id: Uuid,
        text: String,
    },
    Image {
        id: Uuid,
        picture: Picture,
        charge: Charge,
    },
    Rich {
        id: Uuid,
        doc: Doc,
        charge: Charge,
    },
    File {
        id: Uuid,
        file: ReceivedFile,
        charge: Charge,
    },
}

impl fmt::Debug for Delivery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Delivery::Members(m) => f.debug_tuple("Members").field(&m.known.len()).finish(),
            Delivery::Text { id, text } => f
                .debug_struct("Text")
                .field("id", id)
                .field("len", &text.len())
                .finish(),
            Delivery::Image { id, picture, .. } => f
                .debug_struct("Image")
                .field("id", id)
                .field("picture", picture)
                .finish(),
            Delivery::Rich { id, doc, .. } => f
                .debug_struct("Rich")
                .field("id", id)
                .field("doc", doc)
                .finish(),
            Delivery::File { id, file, .. } => f
                .debug_struct("File")
                .field("id", id)
                .field("file", file)
                .finish(),
        }
    }
}

#[cfg(test)]
impl Delivery {
    pub(crate) fn text(&self) -> &str {
        match self {
            Delivery::Text { text, .. } => text,
            _ => panic!("not text"),
        }
    }
}

struct Chunk {
    transfer_id: Uuid,
    index: u32,
    count: u32,
    mime: Mime,
    size: u64,
    data: Vec<u8>,
}

struct Assembly {
    transfer_id: Uuid,
    count: u32,
    mime: Mime,
    size: u64,
    next: u32,
    until: tokio::time::Instant,
    held: Option<Slot>,
}

enum Step {
    More,
    Duplicate,
    Done(Delivery),
}

fn buffer(size: u64) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    buf.try_reserve_exact(usize::try_from(size).ok()?).ok()?;
    Some(buf)
}

fn assemble(
    open: &mut Option<Assembly>,
    c: Chunk,
    reserve: &impl Fn(Uuid, Mime, u64) -> Space,
) -> Result<Step, (Uuid, Reason)> {
    let a = match open {
        Some(a) => a,
        None if c.index == 0 => {
            let full = (c.transfer_id, Reason::TooLarge);
            let need = match c.mime {
                Mime::Rich => RICH_CHARGE,
                Mime::Png | Mime::Jpeg | Mime::File => c.size,
            };
            let held = match reserve(c.transfer_id, c.mime, need) {
                Space::Charged(charge) => {
                    Some(charge.hold(c.transfer_id, buffer(c.size).ok_or(full)?))
                }
                Space::Duplicate => None,
                Space::Full => return Err(full),
                Space::Unsupported => return Err((c.transfer_id, Reason::UnsupportedMime)),
            };
            open.insert(Assembly {
                transfer_id: c.transfer_id,
                count: c.count,
                mime: c.mime,
                size: c.size,
                next: 0,
                until: tokio::time::Instant::now() + TRANSFER_LIMIT,
                held,
            })
        }
        None => return Err((c.transfer_id, Reason::Malformed)),
    };
    let same = (c.transfer_id, c.count, c.mime, c.size) == (a.transfer_id, a.count, a.mime, a.size);
    if !same || c.index != a.next {
        return Err((a.transfer_id, Reason::Malformed));
    }
    if let Some(slot) = &a.held {
        let mut slot = slot.lock().unwrap_or_else(PoisonError::into_inner);
        let (buf, _) = slot.as_mut().ok_or((a.transfer_id, Reason::Malformed))?;
        buf.extend_from_slice(&c.data);
    }
    a.next += 1;
    if a.next < a.count {
        return Ok(Step::More);
    }
    let id = c.transfer_id;
    let Some(slot) = open.take().and_then(|a| a.held) else {
        return Ok(Step::Duplicate);
    };
    let (buf, charge) = empty(&slot).ok_or((id, Reason::Malformed))?;
    let delivery = match c.mime {
        Mime::Rich => pastevia_rich::parse(&buf)
            .map(|doc| Delivery::Rich { id, doc, charge })
            .map_err(|_| Reason::Malformed),
        Mime::File => ReceivedFile::unpack(buf).map(|file| Delivery::File { id, file, charge }),
        Mime::Png | Mime::Jpeg => {
            Picture::check(c.mime.as_str(), buf).map(|picture| Delivery::Image {
                id,
                picture,
                charge,
            })
        }
    };
    delivery.map(Step::Done).map_err(|reason| (id, reason))
}

pub async fn run_receiver<L: Link>(
    mut link: L,
    own_id: &str,
    cfg: &Config,
    reserve: impl Fn(Uuid, Mime, u64) -> Space,
    delivered: mpsc::Sender<Delivery>,
) -> TransportError {
    match receive(&mut link, own_id, cfg, &reserve, &delivered).await {
        Err(e @ TransportError::Rejected(_)) => {
            drain(&mut link, cfg.reply_timeout).await;
            e
        }
        Err(e) => e,
        Ok(never) => match never {},
    }
}

async fn drain<L: Link>(link: &mut L, within: Duration) {
    let _ = timeout(within, async {
        while !matches!(
            link.recv().await,
            Err(TransportError::Closed | TransportError::Io)
        ) {}
    })
    .await;
}

fn left(open: Option<&Assembly>, most: Duration) -> Result<Duration, TransportError> {
    let Some(a) = open else {
        return Ok(most);
    };
    let left = a
        .until
        .saturating_duration_since(tokio::time::Instant::now());
    if left.is_zero() {
        return Err(TransportError::Timeout);
    }
    Ok(left.min(most))
}

async fn receive<L: Link>(
    link: &mut L,
    own_id: &str,
    cfg: &Config,
    reserve: &impl Fn(Uuid, Mime, u64) -> Space,
    delivered: &mpsc::Sender<Delivery>,
) -> Result<Infallible, TransportError> {
    let mut seq = 0;
    let mut open = None;
    greet(link, own_id, &mut seq, cfg.reply_timeout).await?;
    loop {
        let wait = left(open.as_ref(), cfg.heartbeat + cfg.reply_timeout)?;
        let e = recv_within(link, wait).await?;
        let reply = match e.body {
            Body::Ping => Body::Pong,
            Body::Members(msg) => {
                delivered
                    .send(Delivery::Members(msg))
                    .await
                    .map_err(|_| TransportError::Closed)?;
                Body::Ack {
                    message_id: e.message_id,
                }
            }
            Body::ClipboardSync { text } => {
                delivered
                    .send(Delivery::Text {
                        id: e.message_id,
                        text,
                    })
                    .await
                    .map_err(|_| TransportError::Closed)?;
                Body::Ack {
                    message_id: e.message_id,
                }
            }
            Body::ClipboardChunk {
                transfer_id,
                index,
                count,
                mime,
                size,
                data,
            } => {
                let chunk = Chunk {
                    transfer_id,
                    index,
                    count,
                    mime,
                    size,
                    data,
                };
                match assemble(&mut open, chunk, reserve) {
                    Ok(Step::More) => continue,
                    Ok(Step::Duplicate) => Body::Ack {
                        message_id: transfer_id,
                    },
                    Ok(Step::Done(delivery)) => {
                        delivered
                            .send(delivery)
                            .await
                            .map_err(|_| TransportError::Closed)?;
                        Body::Ack {
                            message_id: transfer_id,
                        }
                    }
                    Err((id, reason)) => {
                        let body = Body::Reject {
                            message_id: Some(id),
                            reason,
                        };
                        let within = left(open.as_ref(), cfg.reply_timeout)?;
                        let reject = next(own_id, &mut seq, Uuid::new_v4(), body);
                        send_within(link, within, &reject).await?;
                        return Err(TransportError::Rejected(reason));
                    }
                }
            }
            _ => continue,
        };
        let within = left(open.as_ref(), cfg.reply_timeout)?;
        let reply = next(own_id, &mut seq, Uuid::new_v4(), reply);
        send_within(link, within, &reply).await?;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::budget::{Budget, PEER_BYTES, fresh, space};
    use std::sync::Arc;

    #[test]
    fn capped_backoff_never_gives_up() {
        let b = Config::default().backoff;
        assert_eq!(b.capped(1), b.base);
        assert_eq!(b.capped(3), b.base * 4);
        assert_eq!(b.capped(b.max_attempts), b.cap);
        assert_eq!(b.capped(100), b.cap);
    }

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
        assert!(o.push("c".into()).unwrap());
        assert!(!o.remove(a));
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

    fn scripted(inbound: Vec<Envelope>) -> MockLink {
        let (link, peer) = pair();
        for e in inbound {
            peer.send(e);
        }
        link
    }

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
            let first = p1.next().await;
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
            sleep(Duration::from_secs(6)).await;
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
            assert!(o.push("b".into()).unwrap());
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
        delivered: mpsc::Sender<Delivery>,
        body: impl Future<Output = ()>,
    ) {
        let cfg = Config::default();
        tokio::select! {
            e = run_receiver(link, ID, &cfg, space, delivered) => panic!("receiver ended: {e}"),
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
            for _ in 0..2 {
                peer.send(sync.clone());
                let got = rx.recv().await.unwrap();
                assert_eq!(got.text(), "x");
                assert!(matches!(got, Delivery::Text { id: i, .. } if i == id));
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
            assert_eq!(rx.recv().await.unwrap().text(), "สวัสดี");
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
        tx.send(Delivery::Text {
            id: Uuid::nil(),
            text: "old".into(),
        })
        .await
        .unwrap();
        with_receiver(link, tx, async {
            peer.greet().await;
            peer.reply(Body::ClipboardSync { text: "new".into() });
            sleep(Duration::from_secs(1)).await;
            assert!(peer.from_link.try_recv().is_err());
            assert_eq!(rx.recv().await.unwrap().text(), "old");
            assert!(matches!(peer.next().await.body, Body::Ack { .. }));
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn receiver_returns_on_close() {
        let link = scripted(vec![from(PEER, Body::Hello)]);
        let (tx, _rx) = mpsc::channel(4);
        let e = run_receiver(link, ID, &Config::default(), space, tx).await;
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

    use crate::picture::{Mime, Picture};
    use crate::protocol::chunks;

    fn noisy_png(w: u32, h: u32) -> Picture {
        let mut seed = 0x1234_5678u32;
        let px: Vec<u8> = (0..w * h * 4)
            .map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (seed >> 16) as u8
            })
            .collect();
        Picture::from_rgba(w, h, &px).unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn assembles_multi_chunk_picture() {
        let (link, mut peer) = pair();
        let (tx, mut rx) = mpsc::channel(4);
        let pic = noisy_png(200, 200);
        let t = Uuid::new_v4();
        let list = chunks(PEER, 1, t, Mime::Png, &pic.bytes);
        assert!(list.len() >= 3);
        with_receiver(link, tx, async {
            peer.greet().await;
            for e in &list[..list.len() - 1] {
                peer.send(e.clone());
            }
            sleep(Duration::from_secs(1)).await;
            assert!(peer.from_link.try_recv().is_err());
            assert!(rx.try_recv().is_err());
            peer.send(list.last().unwrap().clone());
            let Some(Delivery::Image { id, picture, .. }) = rx.recv().await else {
                panic!("no image");
            };
            assert_eq!((id, &picture), (t, &pic));
            assert_eq!(peer.next().await.body, Body::Ack { message_id: t });
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn single_chunk_picture() {
        let (link, mut peer) = pair();
        let (tx, mut rx) = mpsc::channel(4);
        let pic = noisy_png(2, 2);
        let t = Uuid::new_v4();
        with_receiver(link, tx, async {
            peer.greet().await;
            peer.send(chunks(PEER, 1, t, Mime::Png, &pic.bytes).remove(0));
            assert!(matches!(rx.recv().await.unwrap(), Delivery::Image { id, .. } if id == t));
            assert_eq!(peer.next().await.body, Body::Ack { message_id: t });
            peer.reply(Body::ClipboardSync {
                text: "after".into(),
            });
            assert_eq!(rx.recv().await.unwrap().text(), "after");
        })
        .await;
    }

    async fn refused(frames: Vec<Envelope>) -> (TransportError, Vec<Body>, bool) {
        let (link, mut peer) = pair();
        let (tx, mut rx) = mpsc::channel(4);
        peer.reply(Body::Hello);
        for e in frames {
            peer.send(e);
        }
        let e = run_receiver(link, ID, &Config::default(), space, tx).await;
        let mut replies = Vec::new();
        while let Ok(r) = peer.from_link.try_recv() {
            replies.push(r.body);
        }
        (e, replies, rx.try_recv().is_ok())
    }

    fn reject(id: Uuid, reason: Reason) -> Body {
        Body::Reject {
            message_id: Some(id),
            reason,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn out_of_order_chunk_rejects_and_closes() {
        let t = Uuid::new_v4();
        let list = chunks(PEER, 1, t, Mime::Png, &noisy_png(200, 200).bytes);
        let (e, replies, got) = refused(vec![list[0].clone(), list[2].clone()]).await;
        assert_eq!(e, TransportError::Rejected(Reason::Malformed));
        assert_eq!(replies, [Body::Hello, reject(t, Reason::Malformed)]);
        assert!(!got);
    }

    #[tokio::test(start_paused = true)]
    async fn changed_transfer_id_rejects() {
        let pic = noisy_png(200, 200);
        let t = Uuid::new_v4();
        let a = chunks(PEER, 1, t, Mime::Png, &pic.bytes);
        let b = chunks(PEER, 1, Uuid::new_v4(), Mime::Png, &pic.bytes);
        let (e, replies, got) = refused(vec![a[0].clone(), b[1].clone()]).await;
        assert_eq!(e, TransportError::Rejected(Reason::Malformed));
        assert_eq!(replies, [Body::Hello, reject(t, Reason::Malformed)]);
        assert!(!got);
    }

    #[tokio::test(start_paused = true)]
    async fn second_index_zero_rejects() {
        let t = Uuid::new_v4();
        let list = chunks(PEER, 1, t, Mime::Png, &noisy_png(200, 200).bytes);
        let (e, replies, _) = refused(vec![list[0].clone(), list[0].clone()]).await;
        assert_eq!(e, TransportError::Rejected(Reason::Malformed));
        assert_eq!(replies, [Body::Hello, reject(t, Reason::Malformed)]);
    }

    #[tokio::test(start_paused = true)]
    async fn chunk_without_start_rejects() {
        let t = Uuid::new_v4();
        let list = chunks(PEER, 1, t, Mime::Png, &noisy_png(200, 200).bytes);
        let (e, replies, _) = refused(vec![list[1].clone()]).await;
        assert_eq!(e, TransportError::Rejected(Reason::Malformed));
        assert_eq!(replies, [Body::Hello, reject(t, Reason::Malformed)]);
    }

    #[tokio::test(start_paused = true)]
    async fn changed_mime_or_size_rejects() {
        let t = Uuid::new_v4();
        let list = chunks(PEER, 1, t, Mime::Png, &noisy_png(200, 200).bytes);
        let mut second = list[1].clone();
        if let Body::ClipboardChunk { mime, .. } = &mut second.body {
            *mime = Mime::Jpeg;
        }
        let (e, _, _) = refused(vec![list[0].clone(), second]).await;
        assert_eq!(e, TransportError::Rejected(Reason::Malformed));
    }

    #[tokio::test(start_paused = true)]
    async fn invalid_assembled_image_rejects() {
        let fake = Picture {
            mime: Mime::Png,
            bytes: vec![7; 100_000],
            width: 1,
            height: 1,
        };
        let t = Uuid::new_v4();
        let (e, replies, got) = refused(chunks(PEER, 1, t, Mime::Png, &fake.bytes)).await;
        assert_eq!(e, TransportError::Rejected(Reason::UnsupportedMime));
        assert_eq!(replies, [Body::Hello, reject(t, Reason::UnsupportedMime)]);
        assert!(!got);
    }

    #[tokio::test(start_paused = true)]
    async fn stalled_transfer_times_out() {
        let (link, peer) = pair();
        let (tx, mut rx) = mpsc::channel(4);
        peer.reply(Body::Hello);
        peer.send(
            chunks(
                PEER,
                1,
                Uuid::new_v4(),
                Mime::Png,
                &noisy_png(200, 200).bytes,
            )
            .remove(0),
        );
        let e = run_receiver(link, ID, &Config::default(), space, tx).await;
        assert_eq!(e, TransportError::Timeout);
        assert!(rx.try_recv().is_err());
        drop(peer);
    }

    #[tokio::test(start_paused = true)]
    async fn pings_do_not_keep_a_transfer_open() {
        let (link, peer) = pair();
        let (tx, _rx) = mpsc::channel(4);
        peer.reply(Body::Hello);
        peer.send(
            chunks(
                PEER,
                1,
                Uuid::new_v4(),
                Mime::Png,
                &noisy_png(200, 200).bytes,
            )
            .remove(0),
        );
        let pinger = tokio::spawn(async move {
            for _ in 0..30 {
                sleep(Duration::from_secs(10)).await;
                peer.reply(Body::Ping);
            }
            peer
        });
        let start = tokio::time::Instant::now();
        let e = run_receiver(link, ID, &Config::default(), space, tx).await;
        assert_eq!(e, TransportError::Timeout);
        assert!(start.elapsed() <= TRANSFER_LIMIT + Duration::from_secs(1));
        pinger.abort();
    }

    #[test]
    fn buffer_is_reserved_once_at_declared_size() {
        let declared = crate::picture::MAX_IMAGE_BYTES as u64;
        let mut open = None;
        let first = Chunk {
            transfer_id: Uuid::nil(),
            index: 0,
            count: declared.div_ceil(crate::protocol::CHUNK_BYTES as u64) as u32,
            mime: Mime::Png,
            size: declared,
            data: vec![0; crate::protocol::CHUNK_BYTES],
        };
        assert!(matches!(assemble(&mut open, first, &space), Ok(Step::More)));
        let a = open.unwrap();
        let (buf, charge) = empty(&a.held.unwrap()).unwrap();
        assert_eq!(buf.capacity() as u64, declared);
        assert_eq!(charge.size(), declared);
    }

    #[tokio::test(start_paused = true)]
    async fn refused_reservation_rejects_before_storing() {
        let (link, mut peer) = pair();
        let (tx, mut rx) = mpsc::channel(4);
        let t = Uuid::new_v4();
        peer.reply(Body::Hello);
        peer.send(chunks(PEER, 1, t, Mime::Png, &noisy_png(200, 200).bytes).remove(0));
        let e = run_receiver(link, ID, &Config::default(), |_, _, _| Space::Full, tx).await;
        assert_eq!(e, TransportError::Rejected(Reason::TooLarge));
        assert_eq!(peer.next().await.body, Body::Hello);
        assert_eq!(peer.next().await.body, reject(t, Reason::TooLarge));
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn failed_transfer_returns_its_charge() {
        let budget = Arc::new(Budget::default());
        let fp = Fingerprint([1; 32]);
        let (link, peer) = pair();
        let (tx, _rx) = mpsc::channel(4);
        let list = chunks(
            PEER,
            1,
            Uuid::new_v4(),
            Mime::Png,
            &noisy_png(200, 200).bytes,
        );
        peer.reply(Body::Hello);
        peer.send(list[0].clone());
        peer.send(list[2].clone());
        let taken = std::sync::atomic::AtomicU64::new(0);
        let reserve = |_, _, n| {
            taken.fetch_add(n, std::sync::atomic::Ordering::SeqCst);
            budget.charge(fp, n).into()
        };
        let e = run_receiver(link, ID, &Config::default(), reserve, tx).await;
        assert_eq!(e, TransportError::Rejected(Reason::Malformed));
        assert!(taken.into_inner() > 0);
        assert!(budget.charge(fp, PEER_BYTES).is_some());
    }

    struct SlowLink {
        inner: MockLink,
        delay: Duration,
        greeted: bool,
    }

    impl Link for SlowLink {
        async fn send(&mut self, e: &Envelope) -> Result<(), TransportError> {
            if std::mem::replace(&mut self.greeted, true) {
                sleep(self.delay).await;
            }
            self.inner.send(e).await
        }
        async fn recv(&mut self) -> Result<Envelope, TransportError> {
            self.inner.recv().await
        }
    }

    async fn slow_reader(delay: Duration, frames: Vec<Envelope>) -> (Duration, Arc<Budget>) {
        let (inner, peer) = pair();
        peer.reply(Body::Hello);
        for e in frames {
            peer.send(e);
        }
        let link = SlowLink {
            inner,
            delay,
            greeted: false,
        };
        let (tx, _rx) = mpsc::channel(4);
        let budget = Arc::new(Budget::default());
        let reserve = |_, _, n| budget.charge(Fingerprint([1; 32]), n).into();
        let start = Instant::now();
        let cfg = Config::default();
        let ended = timeout(
            TRANSFER_LIMIT * 5,
            run_receiver(link, ID, &cfg, reserve, tx),
        );
        let e = ended.await.expect("receiver never ended");
        assert_eq!(e, TransportError::Timeout);
        (start.elapsed(), budget)
    }

    fn first_chunk() -> Envelope {
        chunks(
            PEER,
            1,
            Uuid::new_v4(),
            Mime::Png,
            &noisy_png(200, 200).bytes,
        )
        .remove(0)
    }

    const NEVER: Duration = Duration::from_secs(1_000_000);

    #[tokio::test(start_paused = true)]
    async fn peer_that_never_reads_is_dropped_by_the_deadline() {
        let (took, budget) = slow_reader(NEVER, vec![first_chunk(), from(PEER, Body::Ping)]).await;
        assert!(took <= TRANSFER_LIMIT);
        assert!(budget.charge(Fingerprint([1; 32]), PEER_BYTES).is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn busy_peer_cannot_outlast_the_deadline() {
        let mut frames = vec![first_chunk()];
        frames.extend((0..200).map(|_| from(PEER, Body::Ping)));
        let (took, budget) = slow_reader(Duration::from_secs(1), frames).await;
        assert!(took <= TRANSFER_LIMIT + Duration::from_secs(1), "{took:?}");
        assert!(took >= TRANSFER_LIMIT - Duration::from_secs(1), "{took:?}");
        assert!(budget.charge(Fingerprint([1; 32]), PEER_BYTES).is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn idle_peer_that_never_reads_is_dropped() {
        let (took, _) = slow_reader(NEVER, vec![from(PEER, Body::Ping)]).await;
        assert!(took <= Config::default().reply_timeout + Duration::from_secs(1));
    }

    #[test]
    fn delivery_debug_hides_content() {
        let d = Delivery::Text {
            id: Uuid::nil(),
            text: "secret-123".into(),
        };
        assert!(!format!("{d:?}").contains("secret-123"));
        let i = Delivery::Image {
            id: Uuid::nil(),
            picture: noisy_png(1, 1),
            charge: fresh(1).unwrap(),
        };
        assert!(format!("{i:?}").contains("Picture"));
    }

    const RICH: &[u8] = br#"{"v":1,"blocks":[{"kind":"p","runs":[{"text":"a","b":true}]}]}"#;

    #[tokio::test(start_paused = true)]
    async fn rich_transfer_is_delivered_and_acked() {
        let (link, mut peer) = pair();
        let (tx, mut rx) = mpsc::channel(4);
        let mut bytes = RICH.to_vec();
        bytes.resize(crate::protocol::CHUNK_BYTES + 1, b' ');
        let t = Uuid::new_v4();
        with_receiver(link, tx, async {
            peer.greet().await;
            for e in chunks(PEER, 1, t, Mime::Rich, &bytes) {
                peer.send(e);
            }
            let Some(d @ Delivery::Rich { .. }) = rx.recv().await else {
                panic!("no rich text");
            };
            assert!(!format!("{d:?}").contains("\"a\""));
            let Delivery::Rich { id, doc, .. } = d else {
                unreachable!();
            };
            assert_eq!(id, t);
            assert_eq!(doc.html().as_deref(), Some("<p><b>a</b></p>"));
            assert_eq!(peer.next().await.body, Body::Ack { message_id: t });
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn bad_rich_transfer_is_malformed_and_returns_its_charge() {
        let (link, mut peer) = pair();
        let (tx, mut rx) = mpsc::channel(4);
        let budget = Arc::new(Budget::default());
        let from = Fingerprint([1; 32]);
        let t = Uuid::new_v4();
        peer.reply(Body::Hello);
        peer.send(chunks(PEER, 1, t, Mime::Rich, b"<b>html</b>").remove(0));
        let store = Arc::clone(&budget);
        let reserve = move |_, _, size| store.charge(from, size).into();
        let e = run_receiver(link, ID, &Config::default(), reserve, tx).await;
        assert_eq!(e, TransportError::Rejected(Reason::Malformed));
        assert_eq!(peer.next().await.body, Body::Hello);
        assert_eq!(peer.next().await.body, reject(t, Reason::Malformed));
        assert!(rx.try_recv().is_err());
        assert_eq!(budget.short(from, PEER_BYTES), 0);
    }

    #[test]
    fn rich_transfer_charges_3_mib() {
        let first = Chunk {
            transfer_id: Uuid::nil(),
            index: 0,
            count: 1,
            mime: Mime::Rich,
            size: RICH.len() as u64,
            data: RICH.to_vec(),
        };
        let Ok(Step::Done(Delivery::Rich { charge, .. })) = assemble(&mut None, first, &space)
        else {
            panic!("not delivered");
        };
        assert_eq!(charge.size(), 3 * 1024 * 1024);
    }

    #[test]
    fn file_buffer_is_exactly_the_transfer() {
        let bytes = crate::files::pack("a.bin", &[7; 60_000]);
        let id = Uuid::new_v4();
        let mut open = None;
        let mut done = None;
        for (index, data) in bytes.chunks(crate::protocol::CHUNK_BYTES).enumerate() {
            let chunk = Chunk {
                transfer_id: id,
                index: index as u32,
                count: 2,
                mime: Mime::File,
                size: bytes.len() as u64,
                data: data.to_vec(),
            };
            let step = assemble(&mut open, chunk, &space);
            if let Some(a) = &open {
                let slot = a.held.as_ref().unwrap().lock().unwrap();
                let (buf, charge) = slot.as_ref().unwrap();
                assert_eq!(buf.capacity(), bytes.len());
                assert_eq!(charge.size(), bytes.len() as u64);
            }
            done = step.ok();
        }
        let Some(Step::Done(Delivery::File { file, .. })) = done else {
            panic!("not delivered");
        };
        assert_eq!(file.name, "a.bin");
        assert_eq!(file.content(), [7; 60_000]);
    }

    #[tokio::test(start_paused = true)]
    async fn file_cut_off_midway_leaves_nothing() {
        let budget = Arc::new(Budget::default());
        let fp = Fingerprint([1; 32]);
        let (link, peer) = pair();
        let (tx, mut rx) = mpsc::channel(4);
        let bytes = crate::files::pack("a.bin", &[7; 200_000]);
        let list = chunks(PEER, 1, Uuid::new_v4(), Mime::File, &bytes);
        peer.reply(Body::Hello);
        for chunk in &list[..list.len() - 1] {
            peer.send(chunk.clone());
        }
        drop(peer);
        let taken = std::sync::atomic::AtomicU64::new(0);
        let reserve = |_, _, n| {
            taken.fetch_add(n, std::sync::atomic::Ordering::SeqCst);
            budget.charge(fp, n).into()
        };
        run_receiver(link, ID, &Config::default(), reserve, tx).await;
        assert_eq!(taken.into_inner(), bytes.len() as u64);
        assert!(rx.try_recv().is_err());
        assert!(budget.charge(fp, PEER_BYTES).is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn unsupported_file_is_refused() {
        let (link, mut peer) = pair();
        let (tx, mut rx) = mpsc::channel(4);
        let t = Uuid::new_v4();
        peer.reply(Body::Hello);
        peer.send(chunks(PEER, 1, t, Mime::File, b"\x01ab").remove(0));
        let none = |_, _, _| Space::Unsupported;
        let e = run_receiver(link, ID, &Config::default(), none, tx).await;
        assert_eq!(e, TransportError::Rejected(Reason::UnsupportedMime));
        assert_eq!(peer.next().await.body, Body::Hello);
        assert_eq!(peer.next().await.body, reject(t, Reason::UnsupportedMime));
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn bad_file_header_is_malformed() {
        let t = Uuid::new_v4();
        let (e, replies, got) = refused(chunks(PEER, 1, t, Mime::File, b"\x09ab")).await;
        assert_eq!(e, TransportError::Rejected(Reason::Malformed));
        assert_eq!(replies, [Body::Hello, reject(t, Reason::Malformed)]);
        assert!(!got);
    }
}
