use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::time::timeout;
use uuid::Uuid;

use crate::autosync::AutoSync;
use crate::history::{History, HistoryError};
use crate::protocol::{Body, Envelope, MAX_TEXT_BYTES, Reason};
use crate::transport::{
    Config, Fingerprint, Link, Listener, Peers, Tls, TransportError, dial, greet, run_receiver,
};
use tokio::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SendError {
    pub sent: bool,
    pub error: TransportError,
}

pub async fn send_once<L: Link>(
    link: &mut L,
    own_id: &str,
    text: String,
    cfg: &Config,
) -> Result<(), SendError> {
    let before = |error| SendError { sent: false, error };
    let after = |error| SendError { sent: true, error };
    if text.len() > MAX_TEXT_BYTES {
        return Err(before(TransportError::Rejected(Reason::TooLarge)));
    }
    let mut seq = 0;
    greet(link, own_id, &mut seq, cfg.reply_timeout)
        .await
        .map_err(before)?;
    let id = Uuid::new_v4();
    let sync = Envelope {
        message_id: id,
        origin_device_id: own_id.to_owned(),
        sequence: seq,
        body: Body::ClipboardSync { text },
    };
    link.send(&sync).await.map_err(before)?;
    let reply = timeout(cfg.reply_timeout, link.recv())
        .await
        .map_err(|_| after(TransportError::Timeout))?
        .map_err(after)?;
    match reply.body {
        Body::Ack { message_id } if message_id == id => Ok(()),
        Body::Reject {
            message_id: Some(message_id),
            reason,
        } if message_id == id => Err(after(TransportError::Rejected(reason))),
        _ => Err(after(TransportError::Unexpected)),
    }
}

pub fn label(e: SendError) -> &'static str {
    use TransportError::{Closed, Io, Rejected, Timeout, Untrusted};
    match (e.sent, e.error) {
        (_, Untrusted) => "device not trusted",
        (_, Rejected(Reason::TooLarge)) => "text exceeds 64 KiB",
        (false, Io | Timeout | Closed) => "device offline",
        (true, Io | Timeout | Closed) => "no reply from device",
        _ => "send failed",
    }
}

pub const INBOX_CAP: usize = crate::history::HISTORY_CAP;
pub const FAV_CAP: usize = 50;
pub const NO_ITEM: &str = "item not found";
pub const FAV_FULL: &str = "favorite limit";
pub const HISTORY_FAILED: &str = "history unavailable";

#[derive(Clone, PartialEq, Eq, serde::Serialize)]
pub struct Incoming {
    pub id: u64,
    pub from: String,
    pub text: String,
    pub fav: bool,
    #[serde(skip)]
    pub row: Option<i64>,
}

impl std::fmt::Debug for Incoming {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Incoming")
            .field("id", &self.id)
            .field("len", &self.text.len())
            .field("fav", &self.fav)
            .finish()
    }
}

pub struct Inbox {
    cap: usize,
    inner: Mutex<(u64, VecDeque<Incoming>)>,
    history: Mutex<(Option<History>, bool)>,
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn write_row(
    stored: &(Option<History>, bool),
    row: Option<i64>,
    write: impl FnOnce(&History, i64) -> Result<(), HistoryError>,
) -> Result<(), &'static str> {
    match (stored, row) {
        ((Some(h), true), Some(row)) => write(h, row).map_err(|_| HISTORY_FAILED),
        _ => Ok(()),
    }
}

impl Inbox {
    pub fn new(cap: usize) -> Self {
        Self {
            cap,
            inner: Mutex::new((0, VecDeque::new())),
            history: Mutex::new((None, false)),
        }
    }

    fn stored(&self) -> MutexGuard<'_, (Option<History>, bool)> {
        self.history.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn push(&self, from: String, text: String) {
        let row = match &*self.stored() {
            (Some(h), true) => h.push(&from, &text, unix_now()).ok(),
            _ => None,
        };
        self.remember(from, text, row, false);
    }

    fn remember(&self, from: String, text: String, row: Option<i64>, fav: bool) {
        let mut guard = self.items();
        let (next, q) = &mut *guard;
        *next += 1;
        while q.iter().filter(|i| !i.fav).count() >= self.cap
            && let Some(oldest) = q.iter().rposition(|i| !i.fav)
        {
            q.remove(oldest);
        }
        q.push_front(Incoming {
            id: *next,
            from,
            text,
            fav,
            row,
        });
    }

    fn items(&self) -> MutexGuard<'_, (u64, VecDeque<Incoming>)> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn remove(&self, id: u64) -> Result<(), &'static str> {
        let stored = self.stored();
        let mut guard = self.items();
        let q = &mut guard.1;
        let at = q.iter().position(|i| i.id == id).ok_or(NO_ITEM)?;
        write_row(&stored, q[at].row, History::delete)?;
        q.remove(at);
        Ok(())
    }

