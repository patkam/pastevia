pub mod client;

use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use tokio::time::{Instant, timeout};

use crate::settings::Relay;
use crate::transport::{Fingerprint, Peers};
use client::{
    ALREADY_IN, Client, Listed, LoginState, NO_ACCOUNT, NO_DEVICE, NO_LOGIN, OFFLINE, Overview,
    clean_name,
};

pub const UNAVAILABLE: &str = "account data unavailable";
pub const NOT_SAVED: &str = "account data not saved";
pub const BUSY: &str = "sign-in already running";
pub const NOT_IN: &str = "not signed in";
pub const NO_BROWSER: &str = "browser did not open";
pub const EXPIRED: &str = "sign-in expired";
pub const FAILED: &str = "sign-in failed";
pub const REMOVED: &str = "device removed from account";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    signed_in: bool,
    relay: Option<Relay>,
}

#[derive(Clone, Copy)]
pub struct Timing {
    pub poll: Duration,
    pub login: Duration,
    pub refresh: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            poll: Duration::from_secs(2),
            login: Duration::from_secs(300),
            refresh: Duration::from_secs(60),
        }
    }
}

pub struct Hooks {
    pub open: Box<dyn Fn(&str) -> bool + Send + Sync>,
    pub name: Box<dyn Fn() -> String + Send + Sync>,
    pub relay: Box<dyn Fn(Option<Relay>) + Send + Sync>,
}

#[derive(Clone, PartialEq, Eq)]
enum Phase {
    Out,
    Starting,
    Waiting { id: String, until: Instant },
    In,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Off,
    SignedOut,
    Waiting,
    SignedIn,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub own: bool,
    pub paired: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Status {
    pub state: State,
    pub devices: Vec<Member>,
    pub offline: bool,
    pub relay: bool,
    pub error: Option<String>,
}

struct Live {
    saved: Saved,
    phase: Phase,
    devices: Vec<Listed>,
    offline: bool,
    error: Option<String>,
    epoch: u64,
}

pub struct Account {
    client: Client,
    own: Fingerprint,
    peers: Peers,
    path: PathBuf,
    broken: bool,
    live: Mutex<Live>,
    wake: Notify,
    hooks: Hooks,
    timing: Timing,
}

fn load(path: &PathBuf) -> Option<Saved> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).ok(),
        Err(e) if e.kind() == ErrorKind::NotFound => Some(Saved::default()),
        Err(_) => None,
    }
}

pub fn off() -> Status {
    Status {
        state: State::Off,
        devices: Vec::new(),
        offline: false,
        relay: false,
        error: None,
    }
}

fn refusal(reason: &str) -> String {
    match reason {
        "denied" | "google" | "full" | "bound" | "storage" => format!("sign-in failed: {reason}"),
        _ => FAILED.to_owned(),
    }
}

