//! Pairing two devices (ADR 0001, PV-09). One user arms a device to wait,
//! the other connects to it. After TLS in pairing mode, the initiator
//! commits to a nonce, the responder sends its nonce, the initiator reveals,
//! and both show a 6-digit code built from the channel binding and both
//! nonces. Each side pins the other only if both users accept.
//!
//! The exchange is straight-line on purpose: every step reads exactly one
//! message of one type, so a duplicate or out-of-order message aborts
//! (review condition C1). A waiting device serves one TLS-completed
//! connection per arming (C3) and reports expiry as a failure (C2).

use std::fmt;
use std::net::SocketAddr;
use std::time::Duration;

use ring::digest::{SHA256, digest};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::timeout;
use tokio_rustls::TlsStream;

use super::peers::valid_name;
use super::{
    Config, Fingerprint, Identity, PairingLink, PairingListener, Peer, Peers, TransportError,
    dial_pairing,
};

/// How long an armed device waits for a connection.
pub const PAIR_ARM_LIFETIME: Duration = Duration::from_secs(120);
/// How long the exchange may take after TLS, both users' decisions included.
pub const PAIR_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_PAIR_FRAME: usize = 1024;

/// The 6-digit comparison code. `Debug` hides it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Code(u32);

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

/// Shows the code and the peer's name to the local user and returns their
/// decision.
#[allow(async_fn_in_trait)]
pub trait Confirm {
    async fn confirm(&mut self, code: Code, peer_name: &str) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairError {
    Transport(TransportError),
    Protocol,
    Rejected,
    Expired,
    Timeout,
    Store,
}

impl fmt::Display for PairError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Transport(_) => "pairing connection failed",
            Self::Protocol => "pairing protocol error",
            Self::Rejected => "pairing rejected",
            Self::Expired => "pairing wait expired",
            Self::Timeout => "pairing timed out",
            Self::Store => "could not save the paired device",
        })
    }
}

impl std::error::Error for PairError {}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum Msg {
    Hello { name: String, commit: [u8; 32] },
    Nonce { name: String, nonce: [u8; 32] },
    Reveal { nonce: [u8; 32] },
    Confirm { accepted: bool },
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

fn io(e: std::io::Error) -> PairError {
    PairError::Transport(match e.kind() {
        std::io::ErrorKind::UnexpectedEof
        | std::io::ErrorKind::ConnectionReset
        | std::io::ErrorKind::ConnectionAborted
        | std::io::ErrorKind::BrokenPipe => TransportError::Closed,
        _ => TransportError::Io,
    })
}

async fn write_msg<S: AsyncWrite + Unpin>(s: &mut S, m: &Msg) -> Result<(), PairError> {
    let body = serde_json::to_vec(m).expect("pairing messages serialize");
    let len = u16::try_from(body.len()).expect("pairing messages are small");
    s.write_all(&len.to_be_bytes()).await.map_err(io)?;
    s.write_all(&body).await.map_err(io)?;
    s.flush().await.map_err(io)
}

/// One frame: a big-endian `u16` length, at most `MAX_PAIR_FRAME`, then JSON.
async fn read_msg<S: AsyncRead + Unpin>(s: &mut S) -> Result<Msg, PairError> {
    let mut len = [0; 2];
    s.read_exact(&mut len).await.map_err(io)?;
    let len = usize::from(u16::from_be_bytes(len));
    if len > MAX_PAIR_FRAME {
        return Err(PairError::Protocol);
    }
    let mut body = vec![0; len];
    s.read_exact(&mut body).await.map_err(io)?;
    serde_json::from_slice(&body).map_err(|_| PairError::Protocol)
}

fn checked(name: String) -> Result<String, PairError> {
    if valid_name(&name) {
        Ok(name)
    } else {
        Err(PairError::Protocol)
    }
}

/// Waits on an armed listener for one pairing (the responder side).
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
        confirm,
        peers,
        cfg,
        PAIR_ARM_LIFETIME,
        PAIR_TIMEOUT,
    )
    .await
}

/// Connects once to a waiting device (the initiator side). No retry.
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
    let fp = link.peer_fingerprint();
    let exchange = initiate(&mut link, name, confirm, peers);
    guarded(fp, peers, PAIR_TIMEOUT, exchange).await
}

pub(crate) async fn wait_within(
    listener: PairingListener,
    name: &str,
    confirm: &mut impl Confirm,
    peers: &Peers,
    cfg: &Config,
    arm: Duration,
    limit: Duration,
) -> Result<Peer, PairError> {
    let mut link = accept_one(listener, cfg, arm).await?;
    let fp = link.peer_fingerprint();
    let exchange = respond(&mut link, name, confirm, peers);
    guarded(fp, peers, limit, exchange).await
}

/// The first connection whose TLS handshake succeeds. Failed handshakes do
/// not use up the arming. Dropping the listener here aborts every other
/// handshake, so no second session can start.
async fn accept_one(
    listener: PairingListener,
    cfg: &Config,
    arm: Duration,
) -> Result<PairingLink, PairError> {
    let first = async {
        loop {
            if let Ok(stream) = listener.0.tls_accept(cfg).await {
                return PairingLink::new(TlsStream::Server(stream));
            }
        }
    };
    timeout(arm, first)
        .await
        .map_err(|_| PairError::Expired)?
        .map_err(PairError::Transport)
}