    pub fn favorite(&self, id: u64, on: bool) -> Result<(), &'static str> {
        let stored = self.stored();
        let mut guard = self.items();
        let q = &mut guard.1;
        let at = q.iter().position(|i| i.id == id).ok_or(NO_ITEM)?;
        if on && !q[at].fav && q.iter().filter(|i| i.fav).count() >= FAV_CAP {
            return Err(FAV_FULL);
        }
        write_row(&stored, q[at].row, |h, row| h.set_fav(row, on))?;
        q[at].fav = on;
        Ok(())
    }

    pub fn attach(&self, history: History, on: bool) {
        if on {
            for row in history
                .load(unix_now())
                .unwrap_or_default()
                .into_iter()
                .rev()
            {
                self.remember(row.from, row.text, Some(row.id), row.fav);
            }
        } else {
            let _ = history.clear();
        }
        *self.stored() = (Some(history), on);
    }

    pub fn set_history(&self, on: bool) -> Result<(), HistoryError> {
        let mut stored = self.stored();
        stored.1 = on;
        match &stored.0 {
            Some(h) if !on => h.clear(),
            None if on => Err(HistoryError),
            _ => Ok(()),
        }
    }

    pub fn set_history_days(&self, days: u8) -> Result<(), HistoryError> {
        self.stored()
            .0
            .as_mut()
            .map_or(Err(HistoryError), |h| h.set_days(days, unix_now()))
    }

    pub fn history_on(&self) -> bool {
        let stored = self.stored();
        stored.0.is_some() && stored.1
    }

    pub fn clear(&self) -> Result<(), HistoryError> {
        self.items().1.clear();
        self.stored().0.as_ref().map_or(Ok(()), History::clear)
    }

    pub fn list(&self) -> Vec<Incoming> {
        self.items().1.iter().cloned().collect()
    }
}

pub const SEEN_CAP: usize = 64;

pub struct Seen {
    cap: usize,
    ids: VecDeque<Uuid>,
}

impl Seen {
    pub fn new(cap: usize) -> Self {
        Self {
            cap,
            ids: VecDeque::new(),
        }
    }

    pub fn insert(&mut self, id: Uuid) -> bool {
        if self.ids.contains(&id) {
            return false;
        }
        if self.ids.len() >= self.cap {
            self.ids.pop_front();
        }
        self.ids.push_back(id);
        true
    }
}

pub type Writer = Box<dyn Fn(&str) + Send + Sync>;

pub fn serial_writer(write: impl Fn(&str) + Send + 'static) -> Writer {
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        for text in rx {
            write(&text);
        }
    });
    Box::new(move |text| {
        let _ = tx.send(text.to_owned());
    })
}

pub struct Sink {
    seen: Mutex<Seen>,
    pub inbox: Arc<Inbox>,
    pub autosync: Arc<AutoSync>,
    write: Writer,
}

impl Sink {
    pub fn new(inbox: Arc<Inbox>, autosync: Arc<AutoSync>, write: Writer) -> Self {
        Self {
            seen: Mutex::new(Seen::new(SEEN_CAP)),
            inbox,
            autosync,
            write,
        }
    }

    pub fn accept(&self, from_name: &str, from_id: &str, id: Uuid, text: String) {
        let fresh = self
            .seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id);
        if !fresh {
            return;
        }
        let apply = self.autosync.incoming(from_id, &text);
        self.inbox.push(from_name.to_owned(), text.clone());
        if apply {
            (self.write)(&text);
        }
    }
}

pub async fn serve(listener: Listener, own_id: String, peers: Peers, sink: Arc<Sink>, cfg: Config) {
    loop {
        let Ok(link) = listener.accept(&own_id, &cfg).await else {
            continue;
        };
        let fp = link.peer_fingerprint();
        let from_id = fp.device_id();
        let from = peers
            .list()
            .into_iter()
            .find(|p| p.fingerprint == fp)
            .map_or_else(|| from_id[..8].to_owned(), |p| p.name);
        let (tx, mut rx) = mpsc::channel(1);
        let sink = Arc::clone(&sink);
        tokio::spawn(async move {
            while let Some((id, text)) = rx.recv().await {
                sink.accept(&from, &from_id, id, text);
            }
        });
        let own_id = own_id.clone();
        tokio::spawn(async move { run_receiver(link, &own_id, &cfg, tx).await });
    }
}

pub async fn send_to(
    addr: SocketAddr,
    expected: Fingerprint,
    own_id: &str,
    tls: &Tls,
    text: String,
    cfg: &Config,
) -> Result<(), &'static str> {
    let mut link = dial(addr, own_id, tls, cfg)
        .await
        .map_err(|error| label(SendError { sent: false, error }))?;
    if link.peer_fingerprint() != expected {
        return Err("device not trusted");
    }
    send_once(&mut link, own_id, text, cfg).await.map_err(label)
}

#[cfg(test)]
fn recording(on: bool) -> (Sink, Arc<Mutex<Vec<String>>>) {
    let writes: Arc<Mutex<Vec<String>>> = Arc::default();
    let w = Arc::clone(&writes);
    let autosync = Arc::new(AutoSync::new());
    autosync.set_on(on);
    let sink = Sink::new(
        Arc::new(Inbox::new(INBOX_CAP)),
        autosync,
        Box::new(move |t: &str| w.lock().unwrap().push(t.to_owned())),
    );
    (sink, writes)
}

