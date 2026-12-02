//! Opt-in auto sync (PV-12): the switch, the paused devices and the last
//! synced text, which stops a received text from being sent back. The app
//! restores the switch and paused set from settings (PV-13); `last` and the
//! send failures stay in memory.

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::sync::{Mutex, MutexGuard, PoisonError};

use futures_util::future::join_all;
use tokio::sync::watch;

use crate::commands::mdns_addr;
use crate::discovery::Device;
use crate::transport::{Fingerprint, Peers};

/// No `Debug`: `last` is clipboard text.
pub struct AutoSync(Mutex<State>);

#[derive(Default)]
struct State {
    on: bool,
    /// Device ids (`Fingerprint::device_id`).
    paused: BTreeSet<String>,
    last: Option<String>,
    /// Device ids whose most recent auto-sync send failed.
    failed: BTreeSet<String>,
    /// The watcher could not start when Auto Sync was switched on.
    start_failed: bool,
}

impl Default for AutoSync {
    fn default() -> Self {
        Self::new()
    }
}

impl AutoSync {
    pub fn new() -> Self {
        Self(Mutex::new(State::default()))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Turning off keeps `last`, so a text received just before is still
    /// not sent back after a quick off/on. It clears the send failures.
    pub fn set_on(&self, on: bool) {
        let mut s = self.state();
        s.on = on;
        if !on {
            s.failed.clear();
        }
    }

    /// The result of one auto-sync send to device `id`.
    pub fn record_send(&self, id: &str, ok: bool) {
        let mut s = self.state();
        if ok {
            s.failed.remove(id);
        } else {
            s.failed.insert(id.to_owned());
        }
    }

    /// Sorted device ids.
    pub fn failed(&self) -> Vec<String> {
        self.state().failed.iter().cloned().collect()
    }

    pub fn set_start_failed(&self, failed: bool) {
        self.state().start_failed = failed;
    }

    pub fn start_failed(&self) -> bool {
        self.state().start_failed
    }

    pub fn is_on(&self) -> bool {
        self.state().on
    }

    pub fn set_paused(&self, id: &str, paused: bool) {
        let mut s = self.state();
        if paused {
            s.paused.insert(id.to_owned());
        } else {
            s.paused.remove(id);
        }
    }

    /// Sorted device ids.
    pub fn paused(&self) -> Vec<String> {
        self.state().paused.iter().cloned().collect()
    }

    /// A user copy: true when it should be sent. Records it as `last`.
    pub fn outgoing(&self, text: &str) -> bool {
        let mut s = self.state();
        let send = s.on && !text.is_empty() && s.last.as_deref() != Some(text);
        if send {
            s.last = Some(text.to_owned());
        }
        send
    }

    /// A text received from `from_id`: true when it should be written to the
    /// clipboard. Records it as `last`, so the watcher's report of that
    /// write is not sent back.
    pub fn incoming(&self, from_id: &str, text: &str) -> bool {
        let mut s = self.state();
        let write = s.on
            && !text.is_empty()
            && !s.paused.contains(from_id)
            && s.last.as_deref() != Some(text);
        if write {
            s.last = Some(text.to_owned());
        }
        write
    }

    /// Paired, not paused and listed by mDNS.
    pub fn targets(&self, peers: &Peers, devices: &[Device]) -> Vec<(Fingerprint, SocketAddr)> {
        let paused = self.paused();
        peers
            .list()
            .into_iter()
            .filter_map(|p| {
                let id = p.fingerprint.device_id();
                if paused.contains(&id) {
                    return None;
                }
                mdns_addr(devices, &id).map(|addr| (p.fingerprint, addr))
            })
            .collect()
    }
}

/// Sends one text at a time, newest first: texts pushed while a send runs
/// collapse to the last one, so peers never end on an older copy. Returns
/// when the sender half is dropped.
pub async fn run_sender<F, Fut>(mut rx: watch::Receiver<Option<String>>, mut send_all: F)
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = ()>,
{
    while rx.changed().await.is_ok() {
        let text = rx.borrow_and_update().clone();
        if let Some(text) = text {
            send_all(text).await;
        }
    }
}

/// Sends `text` to every current target at once. Targets and the switch are
/// read now, so a pause or turning off applies to texts already queued.
pub async fn send_all<F, Fut>(
    autosync: &AutoSync,
    peers: &Peers,
    devices: &[Device],
    text: String,
    send: F,
) where
    F: Fn(Fingerprint, SocketAddr, String) -> Fut,
    Fut: Future<Output = ()>,
{
    if !autosync.is_on() {
        return;
    }
    let sends = autosync
        .targets(peers, devices)
        .into_iter()
        .map(|(fp, addr)| send(fp, addr, text.clone()));
    join_all(sends).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discovery::Device;
    use crate::transport::{Identity, Peer, Peers};

    const B: &str = "b";

    fn on() -> AutoSync {
        let a = AutoSync::new();
        a.set_on(true);
        a
    }

    #[test]
    fn failed_send_is_listed_until_success() {
        let a = on();
        a.record_send(B, false);
        assert_eq!(a.failed(), vec![B.to_owned()]);
        a.record_send(B, true);
        assert!(a.failed().is_empty());
    }

    #[test]
    fn failures_are_per_device() {
        let a = on();
        a.record_send("a", false);
        a.record_send(B, false);
        a.record_send(B, true);
        assert_eq!(a.failed(), vec!["a".to_owned()]);
    }

    #[test]
    fn turning_off_clears_failures() {
        let a = on();
        a.record_send(B, false);
        a.set_on(false);
        assert!(a.failed().is_empty());
    }

    #[test]
    fn start_failed_flag() {
        let a = AutoSync::new();
        assert!(!a.start_failed());
        a.set_start_failed(true);
        assert!(a.start_failed());
    }

    fn peers_with(ids: &[&Identity]) -> Peers {
        let d = std::env::temp_dir().join(format!("pastevia-auto-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        let peers = Peers::load(d.join("peers.json")).unwrap();
        for (n, id) in ids.iter().enumerate() {
            peers
                .add(Peer {
                    fingerprint: id.fingerprint(),
                    name: format!("PC-{n}"),
                })
                .unwrap();
        }
        peers
    }

    fn mdns(id: &Identity, addr: &str) -> Device {
        Device {
            id: id.device_id(),
            addr: addr.to_owned(),
            manual: false,
        }
    }

    #[test]
    fn default_is_off() {
        let a = AutoSync::new();
        assert!(!a.is_on());
        assert!(!a.outgoing("a"));
        assert!(!a.incoming(B, "a"));
        assert!(a.paused().is_empty());
    }

    #[test]
    fn same_text_is_sent_once() {
        let a = on();
        assert!(a.outgoing("a"));
        assert!(!a.outgoing("a"));
        assert!(a.outgoing("b"));
    }

    #[test]
    fn empty_text_is_not_sent() {
        assert!(!on().outgoing(""));
    }

    #[test]
    fn empty_received_text_is_not_written() {
        assert!(!on().incoming(B, ""));
    }

    #[test]
    fn received_text_is_not_echoed() {
        let a = on();
        assert!(a.incoming(B, "t"));
        assert!(!a.outgoing("t"));
    }

    #[test]
    fn own_text_coming_back_is_not_written() {
        let a = on();
        assert!(a.outgoing("t"));
        assert!(!a.incoming(B, "t"));
    }

    #[test]
    fn paused_sender_is_not_written() {
        let a = on();
        a.set_paused(B, true);
        assert_eq!(a.paused(), [B]);
        assert!(!a.incoming(B, "t"));
        a.set_paused(B, false);
        assert!(a.paused().is_empty());
        assert!(a.incoming(B, "t"));
    }

    #[test]
    fn off_keeps_last() {
        let a = on();
        assert!(a.incoming(B, "t"));
        a.set_on(false);
        a.set_on(true);
        assert!(!a.outgoing("t"));
    }

    #[test]
    fn targets_skip_paused_manual_and_unlisted() {
        let (b, c, d) = (
            Identity::generate(),
            Identity::generate(),
            Identity::generate(),
        );
        let peers = peers_with(&[&b, &c, &d]);
        let devices = [
            Device {
                id: b.device_id(),
                addr: "10.0.0.9:47321".into(),
                manual: true,
            },
            mdns(&b, "10.0.0.2:47321"),
            mdns(&c, "10.0.0.3:47321"),
        ];
        let a = on();
        a.set_paused(&c.device_id(), true);
        let t = a.targets(&peers, &devices);
        assert_eq!(t, [(b.fingerprint(), "10.0.0.2:47321".parse().unwrap())]);
    }

    #[test]
    fn revoked_peer_is_not_a_target() {
        let b = Identity::generate();
        let peers = peers_with(&[&b]);
        let devices = [mdns(&b, "10.0.0.2:47321")];
        assert_eq!(on().targets(&peers, &devices).len(), 1);
        peers.revoke(&b.fingerprint()).unwrap();
        assert!(on().targets(&peers, &devices).is_empty());
    }

    /// A copy on A reaches B's clipboard; B's watcher then reports that
    /// write, and nothing goes back to A.
    #[test]
    fn two_devices_do_not_loop() {
        let (a, b) = (on(), on());
        let (mut clip_a, mut clip_b) = (vec!["x".to_owned()], Vec::new());
        assert!(a.outgoing("x"));
        if b.incoming("a", "x") {
            clip_b.push("x".to_owned());
        }
        assert_eq!(clip_b, ["x"]);
        let echoed = b.outgoing("x");
        assert!(!echoed);
        if echoed && a.incoming("b", "x") {
            clip_a.push("x".to_owned());
        }
        assert_eq!(clip_a, ["x"]);
    }

    mod sender {
        use super::*;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};
        use std::time::Duration;
        use tokio::sync::{Notify, watch};

        type Calls = Arc<Mutex<Vec<String>>>;

        /// Lets the paused clock run every ready task.
        async fn settle() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }

        /// A sender whose every send waits for `gate`; records each text and
        /// the most sends ever in flight at once.
        struct Gated {
            tx: watch::Sender<Option<String>>,
            task: tokio::task::JoinHandle<()>,
            calls: Calls,
            gate: Arc<Notify>,
            most: Arc<AtomicUsize>,
        }

        fn gated() -> Gated {
            let (tx, rx) = watch::channel(None);
            let calls: Calls = Arc::default();
            let gate = Arc::new(Notify::new());
            let (busy, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
            let (c, g, m) = (Arc::clone(&calls), Arc::clone(&gate), Arc::clone(&most));
            let task = tokio::spawn(run_sender(rx, move |t| {
                let (c, g, b, m) = (
                    Arc::clone(&c),
                    Arc::clone(&g),
                    Arc::clone(&busy),
                    Arc::clone(&m),
                );
                async move {
                    c.lock().unwrap().push(t);
                    m.fetch_max(b.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                    g.notified().await;
                    b.fetch_sub(1, Ordering::SeqCst);
                }
            }));
            Gated {
                tx,
                task,
                calls,
                gate,
                most,
            }
        }

        #[tokio::test(start_paused = true)]
        async fn sends_in_order() {
            let Gated {
                tx,
                task,
                calls,
                gate,
                ..
            } = gated();
            tx.send_replace(Some("a".into()));
            settle().await;
            gate.notify_one();
            settle().await;
            tx.send_replace(Some("b".into()));
            settle().await;
            gate.notify_one();
            drop(tx);
            task.await.unwrap();
            assert_eq!(*calls.lock().unwrap(), ["a", "b"]);
        }

        #[tokio::test(start_paused = true)]
        async fn queued_texts_collapse_to_newest() {
            let Gated {
                tx,
                task,
                calls,
                gate,
                most,
            } = gated();
            tx.send_replace(Some("a".into()));
            settle().await;
            tx.send_replace(Some("b".into()));
            tx.send_replace(Some("c".into()));
            gate.notify_one();
            settle().await;
            gate.notify_one();
            drop(tx);
            task.await.unwrap();
            assert_eq!(*calls.lock().unwrap(), ["a", "c"]);
            assert_eq!(most.load(Ordering::SeqCst), 1);
        }

        #[tokio::test(start_paused = true)]
        async fn stops_when_sender_dropped() {
            let Gated {
                tx, task, calls, ..
            } = gated();
            drop(tx);
            task.await.unwrap();
            assert!(calls.lock().unwrap().is_empty());
        }

        async fn sent_to(a: &AutoSync, peers: &Peers, devices: &[Device]) -> Calls {
            let calls: Calls = Arc::default();
            send_all(a, peers, devices, "t".into(), |fp, _, text| {
                let calls = Arc::clone(&calls);
                async move {
                    calls
                        .lock()
                        .unwrap()
                        .push(format!("{}:{text}", fp.device_id()))
                }
            })
            .await;
            calls
        }

        #[tokio::test(start_paused = true)]
        async fn send_all_reaches_every_target() {
            let (b, c) = (Identity::generate(), Identity::generate());
            let peers = peers_with(&[&b, &c]);
            let devices = [mdns(&b, "10.0.0.2:1"), mdns(&c, "10.0.0.3:1")];
            let mut got = sent_to(&on(), &peers, &devices)
                .await
                .lock()
                .unwrap()
                .clone();
            got.sort();
            let mut want = [
                format!("{}:t", b.device_id()),
                format!("{}:t", c.device_id()),
            ];
            want.sort();
            assert_eq!(got, want);
        }

        #[tokio::test(start_paused = true)]
        async fn targets_are_read_at_send_time() {
            let b = Identity::generate();
            let peers = peers_with(&[&b]);
            let devices = [mdns(&b, "10.0.0.2:1")];
            let a = on();
            // The text was queued before the pause; the send runs after it.
            a.set_paused(&b.device_id(), true);
            assert!(
                sent_to(&a, &peers, &devices)
                    .await
                    .lock()
                    .unwrap()
                    .is_empty()
            );
        }

        #[tokio::test(start_paused = true)]
        async fn off_drops_queued_text() {
            let b = Identity::generate();
            let peers = peers_with(&[&b]);
            let devices = [mdns(&b, "10.0.0.2:1")];
            let a = AutoSync::new();
            assert!(
                sent_to(&a, &peers, &devices)
                    .await
                    .lock()
                    .unwrap()
                    .is_empty()
            );
        }
    }
}
