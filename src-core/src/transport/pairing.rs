use std::fmt;
use std::net::SocketAddr;
use std::time::Duration;

use ring::digest::{SHA256, digest};
use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::time::timeout;

use super::{
    Config, Fingerprint, Identity, PairingLink, PairingListener, Peer, Peers, TransportError,
    dial_pairing,
};
pub use pastevia_proto::pairing::PairError;
use pastevia_proto::pairing::{Msg, checked, read_msg, write_msg};

pub const PAIR_ARM_LIFETIME: Duration = Duration::from_secs(120);
pub const PAIR_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Code(u32);

impl Code {
    pub(crate) fn typed(self, text: &str) -> bool {
        let digits: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        digits.len() == 6
            && digits.bytes().all(|b| b.is_ascii_digit())
            && digits.parse::<u32>().is_ok_and(|n| n == self.0)
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:06}", self.0)
    }
}

impl fmt::Debug for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Code(..)")
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct QrSecret([u8; 32]);

impl QrSecret {
    pub fn generate() -> Result<Self, PairError> {
        nonce().map(Self)
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Debug for QrSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("QrSecret(..)")
    }
}

#[allow(async_fn_in_trait)]
pub trait Confirm {
    async fn confirm(&mut self, code: Option<Code>, peer_name: &str) -> bool;
}

fn sha256(label: &[u8], parts: &[&[u8; 32]]) -> [u8; 32] {
    let mut input = label.to_vec();
    for p in parts {
        input.extend_from_slice(*p);
    }
    digest(&SHA256, &input)
        .as_ref()
        .try_into()
        .expect("SHA-256 is 32 bytes")
}

const PROOF_LABEL: &[u8] = b"pastevia-pair-qr-v1";

fn proof_input(binding: &[u8; 32]) -> Vec<u8> {
    let mut input = PROOF_LABEL.to_vec();
    input.extend_from_slice(binding);
    input
}

fn proof(secret: &QrSecret, binding: &[u8; 32]) -> [u8; 32] {
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.bytes());
    hmac::sign(&key, &proof_input(binding))
        .as_ref()
        .try_into()
        .expect("HMAC-SHA256 is 32 bytes")
}

fn proof_ok(secret: &QrSecret, binding: &[u8; 32], mac: &[u8; 32]) -> bool {
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.bytes());
    hmac::verify(&key, &proof_input(binding), mac).is_ok()
}

fn commit(binding: &[u8; 32], nonce: &[u8; 32]) -> [u8; 32] {
    sha256(b"pastevia-pair-commit-v1", &[binding, nonce])
}

fn code(binding: &[u8; 32], ni: &[u8; 32], nr: &[u8; 32]) -> Code {
    let h = sha256(b"pastevia-pair-code-v1", &[binding, ni, nr]);
    let n = u64::from_be_bytes(h[..8].try_into().expect("8 bytes"));
    Code(u32::try_from(n % 1_000_000).expect("below 10^6"))
}

fn nonce() -> Result<[u8; 32], PairError> {
    let mut n = [0; 32];
    SystemRandom::new()
        .fill(&mut n)
        .map_err(|_| PairError::Transport(TransportError::Io))?;
    Ok(n)
}

pub async fn wait(
    listener: PairingListener,
    name: &str,
    confirm: &mut impl Confirm,
    peers: &Peers,
    cfg: &Config,
) -> Result<Peer, PairError> {
    wait_within(
        listener,
        name,
        None,
        confirm,
        peers,
        cfg,
        PAIR_ARM_LIFETIME,
        PAIR_TIMEOUT,
    )
    .await
}

pub async fn connect(
    addr: SocketAddr,
    identity: &Identity,
    name: &str,
    confirm: &mut impl Confirm,
    peers: &Peers,
    cfg: &Config,
) -> Result<Peer, PairError> {
    let mut link = dial_pairing(addr, identity, cfg)
        .await
        .map_err(PairError::Transport)?;
    let exchange = initiate(&mut link, name, confirm, peers);
    timeout(PAIR_TIMEOUT, exchange)
        .await
        .unwrap_or(Err(PairError::Timeout))
}