#[cfg(test)]
mod net_tests {
    use super::*;
    use crate::clipboard::SAMPLES;
    use crate::transport::{Identity, Peer};
    use std::time::Duration;

    fn peers_with(list: &[(&Identity, &str)]) -> Peers {
        let d = std::env::temp_dir().join(format!("pastevia-sync-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        let peers = Peers::load(d.join("peers.json")).unwrap();
        for (id, name) in list {
            peers
                .add(Peer {
                    fingerprint: id.fingerprint(),
                    name: (*name).to_owned(),
                })
                .unwrap();
        }
        peers
    }

    fn local() -> SocketAddr {
        "127.0.0.1:0".parse().unwrap()
    }

    async fn receiver_with(a: &Identity, b: &Identity, sink: Arc<Sink>) -> (SocketAddr, Peers) {
        let pb = peers_with(&[(a, "PC-A")]);
        let listener = Listener::bind(local(), &Tls::pinned(b, pb.clone()))
            .await
            .unwrap();
        let addr = listener.local_addr();
        tokio::spawn(serve(
            listener,
            b.device_id(),
            pb.clone(),
            sink,
            Config::default(),
        ));
        (addr, pb)
    }

    async fn receiver(a: &Identity, b: &Identity) -> (SocketAddr, Arc<Inbox>, Peers) {
        let (sink, _) = recording(false);
        let inbox = Arc::clone(&sink.inbox);
        let (addr, pb) = receiver_with(a, b, Arc::new(sink)).await;
        (addr, inbox, pb)
    }

    #[tokio::test]
    async fn aborted_serve_refuses_connections() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let pb = peers_with(&[(&a, "PC-A")]);
        let listener = Listener::bind(local(), &Tls::pinned(&b, pb.clone()))
            .await
            .unwrap();
        let addr = listener.local_addr();
        let (sink, _) = recording(false);
        let h = tokio::spawn(serve(
            listener,
            b.device_id(),
            pb,
            Arc::new(sink),
            Config::default(),
        ));
        assert!(tokio::net::TcpStream::connect(addr).await.is_ok());
        h.abort();
        let _ = h.await;
        assert!(tokio::net::TcpStream::connect(addr).await.is_err());
    }

    async fn send_x(a: &Identity, b: &Identity, addr: SocketAddr, text: &str) {
        let ta = Tls::pinned(a, peers_with(&[(b, "PC-B")]));
        let r = send_to(
            addr,
            b.fingerprint(),
            &a.device_id(),
            &ta,
            text.to_owned(),
            &Config::default(),
        )
        .await;
        assert_eq!(r, Ok(()));
    }

    #[tokio::test]
    async fn serve_applies_when_on() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (sink, writes) = recording(true);
        let sink = Arc::new(sink);
        let (addr, _) = receiver_with(&a, &b, Arc::clone(&sink)).await;
        send_x(&a, &b, addr, "x").await;
        newest(&sink.inbox, "x").await;
        assert_eq!(*writes.lock().unwrap(), ["x"]);
    }