/// Runs one side of the exchange under `limit`, and removes a pin it added
/// if the pairing does not end with both users accepting (a timeout drops
/// the exchange mid-way, so the undo cannot live inside it).
async fn guarded(
    fp: Fingerprint,
    peers: &Peers,
    limit: Duration,
    exchange: impl Future<Output = Result<Peer, PairError>>,
) -> Result<Peer, PairError> {
    let was_paired = peers.contains(&fp);
    let r = timeout(limit, exchange)
        .await
        .unwrap_or(Err(PairError::Timeout));
    // A failed undo leaves the device paired: say so, not "rejected".
    if r.is_err() && !was_paired && peers.revoke(&fp).is_err() {
        return Err(PairError::Store);
    }
    r
}

async fn initiate(
    link: &mut PairingLink,
    name: &str,
    confirm: &mut impl Confirm,
    peers: &Peers,
) -> Result<Peer, PairError> {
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
    finish(link, code(&binding, &ni, &nr), peer, confirm, peers).await
}

async fn respond(
    link: &mut PairingLink,
    name: &str,
    confirm: &mut impl Confirm,
    peers: &Peers,
) -> Result<Peer, PairError> {
    let binding = link.channel_binding();
    let Msg::Hello {
        name: peer,
        commit: c,
    } = read_msg(&mut link.stream).await?
    else {
        return Err(PairError::Protocol);
    };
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
    finish(link, code(&binding, &ni, &nr), peer, confirm, peers).await
}

/// Asks the local user, saves the pin before saying yes (so a failed save
/// is a "no" the peer hears), then exchanges decisions.
async fn finish(
    link: &mut PairingLink,
    code: Code,
    peer_name: String,
    confirm: &mut impl Confirm,
    peers: &Peers,
) -> Result<Peer, PairError> {
    let peer = Peer {
        fingerprint: link.peer_fingerprint(),
        name: peer_name,
    };
    let accepted = confirm.confirm(code, &peer.name).await;
    if accepted && peers.add(peer.clone()).is_err() {
        let no = Msg::Confirm { accepted: false };
        // Wait for the peer's decision too, so it hears our "no" rather
        // than a dropped connection.
        if write_msg(&mut link.stream, &no).await.is_ok() {
            let _ = read_msg(&mut link.stream).await;
        }
        return Err(PairError::Store);
    }
    write_msg(&mut link.stream, &Msg::Confirm { accepted }).await?;
    let Msg::Confirm { accepted: theirs } = read_msg(&mut link.stream).await? else {
        return Err(PairError::Protocol);
    };
    if accepted && theirs {
        Ok(peer)
    } else {
        Err(PairError::Rejected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use tokio::io::AsyncWriteExt;

    const SHORT: Duration = Duration::from_millis(500);

    struct Mock {
        answer: bool,
        codes: Vec<Code>,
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
        async fn confirm(&mut self, code: Code, peer_name: &str) -> bool {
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

    /// A raw initiator over a real pairing link, for scripted messages.
    async fn raw_client(addr: SocketAddr) -> PairingLink {
        dial_pairing(addr, &Identity::generate(), &Config::default())
            .await
            .unwrap()
    }

    async fn wait_short(l: PairingListener, m: &mut Mock, p: &Peers) -> Result<Peer, PairError> {
        wait_within(l, "responder", m, p, &Config::default(), SHORT, SHORT).await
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
        assert!(pa.contains(&b.fingerprint()));
        assert!(pb.contains(&a.fingerprint()));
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
            wait_within(l, "b", &mut mb, &pb, &cfg, SHORT, Duration::from_secs(5)),
            script
        );
        assert!(matches!(r, Err(PairError::Transport(_))));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[tokio::test]
    async fn failed_rollback_is_store_error() {
        let d = dir();
        let peers = Peers::load(d.join("peers.json")).unwrap();
        let fp = Identity::generate().fingerprint();
        let (p, gone) = (peers.clone(), d.clone());
        let exchange = async move {
            let fresh = Peer {
                fingerprint: fp,
                name: "x".to_owned(),
            };
            p.add(fresh).unwrap();
            std::fs::remove_dir_all(&gone).unwrap();
            Err(PairError::Rejected)
        };
        let r = guarded(fp, &peers, SHORT, exchange).await;
        assert_eq!(r.err(), Some(PairError::Store));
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
            let (mut c1, mut c2) = tokio::join!(raw_client(addr), raw_client(addr));
            write_msg(&mut c1.stream, &hello).await.unwrap();
            write_msg(&mut c2.stream, &hello).await.unwrap();
            let (r1, r2) = tokio::join!(read_msg(&mut c1.stream), read_msg(&mut c2.stream));
            usize::from(r1.is_ok()) + usize::from(r2.is_ok())
        };
        let pb = store();
        let (_, served) = tokio::join!(wait_short(l, &mut mb, &pb), script);
        assert_eq!(served, 1);
    }

    #[test]
    fn errors_have_fixed_labels() {
        assert_eq!(PairError::Rejected.to_string(), "pairing rejected");
        assert_eq!(PairError::Expired.to_string(), "pairing wait expired");
    }
}