impl Account {
    pub fn new(
        client: Client,
        own: Fingerprint,
        peers: Peers,
        path: PathBuf,
        hooks: Hooks,
        timing: Timing,
    ) -> Self {
        let saved = load(&path);
        let broken = saved.is_none();
        let saved = saved.unwrap_or_default();
        (hooks.relay)(saved.relay.clone());
        Self {
            client,
            own,
            peers,
            path,
            broken,
            live: Mutex::new(Live {
                phase: if saved.signed_in {
                    Phase::In
                } else {
                    Phase::Out
                },
                saved,
                devices: Vec::new(),
                offline: false,
                error: broken.then(|| UNAVAILABLE.to_owned()),
                epoch: 0,
            }),
            wake: Notify::new(),
            hooks,
            timing,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Live> {
        self.live.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn save(&self, live: &mut Live, next: Saved) -> Result<(), String> {
        if live.saved == next {
            return Ok(());
        }
        let tmp = self.path.with_extension("json.tmp");
        let json = serde_json::to_vec(&next).expect("account serializes");
        std::fs::write(&tmp, json)
            .and_then(|()| std::fs::rename(&tmp, &self.path))
            .map_err(|_| NOT_SAVED)?;
        let relay = (live.saved.relay != next.relay).then(|| next.relay.clone());
        live.saved = next;
        if let Some(relay) = relay {
            (self.hooks.relay)(relay);
        }
        Ok(())
    }

    fn enter(&self) -> Result<(), String> {
        let mut live = self.lock();
        let next = Saved {
            signed_in: true,
            ..live.saved.clone()
        };
        let saved = self.save(&mut live, next);
        live.phase = if saved.is_ok() { Phase::In } else { Phase::Out };
        live.error = saved.clone().err();
        live.devices.clear();
        live.epoch += 1;
        drop(live);
        self.wake.notify_one();
        saved
    }

    fn leave(&self, live: &mut Live, error: Option<&str>) -> Result<(), String> {
        let next = Saved {
            signed_in: false,
            relay: None,
        };
        self.save(live, next)?;
        live.phase = Phase::Out;
        live.devices.clear();
        live.offline = false;
        live.error = error.map(str::to_owned);
        live.epoch += 1;
        Ok(())
    }

    fn fail(&self, error: String) {
        let mut live = self.lock();
        live.phase = Phase::Out;
        live.error = Some(error);
    }

    fn starting(&self, epoch: u64) -> bool {
        let live = self.lock();
        live.phase == Phase::Starting && live.epoch == epoch
    }

    pub fn status(&self) -> Status {
        let live = self.lock();
        let state = match live.phase {
            Phase::Out => State::SignedOut,
            Phase::Starting | Phase::Waiting { .. } => State::Waiting,
            Phase::In => State::SignedIn,
        };
        Status {
            state,
            devices: live
                .devices
                .iter()
                .map(|d| Member {
                    id: d.fingerprint.device_id(),
                    name: d.name.clone(),
                    own: d.fingerprint == self.own,
                    paired: self.peers.contains(&d.fingerprint),
                })
                .collect(),
            offline: live.offline,
            relay: live.saved.relay.is_some(),
            error: live.error.clone(),
        }
    }

    pub async fn sign_in(&self) -> Result<(), String> {
        if self.broken {
            return Err(UNAVAILABLE.to_owned());
        }
        let epoch = {
            let mut live = self.lock();
            if live.phase != Phase::Out {
                return Err(BUSY.to_owned());
            }
            live.phase = Phase::Starting;
            live.error = None;
            live.offline = false;
            live.epoch += 1;
            live.epoch
        };
        let started = self.client.start_login(&(self.hooks.name)()).await;
        if !self.starting(epoch) {
            return Ok(());
        }
        let login = match started {
            Ok(login) => login,
            Err(e) if e == ALREADY_IN => return self.enter(),
            Err(e) => {
                self.fail(e.clone());
                return Err(e);
            }
        };
        self.lock().phase = Phase::Waiting {
            id: login.id,
            until: Instant::now() + self.timing.login,
        };
        if !(self.hooks.open)(&login.url) {
            self.fail(NO_BROWSER.to_owned());
            return Err(NO_BROWSER.to_owned());
        }
        self.wake.notify_one();
        Ok(())
    }

    pub fn cancel(&self) {
        let mut live = self.lock();
        if matches!(live.phase, Phase::Starting | Phase::Waiting { .. }) {
            live.phase = Phase::Out;
        }
    }

    pub fn relay(&self) -> Option<Relay> {
        self.lock().saved.relay.clone()
    }

    fn signed_in(&self) -> Result<(), String> {
        if self.lock().phase == Phase::In {
            Ok(())
        } else {
            Err(NOT_IN.to_owned())
        }
    }

    pub async fn sign_out(&self) -> Result<(), String> {
        self.signed_in()?;
        match self.client.remove(&self.own).await {
            Err(e) if e != NO_ACCOUNT && e != NO_DEVICE => Err(e),
            _ => self.leave(&mut self.lock(), None),
        }
    }

    pub async fn delete(&self) -> Result<(), String> {
        self.signed_in()?;
        match self.client.delete_account().await {
            Err(e) if e != NO_ACCOUNT => Err(e),
            _ => self.leave(&mut self.lock(), None),
        }
    }

    async fn poll(&self, id: &str, until: Instant) {
        let got = if Instant::now() >= until {
            Err(NO_LOGIN.to_owned())
        } else {
            self.client.login_state(id).await
        };
        let waiting = |p: &Phase| matches!(p, Phase::Waiting { id: now, .. } if now == id);
        if !waiting(&self.lock().phase) {
            return;
        }
        match got {
            Ok(LoginState::Pending) => {}
            Ok(LoginState::Done) => {
                let _ = self.enter();
            }
            Ok(LoginState::Failed(reason)) => self.fail(refusal(&reason)),
            Err(e) if e == OFFLINE => {}
            Err(e) if e == NO_LOGIN => self.fail(EXPIRED.to_owned()),
            Err(_) => self.fail(FAILED.to_owned()),
        }
    }

    async fn refresh(&self) {
        let epoch = self.lock().epoch;
        let got = self.client.overview().await;
        if let Some(name) = self.learn(epoch, got) {
            let _ = self.client.rename(&name).await;
        }
    }

    fn learn(&self, epoch: u64, got: Result<Overview, String>) -> Option<String> {
        let mut live = self.lock();
        if live.epoch != epoch {
            return None;
        }
        match got {
            Ok(seen) => {
                let name = clean_name(&(self.hooks.name)());
                let renamed = seen
                    .devices
                    .iter()
                    .any(|d| d.fingerprint == self.own && d.name != name);
                let next = Saved {
                    relay: Some(seen.relay),
                    ..live.saved.clone()
                };
                live.error = self.save(&mut live, next).err();
                live.devices = seen.devices;
                live.offline = false;
                return renamed.then_some(name);
            }
            Err(e) if e == NO_ACCOUNT => {
                if let Err(e) = self.leave(&mut live, Some(REMOVED)) {
                    live.error = Some(e);
                }
            }
            Err(_) => live.offline = true,
        }
        None
    }

    pub async fn run(&self) {
        loop {
            let phase = self.lock().phase.clone();
            let rest = match phase {
                Phase::Out | Phase::Starting => None,
                Phase::Waiting { id, until } => {
                    self.poll(&id, until).await;
                    Some(self.timing.poll)
                }
                Phase::In => {
                    self.refresh().await;
                    Some(self.timing.refresh)
                }
            };
            match rest {
                None => self.wake.notified().await,
                Some(rest) => {
                    let _ = timeout(rest, self.wake.notified()).await;
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::settings::relay_input;
    use crate::transport::tls::{Trust, Verifier};
    use crate::transport::{Identity, Peer};
    use client::{PROTOCOL, hex};
    use rcgen::generate_simple_self_signed;
    use rustls::client::WebPkiServerVerifier;
    use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
    use rustls::{RootCertStore, ServerConfig};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio_rustls::TlsAcceptor;

    const FAST: Timing = Timing {
        poll: Duration::from_millis(10),
        login: Duration::from_secs(5),
        refresh: Duration::from_millis(10),
    };
    const LOGIN: &str = "0123456789abcdef0123456789abcdef0123456789a";

    type Answer = (u16, String);
    type Script = Box<dyn Fn(&str, &str) -> Answer + Send>;

    pub(crate) struct Server {
        pub(crate) addr: String,
        roots: Arc<WebPkiServerVerifier>,
        script: Arc<Mutex<Script>>,
        pub(crate) calls: Arc<Mutex<Vec<(String, String)>>>,
    }

    fn acceptor() -> (TlsAcceptor, RootCertStore) {
        let own = generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
        let mut roots = RootCertStore::empty();
        roots.add(own.cert.der().clone()).unwrap();
        let key = PrivateKeyDer::from(PrivatePkcs8KeyDer::from(own.signing_key.serialize_der()));
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_client_cert_verifier(Arc::new(Verifier::new(Trust::Pairing)))
            .with_single_cert(vec![own.cert.der().clone()], key)
            .unwrap();
        (TlsAcceptor::from(Arc::new(config)), roots)
    }

    impl Server {
        pub(crate) async fn start(script: impl Fn(&str, &str) -> Answer + Send + 'static) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = format!("localhost:{}", listener.local_addr().unwrap().port());
            let (tls, roots) = acceptor();
            let script: Arc<Mutex<Script>> = Arc::new(Mutex::new(Box::new(script)));
            let calls: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
            let (s, c) = (Arc::clone(&script), Arc::clone(&calls));
            tokio::spawn(async move {
                while let Ok((tcp, _)) = listener.accept().await {
                    let Ok(mut io) = tls.accept(tcp).await else {
                        continue;
                    };
                    let (line, body) = request(&mut io).await;
                    c.lock().unwrap().push((line.clone(), body.clone()));
                    let (status, answer) = (s.lock().unwrap())(&line, &body);
                    let head = format!(
                        "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                        answer.len()
                    );
                    let _ = io.write_all(head.as_bytes()).await;
                    let _ = io.write_all(answer.as_bytes()).await;
                    let _ = io.shutdown().await;
                }
            });
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let roots = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
                .build()
                .unwrap();
            Self {
                addr,
                roots,
                script,
                calls,
            }
        }

        fn answer(&self, script: impl Fn(&str, &str) -> Answer + Send + 'static) {
            *self.script.lock().unwrap() = Box::new(script);
        }

        fn client(&self, id: &Identity) -> Client {
            Client::new(&self.addr, id, self.roots.clone()).unwrap()
        }

        fn count(&self, line: &str) -> usize {
            let calls = self.calls.lock().unwrap();
            calls.iter().filter(|(l, _)| l == line).count()
        }
    }

    async fn request(io: &mut (impl AsyncReadExt + Unpin)) -> (String, String) {
        let mut got = Vec::new();
        loop {
            let mut buf = [0; 1024];
            let n = io.read(&mut buf).await.unwrap_or(0);
            got.extend_from_slice(&buf[..n]);
            let text = String::from_utf8_lossy(&got).into_owned();
            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                let want = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length: "))
                    .map_or(0, |v| v.parse::<usize>().unwrap());
                if body.len() >= want {
                    let line = head.lines().next().unwrap();
                    let line = line.strip_suffix(" HTTP/1.1").unwrap().to_owned();
                    return (line, body.to_owned());
                }
            }
            if n == 0 {
                return (String::new(), String::new());
            }
        }
    }

    fn dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("pastevia-account-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn relay() -> Relay {
        relay_input("relay.example:47400", &"ab".repeat(32)).unwrap()
    }

    fn listing(devices: &[(Fingerprint, &str)]) -> String {
        let devices: Vec<_> = devices
            .iter()
            .map(|(fp, name)| serde_json::json!({"fp": hex(fp), "name": name, "created": 1}))
            .collect();
        serde_json::json!({"devices": devices, "relay": relay()}).to_string()
    }

    fn refuse(status: u16, code: &str) -> Answer {
        (status, serde_json::json!({ "error": code }).to_string())
    }

    fn started(addr: &str) -> Answer {
        let host = addr.split(':').next().unwrap();
        let url = format!("https://{host}/v1/login/{LOGIN}/go");
        (
            200,
            serde_json::json!({"id": LOGIN, "url": url}).to_string(),
        )
    }

    struct Rig {
        id: Identity,
        server: Server,
        account: Arc<Account>,
        relays: Arc<Mutex<Vec<Option<Relay>>>>,
        opened: Arc<Mutex<Vec<String>>>,
        browser: Arc<AtomicBool>,
        path: PathBuf,
        peers: Peers,
    }

    async fn rig_at(path: PathBuf, timing: Timing) -> Rig {
        let id = Identity::generate();
        let server = Server::start(|_, _| refuse(500, "internal")).await;
        let relays: Arc<Mutex<Vec<Option<Relay>>>> = Arc::default();
        let opened: Arc<Mutex<Vec<String>>> = Arc::default();
        let browser = Arc::new(AtomicBool::new(true));
        let (r, o, b) = (relays.clone(), opened.clone(), browser.clone());
        let peers = Peers::load(dir().join("peers.json")).unwrap();
        let hooks = Hooks {
            open: Box::new(move |url| {
                o.lock().unwrap().push(url.to_owned());
                b.load(Ordering::SeqCst)
            }),
            name: Box::new(|| "desk".to_owned()),
            relay: Box::new(move |relay| r.lock().unwrap().push(relay)),
        };
        let client = server.client(&id);
        let (own, file, pins) = (id.fingerprint(), path.clone(), peers.clone());
        let account = Arc::new(Account::new(client, own, pins, file, hooks, timing));
        Rig {
            id,
            server,
            account,
            relays,
            opened,
            browser,
            path,
            peers,
        }
    }

    async fn rig() -> Rig {
        rig_at(dir().join("account.json"), FAST).await
    }

    impl Rig {
        fn drive(&self) {
            let account = Arc::clone(&self.account);
            tokio::spawn(async move { account.run().await });
        }

        fn serve(&self, status: &'static str) {
            let (addr, own) = (self.server.addr.clone(), self.id.fingerprint());
            self.server.answer(move |line, _| {
                if line == "POST /v1/login" {
                    started(&addr)
                } else if line == "GET /v1/account" {
                    (200, listing(&[(own, "desk")]))
                } else if line.starts_with("GET /v1/login/") {
                    (200, status.to_owned())
                } else {
                    (204, String::new())
                }
            });
        }

        async fn until(&self, ok: impl Fn(&Status) -> bool) -> Status {
            for _ in 0..500 {
                let s = self.account.status();
                if ok(&s) {
                    return s;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("never matched: {:?}", self.account.status());
        }

        async fn joined(&self) {
            self.serve(r#"{"status":"done"}"#);
            self.drive();
            self.account.sign_in().await.unwrap();
            self.until(|s| !s.devices.is_empty()).await;
        }
    }

    #[tokio::test]
    async fn signing_in_opens_the_browser_and_takes_the_relay() {
        let r = rig().await;
        r.serve(r#"{"status":"pending"}"#);
        r.drive();
        r.account.sign_in().await.unwrap();
        assert_eq!(r.account.status().state, State::Waiting);
        assert_eq!(r.account.sign_in().await, Err(BUSY.to_owned()));
        r.serve(r#"{"status":"done"}"#);
        let s = r.until(|s| !s.devices.is_empty()).await;
        assert_eq!(s.state, State::SignedIn);
        assert!(s.relay && !s.offline && s.error.is_none());
        assert_eq!(
            s.devices,
            vec![Member {
                id: r.id.device_id(),
                name: "desk".into(),
                own: true,
                paired: false,
            }]
        );
        assert_eq!(
            *r.opened.lock().unwrap(),
            vec![format!("https://localhost/v1/login/{LOGIN}/go")]
        );
        assert_eq!(*r.relays.lock().unwrap(), vec![None, Some(relay())]);
        let calls = r.server.calls.lock().unwrap().clone();
        assert_eq!(calls[0].1, r#"{"name":"desk"}"#);
    }

    #[tokio::test]
    async fn listed_devices_are_not_trusted() {
        let r = rig().await;
        r.joined().await;
        let (known, stranger) = (Identity::generate(), Identity::generate());
        r.peers
            .add(Peer {
                fingerprint: known.fingerprint(),
                name: "known".into(),
                kind: crate::transport::Kind::App,
            })
            .unwrap();
        let body = listing(&[
            (r.id.fingerprint(), "desk"),
            (known.fingerprint(), "phone"),
            (stranger.fingerprint(), "Your\u{202e} iPhone"),
        ]);
        r.server.answer(move |_, _| (200, body.clone()));
        let s = r.until(|s| s.devices.len() == 3).await;
        let paired: Vec<bool> = s.devices.iter().map(|d| d.paired).collect();
        assert_eq!(paired, [false, true, false]);
        assert_eq!(s.devices[2].name, "Your iPhone");
        assert!(!r.peers.contains(&stranger.fingerprint()));
        assert_eq!(r.peers.list().len(), 1);
    }

    #[tokio::test]
    async fn a_restart_stays_signed_in() {
        let r = rig().await;
        r.joined().await;
        let again = rig_at(r.path.clone(), FAST).await;
        assert_eq!(again.account.status().state, State::SignedIn);
        assert_eq!(*again.relays.lock().unwrap(), vec![Some(relay())]);
    }

    #[tokio::test]
    async fn an_existing_registration_counts_as_signed_in() {
        let r = rig().await;
        r.server.answer(|_, _| refuse(409, ALREADY_IN));
        r.account.sign_in().await.unwrap();
        assert_eq!(r.account.status().state, State::SignedIn);
        assert!(r.opened.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_failed_login_says_why() {
        for (status, want) in [
            (
                r#"{"status":"failed","reason":"full"}"#,
                "sign-in failed: full",
            ),
            (r#"{"status":"failed","reason":"<b>"}"#, FAILED),
            (r#"{"status":"odd"}"#, FAILED),
        ] {
            let r = rig().await;
            r.serve(status);
            r.drive();
            r.account.sign_in().await.unwrap();
            let s = r.until(|s| s.state == State::SignedOut).await;
            assert_eq!(s.error.as_deref(), Some(want));
            assert!(!s.relay);
        }
    }

    #[tokio::test]
    async fn a_login_expires_here_or_on_the_server() {
        let short = Timing {
            login: Duration::from_millis(60),
            ..FAST
        };
        let r = rig_at(dir().join("account.json"), short).await;
        r.serve(r#"{"status":"pending"}"#);
        r.drive();
        r.account.sign_in().await.unwrap();
        let s = r.until(|s| s.state == State::SignedOut).await;
        assert_eq!(s.error.as_deref(), Some(EXPIRED));

        let r = rig().await;
        let addr = r.server.addr.clone();
        r.server.answer(move |line, _| {
            if line.starts_with("POST") {
                started(&addr)
            } else {
                refuse(404, NO_LOGIN)
            }
        });
        r.drive();
        r.account.sign_in().await.unwrap();
        let s = r.until(|s| s.state == State::SignedOut).await;
        assert_eq!(s.error.as_deref(), Some(EXPIRED));
    }

    #[tokio::test]
    async fn cancel_stops_waiting_and_a_late_finish_is_ignored() {
        let r = rig().await;
        r.serve(r#"{"status":"pending"}"#);
        r.drive();
        r.account.sign_in().await.unwrap();
        r.account.cancel();
        r.serve(r#"{"status":"done"}"#);
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(r.account.status().state, State::SignedOut);
        assert_eq!(r.account.sign_out().await, Err(NOT_IN.to_owned()));
        assert_eq!(r.account.delete().await, Err(NOT_IN.to_owned()));
        assert_eq!(r.server.count("GET /v1/account"), 0);
        r.account.cancel();
    }

    #[tokio::test]
    async fn cancel_while_starting_never_opens_the_browser() {
        let r = rig().await;
        let account = Arc::clone(&r.account);
        let addr = r.server.addr.clone();
        r.server.answer(move |_, _| {
            account.cancel();
            started(&addr)
        });
        assert_eq!(r.account.sign_in().await, Ok(()));
        assert_eq!(r.account.status().state, State::SignedOut);
        assert!(r.opened.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_missing_browser_ends_the_login() {
        let r = rig().await;
        r.serve(r#"{"status":"pending"}"#);
        r.browser.store(false, Ordering::SeqCst);
        assert_eq!(r.account.sign_in().await, Err(NO_BROWSER.to_owned()));
        assert_eq!(r.account.status().state, State::SignedOut);
    }

    #[tokio::test]
    async fn a_refused_start_is_reported() {
        let r = rig().await;
        r.server.answer(|_, _| refuse(429, "too-many-logins"));
        assert_eq!(r.account.sign_in().await, Err("too-many-logins".to_owned()));
        let s = r.account.status();
        assert_eq!(s.error.as_deref(), Some("too-many-logins"));
    }

    #[tokio::test]
    async fn an_unreachable_server_keeps_the_account() {
        let r = rig().await;
        r.joined().await;
        r.server.answer(|_, _| refuse(500, "internal"));
        let s = r.until(|s| s.offline).await;
        assert_eq!((s.state, s.devices.len()), (State::SignedIn, 1));
        assert_eq!(r.account.sign_out().await, Err("internal".to_owned()));
        assert_eq!(r.account.delete().await, Err("internal".to_owned()));
        assert_eq!(r.account.status().state, State::SignedIn);
        r.serve("");
        r.until(|s| !s.offline).await;
    }

    #[tokio::test]
    async fn signing_out_removes_this_device_and_the_relay() {
        let r = rig().await;
        r.joined().await;
        r.account.sign_out().await.unwrap();
        let s = r.account.status();
        assert_eq!((s.state, s.relay, s.error), (State::SignedOut, false, None));
        let path = format!("DELETE /v1/devices/{}", hex(&r.id.fingerprint()));
        assert_eq!(r.server.count(&path), 1);
        assert_eq!(r.relays.lock().unwrap().last(), Some(&None));
        let again = rig_at(r.path.clone(), FAST).await;
        assert_eq!(again.account.status().state, State::SignedOut);
    }

    #[tokio::test]
    async fn deleting_removes_the_whole_account() {
        let r = rig().await;
        r.joined().await;
        r.account.delete().await.unwrap();
        assert_eq!(r.server.count("DELETE /v1/account"), 1);
        assert_eq!(r.account.status().state, State::SignedOut);
    }

    #[tokio::test]
    async fn leaving_an_account_that_is_gone_succeeds() {
        for delete in [false, true] {
            let r = rig().await;
            r.server.answer(|_, _| refuse(409, ALREADY_IN));
            r.account.sign_in().await.unwrap();
            r.server.answer(|_, _| refuse(404, NO_ACCOUNT));
            if delete {
                r.account.delete().await.unwrap();
            } else {
                r.account.sign_out().await.unwrap();
            }
            assert_eq!(r.account.status().state, State::SignedOut);
        }
    }

    #[tokio::test]
    async fn a_removed_device_says_so_and_keeps_its_pins() {
        let r = rig().await;
        r.joined().await;
        let peer = Peer {
            fingerprint: Identity::generate().fingerprint(),
            name: "phone".into(),
            kind: crate::transport::Kind::App,
        };
        r.peers.add(peer.clone()).unwrap();
        r.server.answer(|_, _| refuse(404, NO_ACCOUNT));
        let s = r.until(|s| s.state == State::SignedOut).await;
        assert_eq!(s.error.as_deref(), Some(REMOVED));
        assert!(!s.relay);
        assert_eq!(r.peers.list(), vec![peer]);
    }

    #[tokio::test]
    async fn a_new_name_reaches_the_server() {
        let r = rig().await;
        r.joined().await;
        let own = r.id.fingerprint();
        r.server.answer(move |line, _| {
            if line == "GET /v1/account" {
                (200, listing(&[(own, "old")]))
            } else {
                (204, String::new())
            }
        });
        for _ in 0..500 {
            if r.server.count("PUT /v1/devices/self") > 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("never renamed");
    }

    #[tokio::test]
    async fn corrupt_data_blocks_signing_in() {
        let path = dir().join("account.json");
        std::fs::write(&path, r#"{"signed_in":true,"relay":null,"more":1}"#).unwrap();
        let r = rig_at(path.clone(), FAST).await;
        let s = r.account.status();
        assert_eq!(s.state, State::SignedOut);
        assert_eq!(s.error.as_deref(), Some(UNAVAILABLE));
        assert_eq!(r.account.sign_in().await, Err(UNAVAILABLE.to_owned()));
        assert!(std::fs::read_to_string(path).unwrap().contains("more"));
        let r = rig_at(dir(), FAST).await;
        assert_eq!(r.account.sign_in().await, Err(UNAVAILABLE.to_owned()));
    }

    #[tokio::test]
    async fn an_unwritable_folder_fails_the_sign_in() {
        let r = rig_at(dir().join("missing").join("account.json"), FAST).await;
        r.server.answer(|_, _| refuse(409, ALREADY_IN));
        assert_eq!(r.account.sign_in().await, Err(NOT_SAVED.to_owned()));
        let s = r.account.status();
        assert_eq!(s.state, State::SignedOut);
        assert_eq!(s.error.as_deref(), Some(NOT_SAVED));
    }

    #[test]
    fn status_reaches_the_window_in_camel_case() {
        assert_eq!(
            serde_json::to_string(&off()).unwrap(),
            r#"{"state":"off","devices":[],"offline":false,"relay":false,"error":null}"#
        );
        assert_eq!(
            serde_json::to_string(&State::SignedOut).unwrap(),
            r#""signedOut""#
        );
    }

    async fn asked(answer: Answer) -> (Server, Client) {
        let s = Server::start(move |_, _| answer.clone()).await;
        let c = s.client(&Identity::generate());
        (s, c)
    }

    #[tokio::test]
    async fn a_login_url_must_stay_on_the_server() {
        for (id, url) in [
            (LOGIN, format!("http://localhost/v1/login/{LOGIN}/go")),
            (LOGIN, format!("https://evil.example/v1/login/{LOGIN}/go")),
            (LOGIN, format!("https://localhost.evil/v1/login/{LOGIN}/go")),
            (LOGIN, format!("https://localhost:0/v1/login/{LOGIN}/go")),
            (LOGIN, format!("https://localhost@evil/v1/login/{LOGIN}/go")),
            (LOGIN, "https://localhost/v1/login/other/go".to_owned()),
            (LOGIN, "https://localhost".to_owned()),
            ("short", "https://localhost/v1/login/short/go".to_owned()),
            (
                "../../../../../../../x",
                "https://localhost/v1/login/../../../../../../../x/go".to_owned(),
            ),
        ] {
            let body = serde_json::json!({"id": id, "url": url}).to_string();
            let (_s, c) = asked((200, body)).await;
            assert_eq!(c.start_login("a").await, Err(PROTOCOL.to_owned()), "{url}");
        }
        let url = format!("https://localhost:8443/v1/login/{LOGIN}/go");
        let (_s, c) = asked((
            200,
            serde_json::json!({"id": LOGIN, "url": url}).to_string(),
        ))
        .await;
        assert_eq!(c.start_login("a").await.unwrap().url, url);
    }

    #[tokio::test]
    async fn a_wrong_account_answer_is_refused() {
        let fp = Identity::generate().fingerprint();
        let good = listing(&[(fp, "a")]);
        let many: Vec<_> = (0..65).map(|_| (fp, "a")).collect();
        for body in [
            "not json".to_owned(),
            good.replace(&hex(&fp), "abc"),
            good.replace(&hex(&fp), &"G".repeat(64)),
            good.replace("relay.example:47400", "relay"),
            good.replace(&"ab".repeat(32), "ab"),
            listing(&many),
        ] {
            let (_s, c) = asked((200, body)).await;
            assert_eq!(c.overview().await, Err(PROTOCOL.to_owned()));
        }
        let (_s, c) = asked((200, good)).await;
        assert_eq!(c.overview().await.unwrap().devices[0].fingerprint, fp);
    }

    #[tokio::test]
    async fn an_oversized_answer_is_dropped() {
        let (_s, c) = asked((200, "x".repeat(70_000))).await;
        assert_eq!(c.login_state(LOGIN).await, Err(OFFLINE.to_owned()));
        let (_s, c) = asked((200, r#"{"status":"pending"}"#.to_owned())).await;
        assert_eq!(c.login_state(LOGIN).await, Ok(LoginState::Pending));
        let (_s, c) = asked((502, "<html>".to_owned())).await;
        assert_eq!(c.login_state(LOGIN).await, Err(PROTOCOL.to_owned()));
    }

    #[tokio::test]
    async fn another_certificate_is_refused() {
        let (real, fake) = (
            Server::start(|_, _| (204, String::new())).await,
            Server::start(|_, _| (204, String::new())).await,
        );
        let id = Identity::generate();
        let c = Client::new(&fake.addr, &id, real.roots.clone()).unwrap();
        assert_eq!(c.delete_account().await, Err(OFFLINE.to_owned()));
        assert!(fake.calls.lock().unwrap().is_empty());
        assert_eq!(real.client(&id).delete_account().await, Ok(()));
    }

    #[test]
    fn an_address_needs_a_host_and_port() {
        let id = Identity::generate();
        let (_, roots) = acceptor();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let roots = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
            .build()
            .unwrap();
        for addr in ["localhost", "", " :1", "a b:1"] {
            assert!(Client::new(addr, &id, roots.clone()).is_none(), "{addr}");
        }
        assert!(Client::new("account.example:47402", &id, roots).is_some());
    }

    #[test]
    fn names_are_cleaned_for_the_server() {
        assert_eq!(clean_name("  a\tb\u{202e}\n "), "a b");
        assert_eq!(clean_name(" \u{200b} "), "Pastevia");
        assert_eq!(clean_name(&"ก".repeat(70)), "ก".repeat(64));
    }

    #[tokio::test]
    #[ignore = "needs a running account server (PASTEVIA_TEST_*)"]
    async fn through_running_account_server() {
        let var = |name: &str| std::env::var(format!("PASTEVIA_TEST_{name}")).unwrap();
        let der = std::fs::read(var("CERT")).unwrap();
        let mut roots = RootCertStore::empty();
        roots.add(der.into()).unwrap();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let roots = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
            .build()
            .unwrap();
        let id = Identity::generate();
        let c = Client::new(&var("SERVER"), &id, roots).unwrap();
        let login = c.start_login("desk").await.unwrap();
        assert_eq!(c.login_state(&login.id).await, Ok(LoginState::Pending));
        assert_eq!(c.login_state(LOGIN).await, Err(NO_LOGIN.to_owned()));
        assert_eq!(c.overview().await, Err(NO_ACCOUNT.to_owned()));
        let own = hex(&id.fingerprint());
        let db = rusqlite::Connection::open(var("DB")).unwrap();
        db.execute(
            "INSERT INTO accounts (google_sub, created) VALUES (?1, 1)",
            [&own],
        )
        .unwrap();
        db.execute(
            "INSERT INTO devices (fp, account_id, name, created, last_seen) VALUES (?1, ?2, 'desk', 1, 1)",
            rusqlite::params![own, db.last_insert_rowid()],
        )
        .unwrap();
        assert_eq!(c.start_login("desk").await, Err(ALREADY_IN.to_owned()));
        c.rename("โต๊ะ").await.unwrap();
        let seen = c.overview().await.unwrap();
        assert_eq!(seen.devices[0].name, "โต๊ะ");
        assert_eq!(seen.devices[0].fingerprint, id.fingerprint());
        let stranger = Identity::generate().fingerprint();
        assert_eq!(c.remove(&stranger).await, Err(NO_DEVICE.to_owned()));
        c.remove(&id.fingerprint()).await.unwrap();
        assert_eq!(c.overview().await, Err(NO_ACCOUNT.to_owned()));
        assert_eq!(c.delete_account().await, Err(NO_ACCOUNT.to_owned()));
    }
}