    #[tokio::test]
    async fn serve_skips_apply_when_off() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (sink, writes) = recording(false);
        let sink = Arc::new(sink);
        let (addr, _) = receiver_with(&a, &b, Arc::clone(&sink)).await;
        send_x(&a, &b, addr, "x").await;
        newest(&sink.inbox, "x").await;
        assert!(writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn serve_skips_apply_from_paused_sender() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (sink, writes) = recording(true);
        sink.autosync.set_paused(&a.device_id(), true);
        let sink = Arc::new(sink);
        let (addr, _) = receiver_with(&a, &b, Arc::clone(&sink)).await;
        send_x(&a, &b, addr, "x").await;
        newest(&sink.inbox, "x").await;
        assert!(writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn serve_applies_once_and_not_twice() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (sink, writes) = recording(true);
        let sink = Arc::new(sink);
        let (addr, _) = receiver_with(&a, &b, Arc::clone(&sink)).await;
        send_x(&a, &b, addr, "x").await;
        newest(&sink.inbox, "x").await;
        send_x(&a, &b, addr, "x").await;
        for _ in 0..100 {
            if sink.inbox.list().len() == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(sink.inbox.list().len(), 2);
        assert_eq!(*writes.lock().unwrap(), ["x"]);
    }

    async fn newest(inbox: &Inbox, text: &str) -> Incoming {
        for _ in 0..100 {
            if let Some(i) = inbox.list().into_iter().next().filter(|i| i.text == text) {
                return i;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("text never reached the inbox");
    }

    #[tokio::test]
    async fn serve_delivers_samples_with_sender_name() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (addr, inbox, _) = receiver(&a, &b).await;
        let ta = Tls::pinned(&a, peers_with(&[(&b, "PC-B")]));
        let url = "https://example.com/a?b=c&d=ไทย";
        for s in SAMPLES.iter().copied().chain([url]) {
            let r = send_to(
                addr,
                b.fingerprint(),
                &a.device_id(),
                &ta,
                s.to_owned(),
                &Config::default(),
            )
            .await;
            assert_eq!(r, Ok(()));
            let first = newest(&inbox, s).await;
            assert_eq!((first.from.as_str(), first.text.as_str()), ("PC-A", s));
        }
    }

    #[tokio::test]
    async fn closed_port_is_offline() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let tb = Tls::pinned(&b, peers_with(&[(&a, "PC-A")]));
        let addr = Listener::bind(local(), &tb).await.unwrap().local_addr();
        let ta = Tls::pinned(&a, peers_with(&[(&b, "PC-B")]));
        let r = send_to(
            addr,
            b.fingerprint(),
            &a.device_id(),
            &ta,
            "x".into(),
            &Config::default(),
        )
        .await;
        assert_eq!(r, Err("device offline"));
    }

    #[tokio::test]
    async fn other_paired_device_is_not_trusted() {
        let (a, b, c) = (
            Identity::generate(),
            Identity::generate(),
            Identity::generate(),
        );
        let (addr, inbox, _) = receiver(&a, &b).await;
        let ta = Tls::pinned(&a, peers_with(&[(&b, "PC-B"), (&c, "PC-C")]));
        let r = send_to(
            addr,
            c.fingerprint(),
            &a.device_id(),
            &ta,
            "x".into(),
            &Config::default(),
        )
        .await;
        assert_eq!(r, Err("device not trusted"));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(inbox.list().is_empty());
    }

    #[tokio::test]
    async fn serve_survives_a_refused_handshake() {
        let (a, b, stranger) = (
            Identity::generate(),
            Identity::generate(),
            Identity::generate(),
        );
        let (addr, inbox, _) = receiver(&a, &b).await;
        let ts = Tls::pinned(&stranger, peers_with(&[(&b, "PC-B")]));
        let cfg = Config::default();
        let sid = stranger.device_id();
        let refused = send_to(addr, b.fingerprint(), &sid, &ts, "x".into(), &cfg).await;
        assert!(refused.is_err());
        let ta = Tls::pinned(&a, peers_with(&[(&b, "PC-B")]));
        let r = send_to(addr, b.fingerprint(), &a.device_id(), &ta, "y".into(), &cfg).await;
        assert_eq!(r, Ok(()));
        newest(&inbox, "y").await;
        assert_eq!(inbox.list().len(), 1);
    }

    #[tokio::test]
    async fn revoked_sender_text_is_not_kept() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (addr, inbox, pb) = receiver(&a, &b).await;
        assert_eq!(pb.revoke(&a.fingerprint()), Ok(true));
        let ta = Tls::pinned(&a, peers_with(&[(&b, "PC-B")]));
        let r = send_to(
            addr,
            b.fingerprint(),
            &a.device_id(),
            &ta,
            "x".into(),
            &Config::default(),
        )
        .await;
        assert!(r.is_err());
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(inbox.list().is_empty());
    }

    #[tokio::test]
    async fn loopback_latency_p95_under_500ms() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (addr, _inbox, _) = receiver(&a, &b).await;
        let ta = Tls::pinned(&a, peers_with(&[(&b, "PC-B")]));
        let (cfg, text, n) = (Config::default(), "a".repeat(1024), 200);
        let mut d = Vec::with_capacity(n);
        for _ in 0..n {
            let t = std::time::Instant::now();
            let r = send_to(
                addr,
                b.fingerprint(),
                &a.device_id(),
                &ta,
                text.clone(),
                &cfg,
            )
            .await;
            d.push(t.elapsed());
            assert_eq!(r, Ok(()));
        }
        d.sort();
        let p95 = d[(n * 95).div_ceil(100) - 1];
        eprintln!(
            "pv14 latency n={n} p50={:?} p95={p95:?} max={:?}",
            d[n / 2],
            d[n - 1]
        );
        assert!(p95 < Duration::from_millis(500), "p95 {p95:?}");
    }

    async fn serving(
        me: &Identity,
        other: &Identity,
        inbox: Arc<Inbox>,
    ) -> (SocketAddr, tokio::task::JoinHandle<()>) {
        serving_at(local(), me, other, inbox).await
    }

    async fn serving_at(
        at: SocketAddr,
        me: &Identity,
        other: &Identity,
        inbox: Arc<Inbox>,
    ) -> (SocketAddr, tokio::task::JoinHandle<()>) {
        let peers = peers_with(&[(other, "PEER")]);
        let tls = Tls::pinned(me, peers.clone());
        let mut tries = 0;
        let listener = loop {
            match Listener::bind(at, &tls).await {
                Ok(l) => break l,
                Err(e) if tries == 10 => panic!("bind {at}: {e:?}"),
                Err(_) => tries += 1,
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        let addr = listener.local_addr();
        let sink = Sink::new(inbox, Arc::new(AutoSync::new()), Box::new(|_: &str| {}));
        let h = tokio::spawn(serve(
            listener,
            me.device_id(),
            peers,
            Arc::new(sink),
            Config::default(),
        ));
        (addr, h)
    }

    async fn send(
        from: &Identity,
        to: &Identity,
        addr: SocketAddr,
        text: &str,
    ) -> Result<(), &'static str> {
        let tls = Tls::pinned(from, peers_with(&[(to, "PEER")]));
        send_to(
            addr,
            to.fingerprint(),
            &from.device_id(),
            &tls,
            text.to_owned(),
            &Config::default(),
        )
        .await
    }

    #[tokio::test]
    async fn disconnect_then_recover_on_same_port() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let inbox = Arc::new(Inbox::new(INBOX_CAP));
        let (addr, h) = serving(&b, &a, Arc::clone(&inbox)).await;
        assert_eq!(send(&a, &b, addr, "one").await, Ok(()));
        h.abort();
        let _ = h.await;
        assert_eq!(send(&a, &b, addr, "two").await, Err("device offline"));
        let (_, _h) = serving_at(addr, &b, &a, Arc::clone(&inbox)).await;
        assert_eq!(send(&a, &b, addr, "three").await, Ok(()));
        newest(&inbox, "three").await;
    }

