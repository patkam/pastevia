use std::sync::Arc;
use std::time::Duration;

use pastevia_proto::link::{PairingLink, tls_client};
use pastevia_proto::pairing::{Msg, PairError, read_msg, write_msg};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep, timeout};
use tokio_rustls::{TlsAcceptor, TlsStream};

use super::pairing::{Code, open_code, respond_code};
use super::tls::{Fingerprint, Identity, Tls, Trust};
use super::{RelayControl, RelayLinks};

pub const WRONG_CODE: &str = "approval code wrong";
pub const REFUSED: &str = "approval refused";
pub const BROKEN: &str = "approval interrupted";
pub const UNREACHED: &str = "new device not reached";
pub const EXPIRED: &str = "approval wait expired";
pub const TIMED_OUT: &str = "approval timed out";

#[derive(Clone, Copy)]
pub struct Limits {
    pub wait: Duration,
    pub reach: Duration,
    pub exchange: Duration,
    pub hello: Duration,
    pub pause: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            wait: Duration::from_secs(120),
            reach: Duration::from_secs(20),
            exchange: Duration::from_secs(120),
            hello: Duration::from_secs(5),
            pause: Duration::from_millis(500),
        }
    }
}

pub struct Net {
    pub links: Arc<RelayLinks>,
    pub control: Arc<RelayControl>,
    pub identity: Arc<Identity>,
    pub limits: Limits,
}

#[allow(async_fn_in_trait)]
pub trait Approver {
    async fn typed(&mut self, peer: &str) -> Option<String>;
    fn matched(&mut self, code: Code, peer: &str);
}

#[allow(async_fn_in_trait)]
pub trait Newcomer {
    fn show(&mut self, code: Code);
    async fn accept(&mut self, code: Code, peer: &str) -> bool;
}

fn broken(_: PairError) -> &'static str {
    BROKEN
}

async fn said(link: &mut PairingLink<DuplexStream>) -> Result<bool, &'static str> {
    match read_msg(&mut link.stream).await.map_err(broken)? {
        Msg::Confirm { accepted } => Ok(accepted),
        _ => Err(BROKEN),
    }
}

async fn say(link: &mut PairingLink<DuplexStream>, accepted: bool) -> Result<(), &'static str> {
    write_msg(&mut link.stream, &Msg::Confirm { accepted })
        .await
        .map_err(broken)
}

async fn hang_up(mut link: PairingLink<DuplexStream>, flush: Duration) {
    let _ = timeout(flush, link.stream.shutdown()).await;
    sleep(flush).await;
}

async fn hear_out(mut link: PairingLink<DuplexStream>, limit: Duration) {
    let _ = timeout(limit, link.stream.read(&mut [0; 1])).await;
}

impl Net {
    async fn reach(&self, target: Fingerprint) -> Option<PairingLink<DuplexStream>> {
        let tls = Tls::new(&self.identity, Trust::Exact(target));
        let until = Instant::now() + self.limits.reach;
        while Instant::now() < until {
            if let Some(io) = self.links.stream(target)
                && let Ok(Ok(stream)) = timeout(self.limits.hello, tls_client(io, &tls)).await
            {
                return PairingLink::new(TlsStream::Client(stream)).ok();
            }
            sleep(self.limits.pause).await;
        }
        None
    }

