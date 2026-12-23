use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::sync::{Mutex, MutexGuard, PoisonError};

use futures_util::future::join_all;
use tokio::sync::watch;

use crate::commands::{LastGood, send_candidates};
use crate::discovery::Device;
use crate::transport::{Fingerprint, Kind, Peers};

pub struct AutoSync {
    state: Mutex<State>,
    changed: watch::Sender<()>,
}

#[derive(Default)]
struct State {
    on: bool,
    paused: BTreeSet<String>,
    last: Option<String>,
    queued: Option<Queued>,
    failed: BTreeSet<String>,
    start_failed: bool,
}

struct Queued {
    from_id: String,
    text: String,
    before: Option<String>,
}

impl State {
    fn drop_queued(&mut self) {
        if let Some(q) = self.queued.take()
            && self.last.as_ref() == Some(&q.text)
        {
            self.last = q.before;
        }
    }

    fn drop_queued_from(&mut self, id: &str) {
        if self.queued.as_ref().is_some_and(|q| q.from_id == id) {
            self.drop_queued();
        }
    }
}

impl Default for AutoSync {
    fn default() -> Self {
        Self::new()
    }
}

impl AutoSync {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(State::default()),
            changed: watch::Sender::new(()),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set_on(&self, on: bool) {
        let mut s = self.state();
        s.on = on;
        if !on {
            s.failed.clear();
            s.drop_queued();
        }
        drop(s);
        self.changed.send_replace(());
    }

    pub fn record_send(&self, id: &str, ok: bool) {
        let mut s = self.state();
        if ok {
            s.failed.remove(id);
        } else {
            s.failed.insert(id.to_owned());
        }
    }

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
            s.drop_queued_from(id);
        } else {
            s.paused.remove(id);
        }
        drop(s);
        self.changed.send_replace(());
    }

    async fn stopped(&self, id: &str) {
        let mut changed = self.changed.subscribe();
        while self.allows(id) {
            let _ = changed.changed().await;
        }
    }

    pub fn paused(&self) -> Vec<String> {
        self.state().paused.iter().cloned().collect()
    }

    pub fn outgoing(&self, text: &str) -> bool {
        let mut s = self.state();
        let send = s.on && !text.is_empty() && s.last.as_deref() != Some(text);
        if send {
            s.last = Some(text.to_owned());
        }
        send
    }

    pub fn allows(&self, id: &str) -> bool {
        let s = self.state();
        s.on && !s.paused.contains(id)
    }

    pub fn incoming(&self, from_id: &str, text: &str) -> bool {
        let mut s = self.state();
        let write = s.on
            && !text.is_empty()
            && !s.paused.contains(from_id)
            && s.last.as_deref() != Some(text);
        if write {
            let before = match s.queued.take() {
                Some(q) if s.last.as_ref() == Some(&q.text) => q.before,
                _ => s.last.take(),
            };
            s.last = Some(text.to_owned());
            s.queued = Some(Queued {
                from_id: from_id.to_owned(),
                text: text.to_owned(),
                before,
            });
        }
        write
    }

    pub fn claim(&self, from_id: &str, text: &str) -> bool {
        let mut s = self.state();
        let current = s
            .queued
            .as_ref()
            .is_some_and(|q| q.from_id == from_id && q.text == text);
        if current {
            s.queued = None;
        }
        current
    }

    pub fn forget(&self, from_id: &str) {
        self.state().drop_queued_from(from_id);
    }

    pub fn targets(
        &self,
        peers: &Peers,
        devices: &[Device],
        last: &LastGood,
        relay_on: bool,
    ) -> Vec<(Fingerprint, Vec<SocketAddr>)> {
        let paused = self.paused();
        peers
            .list()
            .into_iter()
            .filter(|p| p.kind == Kind::App)
            .filter_map(|p| {
                let id = p.fingerprint.device_id();
                if paused.contains(&id) {
                    return None;
                }
                send_candidates(peers, devices, &id, last.get(&id), relay_on).ok()
            })
            .collect()
    }
}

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