pub async fn wait_qr(
    listener: PairingListener,
    name: &str,
    secret: &QrSecret,
    confirm: &mut impl Confirm,
    peers: &Peers,
    cfg: &Config,
) -> Result<Peer, PairError> {
    wait_within(
        listener,
        name,
        Some(secret),
        confirm,
        peers,
        cfg,
        PAIR_ARM_LIFETIME,
        PAIR_TIMEOUT,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn connect_qr(
    addr: SocketAddr,
    identity: &Identity,
    name: &str,
    expect: Fingerprint,
    secret: &QrSecret,
    confirm: &mut impl Confirm,
    peers: &Peers,
    cfg: &Config,
) -> Result<Peer, PairError> {
    let mut link = dial_pairing(addr, identity, cfg)
        .await
        .map_err(PairError::Transport)?;
    if link.peer_fingerprint() != expect {
        return Err(PairError::Mismatch);
    }
    let exchange = initiate_qr(&mut link, name, secret, confirm, peers);
    timeout(PAIR_TIMEOUT, exchange)
        .await
        .unwrap_or(Err(PairError::Timeout))
}

async fn initiate_qr(
    link: &mut PairingLink,
    name: &str,
    secret: &QrSecret,
    confirm: &mut impl Confirm,
    peers: &Peers,
) -> Result<Peer, PairError> {
    let mac = proof(secret, &link.channel_binding());
    let hello = Msg::Proof {
        name: name.to_owned(),
        mac,
    };
    write_msg(&mut link.stream, &hello).await?;
    let Msg::Ready { name: peer } = read_msg(&mut link.stream).await? else {
        return Err(PairError::Protocol);
    };
    let peer = checked(peer)?;
    finish(link, None, peer, confirm, peers).await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn wait_within(
    listener: PairingListener,
    name: &str,
    qr: Option<&QrSecret>,
    confirm: &mut impl Confirm,
    peers: &Peers,
    cfg: &Config,
    arm: Duration,
    limit: Duration,
) -> Result<Peer, PairError> {
    let mut link = accept_one(listener, cfg, arm).await?;
    let exchange = respond(&mut link, name, qr, confirm, peers);
    timeout(limit, exchange)
        .await
        .unwrap_or(Err(PairError::Timeout))
}

async fn accept_one(
    listener: PairingListener,
    cfg: &Config,
    arm: Duration,
) -> Result<PairingLink, PairError> {
    let first = async {
        loop {
            if let Ok(link) = listener.accept(cfg).await {
                return link;
            }
        }
    };
    timeout(arm, first).await.map_err(|_| PairError::Expired)
}

pub(crate) async fn open_code<S: AsyncRead + AsyncWrite + Unpin>(
    link: &mut PairingLink<S>,
    name: &str,
) -> Result<(Code, String), PairError> {
    let binding = link.channel_binding();
    let ni = nonce()?;
    let hello = Msg::Hello {
        name: name.to_owned(),
        commit: commit(&binding, &ni),
    };
    write_msg(&mut link.stream, &hello).await?;
    let Msg::Nonce {
        name: peer,
        nonce: nr,
    } = read_msg(&mut link.stream).await?
    else {
        return Err(PairError::Protocol);
    };
    let peer = checked(peer)?;
    write_msg(&mut link.stream, &Msg::Reveal { nonce: ni }).await?;
    Ok((code(&binding, &ni, &nr), peer))
}

async fn initiate(
    link: &mut PairingLink,
    name: &str,
    confirm: &mut impl Confirm,
    peers: &Peers,
) -> Result<Peer, PairError> {
    let (code, peer) = open_code(link, name).await?;
    finish(link, Some(code), peer, confirm, peers).await
}

async fn respond(
    link: &mut PairingLink,
    name: &str,
    qr: Option<&QrSecret>,
    confirm: &mut impl Confirm,
    peers: &Peers,
) -> Result<Peer, PairError> {
    let binding = link.channel_binding();
    let (peer, c) = match read_msg(&mut link.stream).await? {
        Msg::Hello { name, commit } => (name, commit),
        Msg::Proof { name: peer, mac } => {
            let secret = qr.ok_or(PairError::Protocol)?;
            if !proof_ok(secret, &binding, &mac) {
                return Err(PairError::Protocol);
            }
            let peer = checked(peer)?;
            let ready = Msg::Ready {
                name: name.to_owned(),
            };
            write_msg(&mut link.stream, &ready).await?;
            return finish(link, None, peer, confirm, peers).await;
        }
        _ => return Err(PairError::Protocol),
    };
    let (code, peer) = answer_code(link, name, peer, c).await?;
    finish(link, Some(code), peer, confirm, peers).await
}

pub(crate) async fn respond_code<S: AsyncRead + AsyncWrite + Unpin>(
    link: &mut PairingLink<S>,
    name: &str,
) -> Result<(Code, String), PairError> {
    match read_msg(&mut link.stream).await? {
        Msg::Hello { name: peer, commit } => answer_code(link, name, peer, commit).await,
        _ => Err(PairError::Protocol),
    }
}

async fn answer_code<S: AsyncRead + AsyncWrite + Unpin>(
    link: &mut PairingLink<S>,
    name: &str,
    peer: String,
    c: [u8; 32],
) -> Result<(Code, String), PairError> {
    let binding = link.channel_binding();
    let peer = checked(peer)?;
    let nr = nonce()?;
    let reply = Msg::Nonce {
        name: name.to_owned(),
        nonce: nr,
    };
    write_msg(&mut link.stream, &reply).await?;
    let Msg::Reveal { nonce: ni } = read_msg(&mut link.stream).await? else {
        return Err(PairError::Protocol);
    };
    if commit(&binding, &ni) != c {
        return Err(PairError::Protocol);
    }
    Ok((code(&binding, &ni, &nr), peer))
}

async fn finish(
    link: &mut PairingLink,
    code: Option<Code>,
    peer_name: String,
    confirm: &mut impl Confirm,
    peers: &Peers,
) -> Result<Peer, PairError> {
    let peer = Peer {
        fingerprint: link.peer_fingerprint(),
        name: peer_name,
        kind: crate::transport::Kind::App,
        origin: crate::transport::Origin::Lan,
    };
    let accepted = confirm.confirm(code, &peer.name).await;
    let paired_before = peers.contains(&peer.fingerprint);
    if accepted && peers.check_writable().is_err() {
        let no = Msg::Confirm { accepted: false };
        if write_msg(&mut link.stream, &no).await.is_ok() {
            let _ = read_msg(&mut link.stream).await;
        }
        return Err(PairError::Store);
    }
    write_msg(&mut link.stream, &Msg::Confirm { accepted }).await?;
    let Msg::Confirm { accepted: theirs } = read_msg(&mut link.stream).await? else {
        return Err(PairError::Protocol);
    };
    if !(accepted && theirs) {
        return Err(PairError::Rejected);
    }
    let pinned = if paired_before {
        peers.replace(peer.clone())
    } else {
        peers.add(peer.clone()).map(|()| true)
    };
    match pinned {
        Ok(true) => Ok(peer),
        Ok(false) => Err(PairError::Rejected),
        Err(_) => Err(PairError::Store),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::valid_name;
    use std::path::PathBuf;
    use tokio::io::AsyncWriteExt;

    const SHORT: Duration = Duration::from_millis(500);

    struct Mock {
        answer: bool,
        codes: Vec<Option<Code>>,
    }

    impl Mock {
        fn new(answer: bool) -> Self {
            Self {
                answer,
                codes: Vec::new(),
            }
        }
    }

    impl Confirm for Mock {
        async fn confirm(&mut self, code: Option<Code>, peer_name: &str) -> bool {
            assert!(valid_name(peer_name));
            self.codes.push(code);
            self.answer
        }
    }

    fn dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("pastevia-pair-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn store() -> Peers {
        Peers::load(dir().join("peers.json")).unwrap()
    }

    fn local() -> SocketAddr {
        "127.0.0.1:0".parse().unwrap()
    }

    async fn armed() -> (Identity, PairingListener, SocketAddr) {
        let id = Identity::generate();
        let l = PairingListener::bind(local(), &id).await.unwrap();
        let addr = l.local_addr();
        (id, l, addr)
    }

    async fn raw_client(addr: SocketAddr) -> PairingLink {
        dial_pairing(addr, &Identity::generate(), &Config::default())
            .await
            .unwrap()
    }

    async fn wait_short(l: PairingListener, m: &mut Mock, p: &Peers) -> Result<Peer, PairError> {
        wait_within(l, "responder", None, m, p, &Config::default(), SHORT, SHORT).await
    }

    #[test]
    fn code_matches_fixed_vectors() {
        assert_eq!(code(&[0; 32], &[0; 32], &[0; 32]), Code(665_158));
        assert_eq!(code(&[1; 32], &[2; 32], &[3; 32]), Code(477_247));
        assert_eq!(commit(&[1; 32], &[2; 32])[..4], [0xb4, 0x31, 0xad, 0xfb]);
        assert_eq!(format!("{}", Code(42)), "000042");
        assert_eq!(format!("{:?}", Code(42)), "Code(..)");
    }

    #[tokio::test]
    async fn honest_pair_pins_both() {
        let (b, l, addr) = armed().await;
        let a = Identity::generate();
        let (pa, pb) = (store(), store());
        let (mut ma, mut mb) = (Mock::new(true), Mock::new(true));
        let cfg = Config::default();
        let (ra, rb) = tokio::join!(
            connect(addr, &a, "laptop", &mut ma, &pa, &cfg),
            wait(l, "desktop", &mut mb, &pb, &cfg)
        );
        assert_eq!(ra.unwrap().name, "desktop");
        assert_eq!(rb.unwrap().name, "laptop");
        assert_eq!(ma.codes, mb.codes);
        assert_eq!(ma.codes.len(), 1);
        assert!(ma.codes[0].is_some());
        assert!(pa.contains(&b.fingerprint()));
        assert!(pb.contains(&a.fingerprint()));
    }

    fn secret(b: u8) -> QrSecret {
        QrSecret::from_bytes([b; 32])
    }

    async fn qr_pair(
        expect: Option<Fingerprint>,
        dialer_secret: &QrSecret,
        armed_secret: Option<&QrSecret>,
        answer: bool,
    ) -> (
        Result<Peer, PairError>,
        Result<Peer, PairError>,
        Mock,
        Mock,
        Peers,
        Peers,
    ) {
        let (b, l, addr) = armed().await;
        let a = Identity::generate();
        let (pa, pb) = (store(), store());
        let (mut ma, mut mb) = (Mock::new(true), Mock::new(answer));
        let cfg = Config::default();
        let expect = expect.unwrap_or_else(|| b.fingerprint());
        let (ra, rb) = tokio::join!(
            connect_qr(
                addr,
                &a,
                "iphone",
                expect,
                dialer_secret,
                &mut ma,
                &pa,
                &cfg
            ),
            wait_within(l, "desktop", armed_secret, &mut mb, &pb, &cfg, SHORT, SHORT)
        );
        (ra, rb, ma, mb, pa, pb)
    }

    #[tokio::test]
    async fn qr_pair_pins_both_without_a_code() {
        let s = secret(9);
        let (ra, rb, ma, mb, pa, pb) = qr_pair(None, &s, Some(&s), true).await;
        let (ra, rb) = (ra.unwrap(), rb.unwrap());
        assert_eq!(ra.name, "desktop");
        assert_eq!(rb.name, "iphone");
        assert_eq!(ma.codes, [None]);
        assert_eq!(mb.codes, [None]);
        assert!(pa.contains(&ra.fingerprint));
        assert!(pb.contains(&rb.fingerprint));
    }

    #[tokio::test]
    async fn qr_wrong_fingerprint_stops_before_any_message() {
        let s = secret(9);
        let (ra, rb, ma, mb, pa, pb) =
            qr_pair(Some(Fingerprint([0; 32])), &s, Some(&s), true).await;
        assert_eq!(ra.err(), Some(PairError::Mismatch));
        assert!(rb.is_err());
        assert!(ma.codes.is_empty() && mb.codes.is_empty());
        assert!(pa.list().is_empty() && pb.list().is_empty());
    }

    #[tokio::test]
    async fn qr_wrong_secret_is_refused() {
        let (ra, rb, ma, mb, pa, pb) = qr_pair(None, &secret(1), Some(&secret(2)), true).await;
        assert!(ra.is_err());
        assert_eq!(rb.err(), Some(PairError::Protocol));
        assert!(ma.codes.is_empty() && mb.codes.is_empty());
        assert!(pa.list().is_empty() && pb.list().is_empty());
    }

    #[tokio::test]
    async fn qr_proof_without_an_armed_secret_is_refused() {
        let (ra, rb, _, mb, pa, pb) = qr_pair(None, &secret(1), None, true).await;
        assert!(ra.is_err());
        assert_eq!(rb.err(), Some(PairError::Protocol));
        assert!(mb.codes.is_empty());
        assert!(pa.list().is_empty() && pb.list().is_empty());
    }

    #[tokio::test]
    async fn qr_reject_pins_neither() {
        let s = secret(9);
        let (ra, rb, _, mb, pa, pb) = qr_pair(None, &s, Some(&s), false).await;
        assert_eq!(ra.err(), Some(PairError::Rejected));
        assert_eq!(rb.err(), Some(PairError::Rejected));
        assert_eq!(mb.codes, [None]);
        assert!(pa.list().is_empty() && pb.list().is_empty());
    }

    #[tokio::test]
    async fn code_hello_still_works_on_a_qr_arming() {
        let (b, l, addr) = armed().await;
        let a = Identity::generate();
        let (pa, pb) = (store(), store());
        let (mut ma, mut mb) = (Mock::new(true), Mock::new(true));
        let cfg = Config::default();
        let s = secret(9);
        let (ra, rb) = tokio::join!(
            connect(addr, &a, "laptop", &mut ma, &pa, &cfg),
            wait_within(l, "desktop", Some(&s), &mut mb, &pb, &cfg, SHORT, SHORT)
        );
        assert!(ra.is_ok() && rb.is_ok());
        assert!(mb.codes[0].is_some());
        assert!(pa.contains(&b.fingerprint()));
    }

    #[test]
    fn qr_secret_is_random_and_hidden() {
        let (x, y) = (QrSecret::generate().unwrap(), QrSecret::generate().unwrap());
        assert_ne!(x, y);
        assert_eq!(format!("{x:?}"), "QrSecret(..)");
        assert_eq!(QrSecret::from_bytes([3; 32]).bytes(), &[3; 32]);
    }

    #[test]
    fn proof_is_bound_to_secret_and_channel() {
        let p = proof(&secret(1), &[2; 32]);
        assert_eq!(p, proof(&secret(1), &[2; 32]));
        assert_ne!(p, proof(&secret(1), &[3; 32]));
        assert_ne!(p, proof(&secret(4), &[2; 32]));
        assert!(proof_ok(&secret(1), &[2; 32], &p));
        assert!(!proof_ok(&secret(1), &[3; 32], &p));
    }

    #[tokio::test]
    async fn one_reject_pins_neither() {
        let (_, l, addr) = armed().await;
        let (pa, pb) = (store(), store());
        let (mut ma, mut mb) = (Mock::new(true), Mock::new(false));
        let cfg = Config::default();
        let ida = Identity::generate();
        let (ra, rb) = tokio::join!(
            connect(addr, &ida, "a", &mut ma, &pa, &cfg),
            wait(l, "b", &mut mb, &pb, &cfg)
        );
        assert_eq!(ra.err(), Some(PairError::Rejected));
        assert_eq!(rb.err(), Some(PairError::Rejected));
        assert!(pa.list().is_empty());
        assert!(pb.list().is_empty());
    }

    #[tokio::test]
    async fn store_failure_sends_reject() {
        let (_, l, addr) = armed().await;
        let broken = Peers::load(dir().join("missing").join("peers.json")).unwrap();
        let pb = store();
        let (mut ma, mut mb) = (Mock::new(true), Mock::new(true));
        let cfg = Config::default();
        let ida = Identity::generate();
        let (ra, rb) = tokio::join!(
            connect(addr, &ida, "a", &mut ma, &broken, &cfg),
            wait(l, "b", &mut mb, &pb, &cfg)
        );
        assert_eq!(ra.err(), Some(PairError::Store));
        assert_eq!(rb.err(), Some(PairError::Rejected));
        assert!(pb.list().is_empty());
    }

    #[tokio::test]
    async fn repair_rejected_keeps_old_pin() {
        let (b, l, addr) = armed().await;
        let a = Identity::generate();
        let pa = store();
        pa.add(Peer {
            fingerprint: b.fingerprint(),
            name: "old".to_owned(),
            kind: crate::transport::Kind::App,
            origin: crate::transport::Origin::Lan,
        })
        .unwrap();
        let (mut ma, mut mb) = (Mock::new(true), Mock::new(false));
        let cfg = Config::default();
        let pb = store();
        let (ra, _) = tokio::join!(
            connect(addr, &a, "a", &mut ma, &pa, &cfg),
            wait(l, "b", &mut mb, &pb, &cfg)
        );
        assert_eq!(ra.err(), Some(PairError::Rejected));
        assert!(pa.contains(&b.fingerprint()));
    }

    struct RevokeThenAccept<'a>(&'a Peers, Fingerprint);

    impl Confirm for RevokeThenAccept<'_> {
        async fn confirm(&mut self, _: Option<Code>, _: &str) -> bool {
            self.0.revoke(&self.1).unwrap();
            true
        }
    }

    #[tokio::test]
    async fn revoke_during_repair_then_reject_leaves_no_pin() {
        let (b, l, addr) = armed().await;
        let a = Identity::generate();
        let (pa, pb) = (store(), store());
        pa.add(Peer {
            fingerprint: b.fingerprint(),
            name: "old".to_owned(),
            kind: crate::transport::Kind::App,
            origin: crate::transport::Origin::Lan,
        })
        .unwrap();
        let mut ma = RevokeThenAccept(&pa, b.fingerprint());
        let mut mb = Mock::new(false);
        let cfg = Config::default();
        let (ra, _) = tokio::join!(
            connect(addr, &a, "a", &mut ma, &pa, &cfg),
            wait(l, "b", &mut mb, &pb, &cfg)
        );
        assert_eq!(ra.err(), Some(PairError::Rejected));
        assert!(pa.list().is_empty());
    }

    struct AfterTheOther<F>(F);

    impl<F: FnMut()> Confirm for AfterTheOther<F> {
        async fn confirm(&mut self, _: Option<Code>, _: &str) -> bool {
            tokio::time::sleep(Duration::from_millis(200)).await;
            (self.0)();
            true
        }
    }

    #[tokio::test]
    async fn device_is_pinned_only_after_the_other_side_confirms() {
        let (b, l, addr) = armed().await;
        let a = Identity::generate();
        let path = dir().join("peers.json");
        let (pa, pb) = (Peers::load(path.clone()).unwrap(), store());
        let mut seen = None;
        let mut mb = AfterTheOther(|| {
            seen = Some((pa.list(), Peers::load(path.clone()).unwrap().list()));
        });
        let cfg = Config::default();
        let mut ma = Mock::new(true);
        let (ra, rb) = tokio::join!(
            connect(addr, &a, "a", &mut ma, &pa, &cfg),
            wait(l, "b", &mut mb, &pb, &cfg)
        );
        assert!(ra.is_ok() && rb.is_ok());
        assert_eq!(seen, Some((Vec::new(), Vec::new())));
        assert!(Peers::load(path).unwrap().contains(&b.fingerprint()));
        assert!(pb.contains(&a.fingerprint()));
    }

    #[tokio::test]
    async fn pairing_dropped_before_the_other_side_confirms_leaves_no_pin() {
        let (_, l, addr) = armed().await;
        let a = Identity::generate();
        let (pa, pb) = (store(), store());
        let (mut ma, mut mb) = (Mock::new(true), AfterTheOther(|| {}));
        let cfg = Config::default();
        let closing = timeout(
            Duration::from_millis(100),
            connect(addr, &a, "a", &mut ma, &pa, &cfg),
        );
        let (closed, _) = tokio::join!(closing, wait(l, "b", &mut mb, &pb, &cfg));
        assert!(closed.is_err());
        assert_eq!(ma.codes.len(), 1);
        assert!(pa.list().is_empty());
    }

    #[tokio::test]
    async fn revoke_after_accepting_a_repair_leaves_no_pin() {
        let (b, l, addr) = armed().await;
        let a = Identity::generate();
        let (pa, pb) = (store(), store());
        pa.add(Peer {
            fingerprint: b.fingerprint(),
            name: "old".to_owned(),
            kind: crate::transport::Kind::App,
            origin: crate::transport::Origin::Lan,
        })
        .unwrap();
        let mut ma = Mock::new(true);
        let mut mb = AfterTheOther(|| {
            pa.revoke(&b.fingerprint()).unwrap();
        });
        let cfg = Config::default();
        let (ra, _) = tokio::join!(
            connect(addr, &a, "a", &mut ma, &pa, &cfg),
            wait(l, "b", &mut mb, &pb, &cfg)
        );
        assert_eq!(ra.err(), Some(PairError::Rejected));
        assert!(pa.list().is_empty());
    }

    #[tokio::test]
    async fn rejected_repair_restores_name_and_kind() {
        let (b, l, addr) = armed().await;
        let a = Identity::generate();
        let (pa, pb) = (store(), store());
        let old = Peer {
            fingerprint: b.fingerprint(),
            name: "Chrome".to_owned(),
            kind: crate::transport::Kind::Web,
            origin: crate::transport::Origin::Lan,
        };
        pa.add(old.clone()).unwrap();
        let (mut ma, mut mb) = (Mock::new(true), Mock::new(false));
        let cfg = Config::default();
        let (ra, _) = tokio::join!(
            connect(addr, &a, "a", &mut ma, &pa, &cfg),
            wait(l, "b", &mut mb, &pb, &cfg)
        );
        assert_eq!(ra.err(), Some(PairError::Rejected));
        assert_eq!(pa.list(), [old]);
    }

    #[tokio::test]
    async fn mitm_codes_differ() {
        let cfg = Config::default();
        let ida = Identity::generate();
        let (_, lb, b_addr) = armed().await;
        let (m, lm, m_addr) = armed().await;
        let (pa, pb, pm1, pm2) = (store(), store(), store(), store());
        let (mut ma, mut mb) = (Mock::new(false), Mock::new(false));
        let (mut mm1, mut mm2) = (Mock::new(false), Mock::new(false));
        let (ra, rb, _, _) = tokio::join!(
            connect(m_addr, &ida, "a", &mut ma, &pa, &cfg),
            wait(lb, "b", &mut mb, &pb, &cfg),
            wait(lm, "b", &mut mm1, &pm1, &cfg),
            connect(b_addr, &m, "a", &mut mm2, &pm2, &cfg),
        );
        assert!(ra.is_err() && rb.is_err());
        assert_eq!((ma.codes.len(), mb.codes.len()), (1, 1));
        assert_ne!(ma.codes, mb.codes);
        assert!(pa.list().is_empty() && pb.list().is_empty());
    }

    #[tokio::test]
    async fn bad_reveal_is_protocol() {
        let (_, l, addr) = armed().await;
        let pb = store();
        let mut mb = Mock::new(true);
        let script = async {
            let mut c = raw_client(addr).await;
            let b = c.channel_binding();
            let hello = Msg::Hello {
                name: "a".into(),
                commit: commit(&b, &[1; 32]),
            };
            write_msg(&mut c.stream, &hello).await.unwrap();
            read_msg(&mut c.stream).await.unwrap();
            let reveal = Msg::Reveal { nonce: [2; 32] };
            write_msg(&mut c.stream, &reveal).await.unwrap();
            c
        };
        let (r, _c) = tokio::join!(wait_short(l, &mut mb, &pb), script);
        assert_eq!(r.err(), Some(PairError::Protocol));
        assert!(mb.codes.is_empty());
    }

    #[tokio::test]
    async fn second_hello_is_protocol() {
        let (_, l, addr) = armed().await;
        let mut mb = Mock::new(true);
        let script = async {
            let mut c = raw_client(addr).await;
            let hello = Msg::Hello {
                name: "a".into(),
                commit: [0; 32],
            };
            write_msg(&mut c.stream, &hello).await.unwrap();
            read_msg(&mut c.stream).await.unwrap();
            write_msg(&mut c.stream, &hello).await.unwrap();
            c
        };
        let pb = store();
        let (r, _c) = tokio::join!(wait_short(l, &mut mb, &pb), script);
        assert_eq!(r.err(), Some(PairError::Protocol));
    }

    #[tokio::test]
    async fn second_nonce_is_protocol() {
        let (_, l, addr) = armed().await;
        let pa = store();
        let mut ma = Mock::new(true);
        let cfg = Config::default();
        let ida = Identity::generate();
        let script = async {
            let mut s = l.accept(&cfg).await.unwrap();
            read_msg(&mut s.stream).await.unwrap();
            let nonce = Msg::Nonce {
                name: "b".into(),
                nonce: [3; 32],
            };
            write_msg(&mut s.stream, &nonce).await.unwrap();
            read_msg(&mut s.stream).await.unwrap();
            write_msg(&mut s.stream, &nonce).await.unwrap();
            s
        };
        let (r, _s) = tokio::join!(connect(addr, &ida, "a", &mut ma, &pa, &cfg), script);
        assert_eq!(r.err(), Some(PairError::Protocol));
        assert_eq!(ma.codes.len(), 1);
        assert!(pa.list().is_empty());
    }

    async fn send_raw_and_expect(bytes: Vec<u8>, expected: PairError) {
        let (_, l, addr) = armed().await;
        let mut mb = Mock::new(true);
        let script = async {
            let mut c = raw_client(addr).await;
            c.stream.write_all(&bytes).await.unwrap();
            c
        };
        let pb = store();
        let (r, _c) = tokio::join!(wait_short(l, &mut mb, &pb), script);
        assert_eq!(r.err(), Some(expected));
    }

    fn frame(body: &[u8]) -> Vec<u8> {
        let mut f = u16::try_from(body.len()).unwrap().to_be_bytes().to_vec();
        f.extend_from_slice(body);
        f
    }

    #[tokio::test]
    async fn wrong_type_is_protocol() {
        let body = serde_json::to_vec(&Msg::Confirm { accepted: true }).unwrap();
        send_raw_and_expect(frame(&body), PairError::Protocol).await;
    }

    #[tokio::test]
    async fn oversized_frame_is_protocol() {
        send_raw_and_expect(1025u16.to_be_bytes().to_vec(), PairError::Protocol).await;
    }

    #[tokio::test]
    async fn garbage_body_is_protocol() {
        send_raw_and_expect(frame(b"abc"), PairError::Protocol).await;
    }

    #[tokio::test]
    async fn unknown_field_is_protocol() {
        let zeros = format!("{:?}", [0u8; 32].to_vec());
        let body = format!(r#"{{"type":"hello","name":"a","commit":{zeros},"extra":1}}"#);
        send_raw_and_expect(frame(body.as_bytes()), PairError::Protocol).await;
    }

    #[tokio::test]
    async fn invalid_name_is_protocol() {
        let body = serde_json::to_vec(&Msg::Hello {
            name: String::new(),
            commit: [0; 32],
        })
        .unwrap();
        send_raw_and_expect(frame(&body), PairError::Protocol).await;
    }

    #[tokio::test]
    async fn truncated_frame_ends_pairing() {
        let (_, l, addr) = armed().await;
        let mut mb = Mock::new(true);
        let script = async {
            let mut c = raw_client(addr).await;
            c.stream.write_all(&100u16.to_be_bytes()).await.unwrap();
            c.stream.write_all(&[0; 10]).await.unwrap();
            drop(c);
        };
        let (pb, cfg) = (store(), Config::default());
        let started = tokio::time::Instant::now();
        let (r, ()) = tokio::join!(
            wait_within(
                l,
                "b",
                None,
                &mut mb,
                &pb,
                &cfg,
                SHORT,
                Duration::from_secs(5)
            ),
            script
        );
        assert!(matches!(r, Err(PairError::Transport(_))));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[tokio::test]
    async fn failed_save_after_both_confirm_is_store_error_without_a_pin() {
        let (_, l, addr) = armed().await;
        let a = Identity::generate();
        let d = dir();
        let (pa, pb) = (Peers::load(d.join("peers.json")).unwrap(), store());
        let mut ma = Mock::new(true);
        let mut mb = AfterTheOther(|| std::fs::remove_dir_all(&d).unwrap());
        let cfg = Config::default();
        let (ra, _) = tokio::join!(
            connect(addr, &a, "a", &mut ma, &pa, &cfg),
            wait(l, "b", &mut mb, &pb, &cfg)
        );
        assert_eq!(ra.err(), Some(PairError::Store));
        assert!(pa.list().is_empty());
    }

    #[tokio::test]
    async fn arming_expires() {
        let (_, l, _) = armed().await;
        assert_eq!(
            wait_short(l, &mut Mock::new(true), &store()).await.err(),
            Some(PairError::Expired)
        );
    }

    #[tokio::test]
    async fn silent_peer_times_out() {
        let (_, l, addr) = armed().await;
        let (mut mb, pb) = (Mock::new(true), store());
        let (r, _c) = tokio::join!(wait_short(l, &mut mb, &pb), raw_client(addr));
        assert_eq!(r.err(), Some(PairError::Timeout));
    }

    #[tokio::test]
    async fn second_client_gets_no_session() {
        let (_, l, addr) = armed().await;
        let mut mb = Mock::new(true);
        let hello = Msg::Hello {
            name: "a".into(),
            commit: [0; 32],
        };
        let script = async {
            let (s1, s2) = tokio::join!(served(addr, &hello), served(addr, &hello));
            usize::from(s1) + usize::from(s2)
        };
        let pb = store();
        let (_, count) = tokio::join!(wait_short(l, &mut mb, &pb), script);
        assert_eq!(count, 1);
    }

    async fn served(addr: SocketAddr, hello: &Msg) -> bool {
        let id = Identity::generate();
        let Ok(mut c) = dial_pairing(addr, &id, &Config::default()).await else {
            return false;
        };
        write_msg(&mut c.stream, hello).await.is_ok() && read_msg(&mut c.stream).await.is_ok()
    }

    #[tokio::test]
    async fn dial_to_a_closed_listener_is_not_served() {
        let (_, l, addr) = armed().await;
        drop(l);
        let hello = Msg::Hello {
            name: "a".into(),
            commit: [0; 32],
        };
        assert!(!served(addr, &hello).await);
    }

    struct Slow(Mock);

    impl Confirm for Slow {
        async fn confirm(&mut self, code: Option<Code>, peer_name: &str) -> bool {
            tokio::time::sleep(Duration::from_millis(400)).await;
            self.0.confirm(code, peer_name).await
        }
    }

    #[tokio::test]
    async fn slow_confirmation_outlives_the_tls_deadline() {
        let (_, l, addr) = armed().await;
        let (pa, pb) = (store(), store());
        let (mut ma, mut mb) = (Mock::new(true), Slow(Mock::new(true)));
        let cfg = Config {
            accept_timeout: Duration::from_millis(100),
            ..Config::default()
        };
        let id = Identity::generate();
        let (ra, rb) = tokio::join!(
            connect(addr, &id, "laptop", &mut ma, &pa, &cfg),
            wait(l, "desktop", &mut mb, &pb, &cfg)
        );
        assert!(ra.is_ok() && rb.is_ok());
    }

    #[test]
    fn default_deadlines_match_the_adr() {
        assert_eq!(Config::default().accept_timeout, Duration::from_secs(2));
        assert_eq!(PAIR_TIMEOUT, Duration::from_secs(60));
    }

    #[test]
    fn errors_have_fixed_labels() {
        assert_eq!(PairError::Rejected.to_string(), "pairing rejected");
        assert_eq!(PairError::Expired.to_string(), "pairing wait expired");
        assert_eq!(PairError::Mismatch.to_string(), "pairing device mismatch");
    }
}