    pub async fn approve(
        &self,
        target: Fingerprint,
        name: &str,
        ui: &mut impl Approver,
        keep: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<String, String> {
        let _visit = self.links.invite(&self.control, vec![target], None);
        let mut link = self.reach(target).await.ok_or(UNREACHED)?;
        let run = async {
            let (code, peer) = open_code(&mut link, name).await.map_err(broken)?;
            let typed = ui.typed(&peer).await;
            let ok = typed.as_deref().is_some_and(|t| code.typed(t));
            say(&mut link, ok).await?;
            if !ok {
                return Err(if typed.is_some() { WRONG_CODE } else { REFUSED });
            }
            ui.matched(code, &peer);
            if said(&mut link).await? {
                Ok(peer)
            } else {
                Err(REFUSED)
            }
        };
        let result = timeout(self.limits.exchange, run)
            .await
            .unwrap_or(Err(TIMED_OUT))
            .map_err(str::to_owned)
            .and_then(|peer| keep(&peer).map(|()| peer));
        hang_up(link, self.limits.pause).await;
        result
    }

    async fn first(
        &self,
        callers: &mut mpsc::Receiver<(Fingerprint, DuplexStream)>,
    ) -> Option<PairingLink<DuplexStream>> {
        while let Some((from, io)) = callers.recv().await {
            let tls = Tls::new(&self.identity, Trust::Exact(from));
            let accept = TlsAcceptor::from(tls.server()).accept(io);
            if let Ok(Ok(stream)) = timeout(self.limits.hello, accept).await {
                return PairingLink::new(TlsStream::Server(stream)).ok();
            }
        }
        None
    }

    pub async fn wait(
        &self,
        listed: Vec<Fingerprint>,
        name: &str,
        ui: &mut impl Newcomer,
    ) -> Result<(Fingerprint, String), &'static str> {
        let (tx, mut callers) = mpsc::channel(4);
        let _visit = self.links.invite(&self.control, listed, Some(tx));
        let mut link = timeout(self.limits.wait, self.first(&mut callers))
            .await
            .map_err(|_| EXPIRED)?
            .ok_or(BROKEN)?;
        let from = link.peer_fingerprint();
        let run = async {
            let (code, peer) = respond_code(&mut link, name).await.map_err(broken)?;
            ui.show(code);
            if !said(&mut link).await? {
                return Err(WRONG_CODE);
            }
            let accepted = ui.accept(code, &peer).await;
            say(&mut link, accepted).await?;
            if accepted {
                Ok((from, peer))
            } else {
                Err(REFUSED)
            }
        };
        let result = timeout(self.limits.exchange, run)
            .await
            .unwrap_or(Err(TIMED_OUT));
        hear_out(link, self.limits.hello).await;
        result
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::settings::{Relay, relay_input};
    use crate::transport::relay::{Frame, read_frame, write_frame};
    use crate::transport::{Config, Peers, TransportError, run_relay};
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::duplex;
    use tokio::sync::oneshot;

    type Route = (Vec<[u8; 32]>, mpsc::Sender<Frame>);

    #[derive(Clone, Default)]
    pub(crate) struct Hub(Arc<Mutex<HashMap<[u8; 32], Route>>>);

    impl Hub {
        fn join(&self, me: [u8; 32], hello: Vec<Fingerprint>) -> DuplexStream {
            let (near, far) = duplex(1 << 20);
            let (mut rd, mut wr) = tokio::io::split(far);
            let (tx, mut rx) = mpsc::channel(64);
            let list = hello.iter().map(|f| f.0).collect();
            self.0.lock().unwrap().insert(me, (list, tx.clone()));
            let hub = self.clone();
            tokio::spawn(async move {
                while let Ok(frame) = read_frame(&mut rd).await {
                    let Frame::Send(to, payload) = frame else {
                        continue;
                    };
                    let mutual = {
                        let routes = hub.0.lock().unwrap();
                        let mine = routes.get(&me).is_some_and(|r| r.0.contains(&to));
                        routes
                            .get(&to)
                            .filter(|r| mine && r.0.contains(&me))
                            .map(|r| r.1.clone())
                    };
                    let _ = match mutual {
                        Some(out) => out.send(Frame::Deliver(me, payload)).await,
                        None => tx.send(Frame::Nack(to, 1)).await,
                    };
                }
            });
            tokio::spawn(async move {
                while let Some(frame) = rx.recv().await {
                    if write_frame(&mut wr, &frame).await.is_err() {
                        break;
                    }
                }
            });
            near
        }

        pub(crate) fn knows(&self, me: &Fingerprint, other: &Fingerprint) -> bool {
            let routes = self.0.lock().unwrap();
            routes.get(&me.0).is_some_and(|r| r.0.contains(&other.0))
        }

        pub(crate) fn net(
            &self,
            identity: Identity,
            peers: &Peers,
            on_accept: impl Fn(Fingerprint, DuplexStream) + Send + Sync + 'static,
        ) -> Net {
            let control = Arc::new(RelayControl::new(Some(relay())));
            let links = Arc::new(RelayLinks::default());
            let (hub, me) = (self.clone(), identity.fingerprint().0);
            let (c, l, p) = (Arc::clone(&control), Arc::clone(&links), peers.clone());
            tokio::spawn(async move {
                let connect = move |_: Relay, fps: Vec<Fingerprint>| {
                    let io = hub.join(me, fps);
                    async move { Ok::<_, TransportError>(io) }
                };
                run_relay(&c, p, connect, l, on_accept, Config::default()).await;
            });
            Net {
                links,
                control,
                identity: Arc::new(identity),
                limits: FAST,
            }
        }
    }

    pub(crate) const FAST: Limits = Limits {
        wait: Duration::from_secs(3),
        reach: Duration::from_secs(2),
        exchange: Duration::from_secs(2),
        hello: Duration::from_millis(500),
        pause: Duration::from_millis(10),
    };

    fn relay() -> Relay {
        relay_input("relay.example:47400", &"ab".repeat(32)).unwrap()
    }

    pub(crate) fn peers() -> Peers {
        crate::transport::relay::tests::peers_of(&[])
    }

    enum Typing {
        Right,
        Wrong,
        Cancel,
        Never,
    }

    struct Old {
        typing: Typing,
        shown: Option<oneshot::Receiver<Code>>,
        seen: Vec<String>,
        matched: Option<Code>,
    }

    impl Old {
        fn new(typing: Typing, shown: oneshot::Receiver<Code>) -> Self {
            Self {
                typing,
                shown: Some(shown),
                seen: Vec::new(),
                matched: None,
            }
        }
    }

    impl Approver for Old {
        async fn typed(&mut self, peer: &str) -> Option<String> {
            self.seen.push(peer.to_owned());
            let code = self.shown.take().unwrap().await.unwrap().to_string();
            match self.typing {
                Typing::Right => Some(format!("{} {}", &code[..3], &code[3..])),
                Typing::Wrong => {
                    let last = if code.ends_with('0') { '1' } else { '0' };
                    Some(format!("{}{last}", &code[..5]))
                }
                Typing::Cancel => None,
                Typing::Never => std::future::pending().await,
            }
        }

        fn matched(&mut self, code: Code, _: &str) {
            self.matched = Some(code);
        }
    }

    struct New {
        accept: bool,
        show: Option<oneshot::Sender<Code>>,
        asked: Vec<(Code, String)>,
    }

    impl New {
        fn asked(accept: bool) -> (Self, oneshot::Receiver<Code>) {
            let (tx, rx) = oneshot::channel();
            let new = Self {
                accept,
                show: Some(tx),
                asked: Vec::new(),
            };
            (new, rx)
        }
    }

    impl Newcomer for New {
        fn show(&mut self, code: Code) {
            let _ = self.show.take().unwrap().send(code);
        }

        async fn accept(&mut self, code: Code, peer: &str) -> bool {
            self.asked.push((code, peer.to_owned()));
            self.accept
        }
    }

    struct Pair {
        hub: Hub,
        a: Net,
        n: Net,
        normal: Arc<AtomicUsize>,
    }

    fn pair() -> Pair {
        let hub = Hub::default();
        let normal = Arc::new(AtomicUsize::new(0));
        let c = Arc::clone(&normal);
        let count = move |_: Fingerprint, _: DuplexStream| {
            c.fetch_add(1, Ordering::SeqCst);
        };
        let a = hub.net(Identity::generate(), &peers(), |_, _| {});
        let n = hub.net(Identity::generate(), &peers(), count);
        Pair { hub, a, n, normal }
    }

    type Sides = (
        Result<String, String>,
        Result<(Fingerprint, String), &'static str>,
        Old,
        New,
    );

    async fn run(p: &Pair, typing: Typing, accept: bool) -> Sides {
        let (mut new, shown) = New::asked(accept);
        let mut old = Old::new(typing, shown);
        let (afp, nfp) = (p.a.identity.fingerprint(), p.n.identity.fingerprint());
        let (a, n) = tokio::join!(
            p.a.approve(nfp, "desk", &mut old, |_| Ok(())),
            p.n.wait(vec![afp], "laptop", &mut new)
        );
        (a, n, old, new)
    }

    #[tokio::test]
    async fn the_right_code_links_both_devices() {
        let p = pair();
        let (a, n, old, new) = run(&p, Typing::Right, true).await;
        assert_eq!(a, Ok("laptop".to_owned()));
        assert_eq!(n, Ok((p.a.identity.fingerprint(), "desk".to_owned())));
        assert_eq!(old.seen, ["laptop"]);
        assert_eq!(old.matched.unwrap(), new.asked[0].0);
        assert_eq!(p.normal.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn the_new_device_stays_until_its_answer_is_read() {
        let p = pair();
        let (mut new, shown) = New::asked(true);
        let nfp = p.n.identity.fingerprint();
        let listed = vec![p.a.identity.fingerprint()];
        let read = std::cell::Cell::new(false);
        let approver = async {
            let _visit = p.a.links.invite(&p.a.control, vec![nfp], None);
            let mut link = p.a.reach(nfp).await.unwrap();
            let (code, _) = open_code(&mut link, "desk").await.unwrap();
            assert_eq!(shown.await.unwrap(), code);
            say(&mut link, true).await.unwrap();
            sleep(Duration::from_millis(200)).await;
            assert_eq!(said(&mut link).await, Ok(true));
            read.set(true);
            hang_up(link, FAST.pause).await;
        };
        let joiner = async {
            let joined = p.n.wait(listed, "laptop", &mut new).await;
            assert!(read.get());
            joined
        };
        assert!(tokio::join!(approver, joiner).1.is_ok());
    }

    #[tokio::test]
    async fn a_lost_or_wrong_answer_ends_the_wait() {
        for wrong in [false, true] {
            let p = pair();
            let (mut new, _shown) = New::asked(true);
            let nfp = p.n.identity.fingerprint();
            let listed = vec![p.a.identity.fingerprint()];
            let approver = async {
                let _visit = p.a.links.invite(&p.a.control, vec![nfp], None);
                let mut link = p.a.reach(nfp).await.unwrap();
                open_code(&mut link, "desk").await.unwrap();
                if wrong {
                    let _ = write_msg(&mut link.stream, &Msg::Reveal { nonce: [0; 32] }).await;
                }
                hang_up(link, FAST.pause).await;
            };
            let (_, joined) = tokio::join!(approver, p.n.wait(listed, "laptop", &mut new));
            assert_eq!(joined, Err(BROKEN));
            assert!(new.asked.is_empty());
        }
    }

    #[tokio::test]
    async fn a_wrong_code_ends_it_and_the_new_device_is_not_asked() {
        let p = pair();
        let (a, n, old, new) = run(&p, Typing::Wrong, true).await;
        assert_eq!((a, n), (Err(WRONG_CODE.into()), Err(WRONG_CODE)));
        assert!(old.matched.is_none() && new.asked.is_empty());
    }

    #[tokio::test]
    async fn either_side_can_say_no() {
        let p = pair();
        let (a, n, _, new) = run(&p, Typing::Cancel, true).await;
        assert_eq!((a, n), (Err(REFUSED.into()), Err(WRONG_CODE)));
        assert!(new.asked.is_empty());
        let p = pair();
        let (a, n, ..) = run(&p, Typing::Right, false).await;
        assert_eq!((a, n), (Err(REFUSED.into()), Err(REFUSED)));
    }

    #[tokio::test]
    async fn a_code_nobody_types_times_out() {
        let p = pair();
        let (a, n, _, new) = run(&p, Typing::Never, true).await;
        assert_eq!(a, Err(TIMED_OUT.into()));
        assert!(n.is_err() && new.asked.is_empty());
    }

    #[tokio::test]
    async fn guests_leave_the_hello_after_the_attempt() {
        let p = pair();
        let (afp, nfp) = (p.a.identity.fingerprint(), p.n.identity.fingerprint());
        let (a, ..) = run(&p, Typing::Wrong, true).await;
        assert_eq!(a, Err(WRONG_CODE.into()));
        for _ in 0..200 {
            if !p.hub.knows(&afp, &nfp) && !p.hub.knows(&nfp, &afp) {
                return;
            }
            sleep(Duration::from_millis(10)).await;
        }
        panic!("still listed");
    }

    #[tokio::test]
    async fn a_device_that_does_not_wait_is_not_reached() {
        let p = pair();
        let (_new, shown) = New::asked(true);
        let mut old = Old::new(Typing::Right, shown);
        let nfp = p.n.identity.fingerprint();
        let got = p.a.approve(nfp, "desk", &mut old, |_| Ok(())).await;
        assert_eq!(got, Err(UNREACHED.into()));
        assert!(old.seen.is_empty());
        assert_eq!(p.normal.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn waiting_alone_expires() {
        let mut p = pair();
        p.n.limits.wait = Duration::from_millis(100);
        let (mut new, _shown) = New::asked(true);
        let listed = vec![p.a.identity.fingerprint()];
        assert_eq!(p.n.wait(listed, "laptop", &mut new).await, Err(EXPIRED));
    }

    #[tokio::test]
    async fn an_unlisted_device_cannot_use_the_wait() {
        let mut p = pair();
        p.n.limits.wait = Duration::from_millis(800);
        p.a.limits.reach = Duration::from_millis(600);
        let (mut new, shown) = New::asked(true);
        let mut old = Old::new(Typing::Right, shown);
        let other = Identity::generate().fingerprint();
        let nfp = p.n.identity.fingerprint();
        let (a, n) = tokio::join!(
            p.a.approve(nfp, "desk", &mut old, |_| Ok(())),
            p.n.wait(vec![other], "laptop", &mut new)
        );
        assert_eq!((a, n), (Err(UNREACHED.into()), Err(EXPIRED)));
    }

    #[tokio::test]
    async fn a_relay_in_the_middle_changes_the_code() {
        let (hub, evil) = (Hub::default(), Identity::generate());
        let evil_fp = evil.fingerprint();
        let a = hub.net(Identity::generate(), &peers(), |_, _| {});
        let n = hub.net(Identity::generate(), &peers(), |_, _| {});
        let near_new = hub.net(
            Identity::from_bytes(&evil.to_bytes()).unwrap(),
            &peers(),
            |_, _| {},
        );
        let (to_n, to_a) = (n.identity.fingerprint(), a.identity.fingerprint());
        let (mut new, shown) = New::asked(true);
        let (mut fake_new, fake_shown) = New::asked(true);
        let mut old = Old::new(Typing::Right, shown);
        let mut fake_old = Old::new(Typing::Right, fake_shown);
        let hub2 = Hub::default();
        let a2 = hub2.net(
            Identity::from_bytes(&a.identity.to_bytes()).unwrap(),
            &peers(),
            |_, _| {},
        );
        let near_old = hub2.net(evil, &peers(), |_, _| {});
        let evil_to_new = async {
            fake_old.shown = None;
            let _visit = near_new.links.invite(&near_new.control, vec![to_n], None);
            let mut link = near_new.reach(to_n).await.unwrap();
            let _ = open_code(&mut link, "desk").await;
            sleep(Duration::from_millis(500)).await;
        };
        let evil_to_old = near_old.wait(vec![to_a], "laptop", &mut fake_new);
        let (approved, joined, ..) = tokio::join!(
            a2.approve(evil_fp, "desk", &mut old, |_| Ok(())),
            n.wait(vec![evil_fp], "laptop", &mut new),
            evil_to_new,
            evil_to_old
        );
        assert_eq!(approved, Err(WRONG_CODE.into()));
        assert!(joined.is_err() && new.asked.is_empty());
    }
}