pub async fn send_all<F, Fut>(
    autosync: &AutoSync,
    peers: &Peers,
    devices: &[Device],
    last: &LastGood,
    relay_on: bool,
    text: String,
    send: F,
) where
    F: Fn(Fingerprint, Vec<SocketAddr>, String) -> Fut,
    Fut: Future<Output = ()>,
{
    if !autosync.is_on() {
        return;
    }
    let sends = autosync
        .targets(peers, devices, last, relay_on)
        .into_iter()
        .map(|(fp, addrs)| {
            let id = fp.device_id();
            let sending = send(fp, addrs, text.clone());
            async move {
                tokio::select! {
                    biased;
                    () = autosync.stopped(&id) => {}
                    () = sending => {}
                }
            }
        });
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
                    kind: crate::transport::Kind::App,
                    origin: crate::transport::Origin::Lan,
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
        assert!(a.claim(B, "t"));
        a.set_on(false);
        a.set_on(true);
        assert!(!a.outgoing("t"));
    }

    fn sa(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    fn manual(addr: &str) -> Device {
        Device {
            id: String::new(),
            addr: addr.to_owned(),
            manual: true,
        }
    }

    #[test]
    fn targets_skip_paused_and_unreachable() {
        let (b, c, d) = (
            Identity::generate(),
            Identity::generate(),
            Identity::generate(),
        );
        let peers = peers_with(&[&b, &c, &d]);
        let devices = [mdns(&b, "10.0.0.2:47321"), mdns(&c, "10.0.0.3:47321")];
        let a = on();
        a.set_paused(&c.device_id(), true);
        let t = a.targets(&peers, &devices, &LastGood::default(), false);
        assert_eq!(t, [(b.fingerprint(), vec![sa("10.0.0.2:47321")])]);
    }

    #[test]
    fn targets_reach_manual_addresses_after_mdns() {
        let (b, c) = (Identity::generate(), Identity::generate());
        let peers = peers_with(&[&b, &c]);
        let devices = [
            manual("10.0.0.8:47321"),
            manual("10.0.0.9:47321"),
            mdns(&b, "10.0.0.2:47321"),
        ];
        let last = LastGood::default();
        last.set(&c.device_id(), sa("10.0.0.9:47321"));
        let mut t = on().targets(&peers, &devices, &last, false);
        t.sort_by_key(|(fp, _)| fp.device_id());
        let mut want = vec![
            (
                b.fingerprint(),
                vec![
                    sa("10.0.0.2:47321"),
                    sa("10.0.0.8:47321"),
                    sa("10.0.0.9:47321"),
                ],
            ),
            (
                c.fingerprint(),
                vec![sa("10.0.0.9:47321"), sa("10.0.0.8:47321")],
            ),
        ];
        want.sort_by_key(|(fp, _)| fp.device_id());
        assert_eq!(t, want);
    }

    #[test]
    fn targets_include_relay_only_peers_when_relay_on() {
        let b = Identity::generate();
        let peers = peers_with(&[&b]);
        let last = LastGood::default();
        assert!(on().targets(&peers, &[], &last, false).is_empty());
        assert_eq!(
            on().targets(&peers, &[], &last, true),
            [(b.fingerprint(), vec![])]
        );
    }

    #[test]
    fn targets_skip_web_peers() {
        let (app, web) = (Identity::generate(), Identity::generate());
        let peers = peers_with(&[&app]);
        peers
            .add(Peer {
                fingerprint: web.fingerprint(),
                name: "browser".into(),
                kind: crate::transport::Kind::Web,
                origin: crate::transport::Origin::Lan,
            })
            .unwrap();
        let last = LastGood::default();
        assert_eq!(
            on().targets(&peers, &[], &last, true),
            [(app.fingerprint(), vec![])]
        );
    }

    #[test]
    fn revoked_peer_is_not_a_target() {
        let b = Identity::generate();
        let peers = peers_with(&[&b]);
        let devices = [mdns(&b, "10.0.0.2:47321")];
        let last = LastGood::default();
        assert_eq!(on().targets(&peers, &devices, &last, false).len(), 1);
        peers.revoke(&b.fingerprint()).unwrap();
        assert!(on().targets(&peers, &devices, &last, false).is_empty());
    }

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

        async fn settle() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }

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
            send_all(
                a,
                peers,
                devices,
                &LastGood::default(),
                false,
                "t".into(),
                |fp, _, text| {
                    let calls = Arc::clone(&calls);
                    async move {
                        calls
                            .lock()
                            .unwrap()
                            .push(format!("{}:{text}", fp.device_id()))
                    }
                },
            )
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
            a.set_paused(&b.device_id(), true);
            assert!(
                sent_to(&a, &peers, &devices)
                    .await
                    .lock()
                    .unwrap()
                    .is_empty()
            );
        }

        async fn finished_after(stop: impl FnOnce(&AutoSync, &str)) -> Vec<String> {
            let (b, c) = (Identity::generate(), Identity::generate());
            let peers = peers_with(&[&b, &c]);
            let devices = [mdns(&b, "10.0.0.2:1"), mdns(&c, "10.0.0.3:1")];
            let a = on();
            let last = LastGood::default();
            let done: Calls = Arc::default();
            let sending = send_all(
                &a,
                &peers,
                &devices,
                &last,
                false,
                "t".into(),
                |fp, _, _| {
                    let done = Arc::clone(&done);
                    async move {
                        tokio::time::sleep(Duration::from_secs(5)).await;
                        done.lock().unwrap().push(fp.device_id());
                    }
                },
            );
            let stopping = async {
                tokio::time::sleep(Duration::from_secs(1)).await;
                stop(&a, &b.device_id());
            };
            tokio::join!(sending, stopping);
            let done = done.lock().unwrap();
            [(&b, "b"), (&c, "c")]
                .into_iter()
                .filter(|(id, _)| done.contains(&id.device_id()))
                .map(|(_, name)| name.to_owned())
                .collect()
        }

        #[tokio::test(start_paused = true)]
        async fn pause_stops_a_running_send_to_that_device_only() {
            assert_eq!(finished_after(|a, b| a.set_paused(b, true)).await, ["c"]);
        }

        #[tokio::test(start_paused = true)]
        async fn off_stops_every_running_send() {
            assert!(finished_after(|a, _| a.set_on(false)).await.is_empty());
        }

        #[tokio::test(start_paused = true)]
        async fn unrelated_changes_leave_running_sends_alone() {
            let finished = finished_after(|a, b| {
                a.set_on(true);
                a.set_paused(b, false);
                a.set_paused("other", true);
            });
            assert_eq!(finished.await, ["b", "c"]);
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