    #[tokio::test]
    async fn both_devices_send_at_once() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (inbox_a, inbox_b) = (
            Arc::new(Inbox::new(INBOX_CAP)),
            Arc::new(Inbox::new(INBOX_CAP)),
        );
        let (addr_a, _ha) = serving(&a, &b, Arc::clone(&inbox_a)).await;
        let (addr_b, _hb) = serving(&b, &a, Arc::clone(&inbox_b)).await;
        let both = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(
                send(&a, &b, addr_b, "from-a"),
                send(&b, &a, addr_a, "from-b")
            )
        })
        .await
        .expect("simultaneous sends hung");
        assert_eq!(both, (Ok(()), Ok(())));
        newest(&inbox_b, "from-a").await;
        newest(&inbox_a, "from-b").await;
        assert_eq!((inbox_a.list().len(), inbox_b.list().len()), (1, 1));
    }

    const PV18_WAIT: Duration = Duration::from_secs(120);

    async fn pv18_other_identity(dir: &std::path::Path, other: &str) -> Identity {
        let path = dir.join(format!("{other}.id"));
        let start = std::time::Instant::now();
        while start.elapsed() < PV18_WAIT {
            if let Ok(bytes) = std::fs::read(&path)
                && let Ok(id) = Identity::from_bytes(&bytes)
            {
                return id;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("no {other}.id in {}", dir.display());
    }

    async fn pv18_wait_for(inbox: &Inbox, text: &str) {
        let start = std::time::Instant::now();
        while start.elapsed() < PV18_WAIT {
            if inbox.list().iter().any(|i| i.text == text) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("{text:?} never reached the inbox");
    }

    #[tokio::test]
    #[ignore = "one side of a cross-OS run; needs PV18_ROLE, PV18_DIR, PV18_ADDR"]
    async fn pv18_peer() {
        let env = |k| std::env::var(k).ok();
        let (Some(role), Some(dir), Some(addr)) =
            (env("PV18_ROLE"), env("PV18_DIR"), env("PV18_ADDR"))
        else {
            panic!("set PV18_ROLE (serve|send), PV18_DIR and PV18_ADDR");
        };
        let other = match role.as_str() {
            "serve" => "send",
            "send" => "serve",
            _ => panic!("PV18_ROLE must be serve or send, got {role:?}"),
        };
        let dir = std::path::PathBuf::from(dir);
        let addr: SocketAddr = addr.parse().expect("PV18_ADDR is not ip:port");
        let me = Identity::generate();
        std::fs::write(dir.join(format!("{role}.id")), me.to_bytes()).unwrap();
        let peer = pv18_other_identity(&dir, other).await;
        if role == "serve" {
            let inbox = Arc::new(Inbox::new(INBOX_CAP));
            let (bound, _h) = serving_at(addr, &me, &peer, Arc::clone(&inbox)).await;
            for text in SAMPLES {
                pv18_wait_for(&inbox, text).await;
            }
            assert_eq!(inbox.list().len(), SAMPLES.len());
            eprintln!("pv18 serve {bound} ok n={}", SAMPLES.len());
        } else {
            for text in SAMPLES {
                let start = std::time::Instant::now();
                let mut result = send(&me, &peer, addr, text).await;
                while result == Err("device offline") && start.elapsed() < PV18_WAIT {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    result = send(&me, &peer, addr, text).await;
                }
                assert_eq!(result, Ok(()), "{text:?}");
            }
            eprintln!("pv18 send {addr} ok n={}", SAMPLES.len());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::SAMPLES;
    use crate::protocol::{Body, Reason};
    use crate::transport::tests::{ID, pair};

    const URL: &str = "https://example.com/a?b=c&d=ไทย";

    async fn run(text: String) -> (Result<(), SendError>, Option<Body>) {
        let (mut link, mut peer) = pair();
        let cfg = Config::default();
        let far = async move {
            peer.greet().await;
            let sync = peer.next().await;
            peer.reply(Body::Ack {
                message_id: sync.message_id,
            });
            sync.body
        };
        let (r, body) = tokio::join!(send_once(&mut link, ID, text, &cfg), far);
        (r, Some(body))
    }

    #[tokio::test(start_paused = true)]
    async fn ack_with_same_id_is_success() {
        assert_eq!(run("x".into()).await.0, Ok(()));
    }

    #[tokio::test(start_paused = true)]
    async fn samples_and_url_arrive_unchanged() {
        for s in SAMPLES.iter().copied().chain([URL]) {
            let (r, body) = run(s.to_owned()).await;
            assert_eq!(r, Ok(()));
            assert_eq!(body, Some(Body::ClipboardSync { text: s.to_owned() }));
        }
    }

    async fn answered(reply: impl FnOnce(uuid::Uuid) -> Option<Body>) -> Result<(), SendError> {
        let (mut link, mut peer) = pair();
        let cfg = Config::default();
        let far = async move {
            peer.greet().await;
            let sync = peer.next().await;
            if let Some(b) = reply(sync.message_id) {
                peer.reply(b);
            }
            peer
        };
        let (r, _peer) = tokio::join!(send_once(&mut link, ID, "x".into(), &cfg), far);
        r
    }

    #[tokio::test(start_paused = true)]
    async fn reject_with_same_id_is_rejected() {
        let r = answered(|id| {
            Some(Body::Reject {
                message_id: Some(id),
                reason: Reason::TooLarge,
            })
        })
        .await;
        assert_eq!(
            r,
            Err(SendError {
                sent: true,
                error: TransportError::Rejected(Reason::TooLarge)
            })
        );
    }

    #[tokio::test(start_paused = true)]
    async fn ack_for_other_id_is_unexpected() {
        let r = answered(|_| {
            Some(Body::Ack {
                message_id: uuid::Uuid::new_v4(),
            })
        })
        .await;
        assert_eq!(
            r,
            Err(SendError {
                sent: true,
                error: TransportError::Unexpected
            })
        );
    }

    #[tokio::test(start_paused = true)]
    async fn silence_after_sync_is_timeout() {
        assert_eq!(
            answered(|_| None).await,
            Err(SendError {
                sent: true,
                error: TransportError::Timeout
            })
        );
    }

    #[tokio::test(start_paused = true)]
    async fn close_after_sync_is_sent_closed() {
        let (mut link, mut peer) = pair();
        let cfg = Config::default();
        let far = async move {
            peer.greet().await;
            peer.next().await;
            drop(peer);
        };
        let (r, ()) = tokio::join!(send_once(&mut link, ID, "x".into(), &cfg), far);
        assert_eq!(
            r,
            Err(SendError {
                sent: true,
                error: TransportError::Closed
            })
        );
    }

    #[tokio::test(start_paused = true)]
    async fn silence_in_greet_is_not_sent() {
        let (mut link, _peer) = pair();
        let r = send_once(&mut link, ID, "x".into(), &Config::default()).await;
        assert_eq!(
            r,
            Err(SendError {
                sent: false,
                error: TransportError::Timeout
            })
        );
    }

    #[tokio::test(start_paused = true)]
    async fn limit_is_checked_before_any_frame() {
        let (mut link, mut peer) = pair();
        let r = send_once(&mut link, ID, "a".repeat(65537), &Config::default()).await;
        assert_eq!(
            r,
            Err(SendError {
                sent: false,
                error: TransportError::Rejected(Reason::TooLarge)
            })
        );
        assert!(peer.from_link.try_recv().is_err());
        assert_eq!(run("a".repeat(65536)).await.0, Ok(()));
    }

    #[test]
    fn labels() {
        use TransportError::*;
        let e = |sent, error| label(SendError { sent, error });
        for err in [Io, Timeout, Closed] {
            assert_eq!(e(false, err), "device offline");
            assert_eq!(e(true, err), "no reply from device");
        }
        assert_eq!(e(false, Untrusted), "device not trusted");
        assert_eq!(e(true, Untrusted), "device not trusted");
        assert_eq!(e(false, Rejected(Reason::TooLarge)), "text exceeds 64 KiB");
        assert_eq!(e(true, Rejected(Reason::TooLarge)), "text exceeds 64 KiB");
        assert_eq!(e(true, Unexpected), "send failed");
        assert_eq!(e(true, Rejected(Reason::Malformed)), "send failed");
        assert_eq!(e(false, GaveUp), "send failed");
    }

    #[test]
    fn seen_rejects_repeat_and_evicts_oldest() {
        let mut seen = Seen::new(SEEN_CAP);
        let first = uuid::Uuid::new_v4();
        assert!(seen.insert(first));
        assert!(!seen.insert(first));
        for _ in 0..SEEN_CAP {
            assert!(seen.insert(uuid::Uuid::new_v4()));
        }
        assert!(seen.insert(first));
        assert_eq!(SEEN_CAP, 64);
    }

    #[test]
    fn serial_writer_keeps_arrival_order() {
        let got: Arc<Mutex<Vec<String>>> = Arc::default();
        let g = Arc::clone(&got);
        let write = serial_writer(move |t: &str| {
            if t == "1" {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            g.lock().unwrap().push(t.to_owned());
        });
        write("1");
        write("2");
        for _ in 0..100 {
            if got.lock().unwrap().len() == 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(*got.lock().unwrap(), ["1", "2"]);
    }

    #[test]
    fn repeat_id_is_dropped() {
        let (sink, writes) = recording(true);
        let id = uuid::Uuid::new_v4();
        sink.accept("PC-2", "b", id, "x".into());
        sink.accept("PC-2", "b", id, "x".into());
        assert_eq!(sink.inbox.list().len(), 1);
        assert_eq!(*writes.lock().unwrap(), ["x"]);
    }

    #[test]
    fn inbox_keeps_newest_cap_first() {
        assert_eq!(INBOX_CAP, crate::history::HISTORY_CAP);
        let inbox = Inbox::new(3);
        for n in 0..4 {
            inbox.push("PC-2".into(), n.to_string());
        }
        let list = inbox.list();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].text, "3");
        assert_eq!(list[2].text, "1");
        assert_eq!(list[0].from, "PC-2");
        assert!(list.windows(2).all(|w| w[0].id > w[1].id));
    }

    fn history_file() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("pastevia-inbox-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d.join("history.db")
    }

    fn texts(inbox: &Inbox) -> Vec<String> {
        inbox.list().into_iter().map(|i| i.text).collect()
    }

    #[test]
    fn inbox_restores_received_text_from_history() {
        let p = history_file();
        let first = Inbox::new(INBOX_CAP);
        first.attach(History::open(&p, [1; 32], 7).unwrap(), true);
        first.push("PC-2".into(), "a".into());
        first.push("PC-2".into(), "b".into());
        let again = Inbox::new(INBOX_CAP);
        again.attach(History::open(&p, [1; 32], 7).unwrap(), true);
        assert_eq!(texts(&again), ["b", "a"]);
        assert_eq!(again.list()[0].from, "PC-2");
        again.push("PC-3".into(), "c".into());
        assert!(again.list().windows(2).all(|w| w[0].id > w[1].id));
    }

    #[test]
    fn history_off_forgets_the_file_and_stops_writing() {
        let p = history_file();
        let inbox = Inbox::new(INBOX_CAP);
        inbox.attach(History::open(&p, [1; 32], 7).unwrap(), true);
        inbox.push("PC-2".into(), "a".into());
        inbox.set_history(false).unwrap();
        assert!(!inbox.history_on());
        inbox.push("PC-2".into(), "b".into());
        assert_eq!(texts(&inbox), ["b", "a"]);
        let again = Inbox::new(INBOX_CAP);
        again.attach(History::open(&p, [1; 32], 7).unwrap(), true);
        assert!(again.list().is_empty());
    }

    #[test]
    fn inbox_history_days_keeps_todays_text() {
        let p = history_file();
        let inbox = Inbox::new(INBOX_CAP);
        inbox.attach(History::open(&p, [1; 32], 7).unwrap(), true);
        inbox.push("PC-2".into(), "a".into());
        inbox.set_history_days(1).unwrap();
        let again = Inbox::new(INBOX_CAP);
        again.attach(History::open(&p, [1; 32], 7).unwrap(), true);
        assert_eq!(texts(&again), ["a"]);
    }

    #[test]
    fn inbox_history_days_without_a_file_is_an_error() {
        assert_eq!(Inbox::new(INBOX_CAP).set_history_days(7), Err(HistoryError));
    }

    #[test]
    fn history_attached_off_is_not_loaded() {
        let p = history_file();
        let first = Inbox::new(INBOX_CAP);
        first.attach(History::open(&p, [1; 32], 7).unwrap(), true);
        first.push("PC-2".into(), "a".into());
        let off = Inbox::new(INBOX_CAP);
        off.attach(History::open(&p, [1; 32], 7).unwrap(), false);
        assert!(off.list().is_empty());
        off.set_history(true).unwrap();
        assert!(off.history_on());
        off.push("PC-2".into(), "b".into());
        let again = Inbox::new(INBOX_CAP);
        again.attach(History::open(&p, [1; 32], 7).unwrap(), true);
        assert_eq!(texts(&again), ["b"]);
    }

    #[test]
    fn clear_empties_memory_and_history() {
        let p = history_file();
        let inbox = Inbox::new(INBOX_CAP);
        inbox.attach(History::open(&p, [1; 32], 7).unwrap(), true);
        inbox.push("PC-2".into(), "a".into());
        inbox.clear().unwrap();
        assert!(inbox.list().is_empty());
        let again = Inbox::new(INBOX_CAP);
        again.attach(History::open(&p, [1; 32], 7).unwrap(), true);
        assert!(again.list().is_empty());
    }

    #[test]
    fn inbox_without_history_still_clears_and_switches() {
        let inbox = Inbox::new(INBOX_CAP);
        assert!(!inbox.history_on());
        assert_eq!(inbox.set_history(true), Err(HistoryError));
        assert!(!inbox.history_on());
        assert_eq!(inbox.set_history(false), Ok(()));
        inbox.push("PC-2".into(), "a".into());
        inbox.clear().unwrap();
        assert!(inbox.list().is_empty());
    }

    #[test]
    fn incoming_debug_hides_text() {
        let i = Incoming {
            id: 1,
            from: "PC-2".into(),
            text: "secret-text".into(),
            fav: false,
            row: None,
        };
        let s = format!("{i:?}");
        assert!(!s.contains("secret-text"));
        assert!(!s.contains("PC-2"));
        assert!(s.contains("11"));
    }

    fn on_disk(p: &std::path::Path) -> Inbox {
        let inbox = Inbox::new(INBOX_CAP);
        inbox.attach(History::open(p, [1; 32], 7).unwrap(), true);
        inbox
    }

    fn id_of(inbox: &Inbox, text: &str) -> u64 {
        inbox
            .list()
            .into_iter()
            .find(|i| i.text == text)
            .unwrap()
            .id
    }

    #[test]
    fn remove_drops_one_item_and_its_row() {
        let p = history_file();
        let inbox = on_disk(&p);
        inbox.push("PC-2".into(), "a".into());
        inbox.push("PC-2".into(), "b".into());
        inbox.remove(id_of(&inbox, "a")).unwrap();
        assert_eq!(texts(&inbox), ["b"]);
        assert_eq!(texts(&on_disk(&p)), ["b"]);
    }

    #[test]
    fn remove_unknown_id_is_refused() {
        let inbox = Inbox::new(INBOX_CAP);
        inbox.push("PC-2".into(), "a".into());
        assert_eq!(inbox.remove(99), Err(NO_ITEM));
        assert_eq!(inbox.favorite(99, true), Err(NO_ITEM));
        assert_eq!(texts(&inbox), ["a"]);
    }

    #[test]
    fn favorite_is_kept_past_the_cap_and_restored() {
        let p = history_file();
        let inbox = Inbox::new(3);
        inbox.attach(History::open(&p, [1; 32], 7).unwrap(), true);
        inbox.push("PC-2".into(), "x".into());
        inbox.favorite(id_of(&inbox, "x"), true).unwrap();
        for n in 0..3 {
            inbox.push("PC-2".into(), n.to_string());
        }
        assert_eq!(texts(&inbox), ["2", "1", "0", "x"]);
        assert!(inbox.list()[3].fav);
        let again = on_disk(&p);
        let x = again.list().into_iter().find(|i| i.text == "x").unwrap();
        assert!(x.fav);
    }

    #[test]
    fn favorite_in_memory_when_history_off() {
        let inbox = Inbox::new(2);
        inbox.push("PC-2".into(), "x".into());
        inbox.favorite(id_of(&inbox, "x"), true).unwrap();
        for n in 0..3 {
            inbox.push("PC-2".into(), n.to_string());
        }
        assert_eq!(texts(&inbox), ["2", "1", "x"]);
        inbox.favorite(id_of(&inbox, "x"), false).unwrap();
        inbox.push("PC-2".into(), "3".into());
        assert_eq!(texts(&inbox), ["3", "2"]);
    }

    #[test]
    fn fifty_first_favorite_is_refused() {
        let inbox = Inbox::new(INBOX_CAP);
        for n in 0..=FAV_CAP {
            inbox.push("PC-2".into(), n.to_string());
            if n < FAV_CAP {
                inbox.favorite(id_of(&inbox, &n.to_string()), true).unwrap();
            }
        }
        let last = id_of(&inbox, &FAV_CAP.to_string());
        assert_eq!(inbox.favorite(last, true), Err(FAV_FULL));
        assert_eq!(inbox.favorite(id_of(&inbox, "0"), true), Ok(()));
        assert_eq!(inbox.favorite(id_of(&inbox, "0"), false), Ok(()));
        assert_eq!(inbox.favorite(last, true), Ok(()));
    }

    #[test]
    fn disk_failure_leaves_memory_unchanged() {
        let p = history_file();
        let inbox = on_disk(&p);
        inbox.push("PC-2".into(), "x".into());
        rusqlite::Connection::open(&p)
            .unwrap()
            .execute_batch("DROP TABLE received")
            .unwrap();
        let x = id_of(&inbox, "x");
        assert_eq!(inbox.remove(x), Err(HISTORY_FAILED));
        assert_eq!(inbox.favorite(x, true), Err(HISTORY_FAILED));
        assert_eq!(texts(&inbox), ["x"]);
        assert!(!inbox.list()[0].fav);
    }

    #[test]
    fn incoming_json_has_fav_but_no_row() {
        let inbox = on_disk(&history_file());
        inbox.push("PC-2".into(), "x".into());
        let json = serde_json::to_string(&inbox.list()[0]).unwrap();
        assert!(json.contains("\"fav\":false"));
        assert!(!json.contains("row"));
    }

    #[test]
    fn removing_an_item_the_cap_dropped_is_refused() {
        let inbox = Inbox::new(2);
        inbox.push("PC-2".into(), "a".into());
        let a = id_of(&inbox, "a");
        inbox.push("PC-2".into(), "b".into());
        inbox.push("PC-2".into(), "c".into());
        assert_eq!(inbox.remove(a), Err(NO_ITEM));
        assert_eq!(texts(&inbox), ["c", "b"]);
    }
}
