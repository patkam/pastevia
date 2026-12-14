use std::collections::{HashMap, VecDeque};
use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex};
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TrySendError;

use crate::link::TransportError;
use crate::room::{RoomCode, RoomReason};
use crate::tls::{Fingerprint, Identity, PinSet};
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair};

pub const MAX_FRAME: usize = 512 * 1024;
pub const MAX_HELLO: usize = 64;
pub const ROLE_DIALER: u8 = 0;
pub const ROLE_ACCEPTOR: u8 = 1;
pub const MAX_CHUNK: usize = 64 * 1024;
pub const MAX_ACCEPTED: usize = 4;
pub const LINK_QUEUE: usize = 32;
pub const DUPLEX: usize = 2 * MAX_CHUNK;
pub const HEADER: usize = 5;
const SIG: usize = 64;

const HELLO: u8 = 0x01;
const SEND: u8 = 0x02;
const DELIVER: u8 = 0x03;
const PING: u8 = 0x04;
const PONG: u8 = 0x05;
const NACK: u8 = 0x06;
const ROOM_OPEN: u8 = 0x07;
const ROOM_JOIN: u8 = 0x08;
const ROOM_PEER: u8 = 0x09;
const ROOM_ERROR: u8 = 0x0a;
const CHALLENGE: u8 = 0x0b;
const AUTH: u8 = 0x0c;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    Hello(Vec<[u8; 32]>),
    Send([u8; 32], Vec<u8>),
    Deliver([u8; 32], Vec<u8>),
    Ping,
    Pong,
    Nack([u8; 32], u8),
    RoomOpen([u8; 8]),
    RoomJoin([u8; 8]),
    RoomPeer([u8; 32]),
    RoomError(u8),
    Challenge([u8; 32]),
    Auth { cert: Vec<u8>, sig: [u8; SIG] },
}

fn bad() -> io::Error {
    io::Error::from(io::ErrorKind::InvalidData)
}

fn id(b: &[u8]) -> [u8; 32] {
    b[..32].try_into().expect("caller checked length")
}

fn code(b: &[u8]) -> [u8; 8] {
    b[..8].try_into().expect("caller checked length")
}

pub fn encode(f: &Frame) -> Vec<u8> {
    let mut body = Vec::new();
    match f {
        Frame::Hello(ids) => {
            body.push(HELLO);
            ids.iter().for_each(|i| body.extend_from_slice(i));
        }
        Frame::Send(to, p) | Frame::Deliver(to, p) => {
            body.push(if matches!(f, Frame::Send(..)) {
                SEND
            } else {
                DELIVER
            });
            body.extend_from_slice(to);
            body.extend_from_slice(p);
        }
        Frame::Ping => body.push(PING),
        Frame::Pong => body.push(PONG),
        Frame::Nack(to, reason) => {
            body.push(NACK);
            body.extend_from_slice(to);
            body.push(*reason);
        }
        Frame::RoomOpen(code) | Frame::RoomJoin(code) => {
            body.push(if matches!(f, Frame::RoomOpen(_)) {
                ROOM_OPEN
            } else {
                ROOM_JOIN
            });
            body.extend_from_slice(code);
        }
        Frame::RoomPeer(id) => {
            body.push(ROOM_PEER);
            body.extend_from_slice(id);
        }
        Frame::RoomError(reason) => body.extend_from_slice(&[ROOM_ERROR, *reason]),
        Frame::Challenge(nonce) => {
            body.push(CHALLENGE);
            body.extend_from_slice(nonce);
        }
        Frame::Auth { cert, sig } => {
            body.push(AUTH);
            body.extend_from_slice(cert);
            body.extend_from_slice(sig);
        }
    }
    body
}

pub fn decode(body: &[u8]) -> io::Result<Frame> {
    let (&kind, rest) = body.split_first().ok_or_else(bad)?;
    match (kind, rest.len()) {
        (HELLO, n) if n % 32 == 0 && n / 32 <= MAX_HELLO => {
            Ok(Frame::Hello(rest.chunks(32).map(id).collect()))
        }
        (SEND, n) if n > 32 => Ok(Frame::Send(id(rest), rest[32..].to_vec())),
        (DELIVER, n) if n > 32 => Ok(Frame::Deliver(id(rest), rest[32..].to_vec())),
        (PING, 0) => Ok(Frame::Ping),
        (PONG, 0) => Ok(Frame::Pong),
        (NACK, 33) => Ok(Frame::Nack(id(rest), rest[32])),
        (ROOM_OPEN, 8) => Ok(Frame::RoomOpen(code(rest))),
        (ROOM_JOIN, 8) => Ok(Frame::RoomJoin(code(rest))),
        (ROOM_PEER, 32) => Ok(Frame::RoomPeer(id(rest))),
        (ROOM_ERROR, 1) => Ok(Frame::RoomError(rest[0])),
        (CHALLENGE, 32) => Ok(Frame::Challenge(id(rest))),
        (AUTH, n) if n > SIG => {
            let split = n - SIG;
            Ok(Frame::Auth {
                cert: rest[..split].to_vec(),
                sig: rest[split..].try_into().expect("length checked"),
            })
        }
        _ => Err(bad()),
    }
}

pub const AUTH_LABEL: &[u8] = b"pastevia-relay-auth-v1";

pub fn auth_message(nonce: &[u8; 32], origin: &str) -> Vec<u8> {
    let mut m = Vec::with_capacity(AUTH_LABEL.len() + 1 + 32 + origin.len());
    m.extend_from_slice(AUTH_LABEL);
    m.push(0);
    m.extend_from_slice(nonce);
    m.extend_from_slice(origin.as_bytes());
    m
}

pub fn auth_frame(
    identity: &Identity,
    nonce: &[u8; 32],
    origin: &str,
) -> Result<Frame, TransportError> {
    let rng = SystemRandom::new();
    let key = identity.key();
    let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, key.secret_der(), &rng)
        .map_err(|_| TransportError::Io)?;
    let signed = pair
        .sign(&rng, &auth_message(nonce, origin))
        .map_err(|_| TransportError::Io)?;
    let sig = signed.as_ref().try_into().map_err(|_| TransportError::Io)?;
    Ok(Frame::Auth {
        cert: identity.cert.to_vec(),
        sig,
    })
}

pub type Task = Pin<Box<dyn Future<Output = ()> + Send>>;

pub trait Spawn: Send + Sync {
    fn spawn(&self, task: Task);
}

type Key = ([u8; 32], u8, u32);

const ENDED_CAP: usize = 64;

enum RoomEvent {
    Peer([u8; 32]),
    Link(DuplexStream),
    Failed(RoomReason),
}

struct RoomState {
    token: u64,
    events: mpsc::UnboundedSender<RoomEvent>,
    peer: Option<[u8; 32]>,
    accepted: bool,
}

impl RoomState {
    fn fail(self, reason: RoomReason) {
        let _ = self.events.send(RoomEvent::Failed(reason));
    }
}

#[derive(Default)]
struct Table {
    links: HashMap<Key, mpsc::Sender<Vec<u8>>>,
    accepted: HashMap<[u8; 32], VecDeque<u32>>,
    ended: VecDeque<Key>,
    room: Option<RoomState>,
    rooms: u64,
}

impl Table {
    fn remove(&mut self, key: Key) {
        if self.links.remove(&key).is_some() && key.1 == ROLE_ACCEPTOR {
            if self.ended.len() >= ENDED_CAP {
                self.ended.pop_front();
            }
            self.ended.push_back(key);
        }
        if let Some(q) = self.accepted.get_mut(&key.0) {
            q.retain(|id| *id != key.2 || key.1 != ROLE_ACCEPTOR);
        }
    }

    fn remove_peer(&mut self, peer: [u8; 32]) {
        self.links.retain(|k, _| k.0 != peer);
        self.accepted.remove(&peer);
    }

    fn end_room(&mut self, reason: RoomReason) {
        if let Some(room) = self.room.take() {
            if let Some(peer) = room.peer {
                self.remove_peer(peer);
            }
            room.fail(reason);
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone)]
pub struct Mux {
    out: mpsc::Sender<Frame>,
    table: Arc<Mutex<Table>>,
    spawn: Arc<dyn Spawn>,
}

impl Mux {
    pub fn new(spawn: Arc<dyn Spawn>) -> (Mux, mpsc::Receiver<Frame>) {
        let (out, rx) = mpsc::channel(LINK_QUEUE);
        let mux = Mux {
            out,
            table: Arc::default(),
            spawn,
        };
        (mux, rx)
    }

    pub fn queue(&self) -> mpsc::Sender<Frame> {
        self.out.clone()
    }

    pub fn is(&self, other: &Mux) -> bool {
        self.out.same_channel(&other.out)
    }

    pub fn end(&self) {
        let mut t = lock(&self.table);
        t.links.clear();
        t.accepted.clear();
        t.room = None;
    }

    pub fn dial(&self, peer: Fingerprint) -> DuplexStream {
        loop {
            let raw = uuid::Uuid::new_v4().as_u128().to_be_bytes();
            let id = u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]);
            let key = (peer.0, ROLE_DIALER, id);
            if !lock(&self.table).links.contains_key(&key) {
                return self.open(key).0;
            }
        }
    }

    pub fn open_room(&self, code: &RoomCode) -> Result<Room, TransportError> {
        self.room(Frame::RoomOpen(*code.as_bytes()))
    }

    pub fn join_room(&self, code: &RoomCode) -> Result<Room, TransportError> {
        self.room(Frame::RoomJoin(*code.as_bytes()))
    }

    fn room(&self, frame: Frame) -> Result<Room, TransportError> {
        let (tx, rx) = mpsc::unbounded_channel();
        let token = {
            let mut t = lock(&self.table);
            if t.room.is_some() {
                return Err(TransportError::Unexpected);
            }
            t.rooms += 1;
            t.room = Some(RoomState {
                token: t.rooms,
                events: tx,
                peer: None,
                accepted: false,
            });
            t.rooms
        };
        let room = Room {
            mux: self.clone(),
            token,
            events: rx,
            peer: None,
            link: None,
        };
        self.out
            .try_send(frame)
            .map_err(|_| TransportError::Closed)?;
        Ok(room)
    }

    fn open(&self, key: Key) -> (DuplexStream, mpsc::Sender<Vec<u8>>) {
        let (near, far) = duplex(DUPLEX);
        let (tx, rx) = mpsc::channel(LINK_QUEUE);
        lock(&self.table).links.insert(key, tx.clone());
        self.spawn.spawn(Box::pin(pump(far, rx, self.clone(), key)));
        (near, tx)
    }

    fn route_room(&self, from: [u8; 32], payload: &[u8]) -> bool {
        let mut t = lock(&self.table);
        if t.room.as_ref().and_then(|r| r.peer) != Some(from) {
            return false;
        }
        let id = u32::from_be_bytes([payload[1], payload[2], payload[3], payload[4]]);
        let local = match payload[0] {
            ROLE_DIALER => ROLE_ACCEPTOR,
            ROLE_ACCEPTOR => ROLE_DIALER,
            _ => return true,
        };
        let key = (from, local, id);
        if let Some(tx) = t.links.get(&key).cloned() {
            drop(t);
            if let Err(TrySendError::Full(_)) = tx.try_send(payload[HEADER..].to_vec()) {
                lock(&self.table).remove(key);
            }
            return true;
        }
        if local != ROLE_ACCEPTOR {
            return true;
        }
        let room = t.room.as_mut().expect("checked above");
        if room.accepted {
            t.end_room(RoomReason::SecondLink);
            return true;
        }
        room.accepted = true;
        drop(t);
        let (near, tx) = self.open(key);
        let _ = tx.try_send(payload[HEADER..].to_vec());
        if let Some(room) = lock(&self.table).room.as_ref() {
            let _ = room.events.send(RoomEvent::Link(near));
        }
        true
    }

    pub fn route(
        &self,
        frame: Frame,
        pins: &dyn PinSet,
        on_accept: &dyn Fn(Fingerprint, DuplexStream),
        on_nack: &dyn Fn([u8; 32], u8),
    ) {
        match frame {
            Frame::Deliver(from, payload)
                if (HEADER + 1..=HEADER + MAX_CHUNK).contains(&payload.len()) =>
            {
                if self.route_room(from, &payload) {
                    return;
                }
                let local = match payload[0] {
                    ROLE_DIALER => ROLE_ACCEPTOR,
                    ROLE_ACCEPTOR => ROLE_DIALER,
                    _ => return,
                };
                if !pins.contains(&Fingerprint(from)) {
                    return;
                }
                let id = u32::from_be_bytes([payload[1], payload[2], payload[3], payload[4]]);
                let key = (from, local, id);
                let existing = lock(&self.table).links.get(&key).cloned();
                let tx = match existing {
                    Some(tx) => tx,
                    None if local == ROLE_ACCEPTOR && !lock(&self.table).ended.contains(&key) => {
                        let (near, tx) = self.open(key);
                        {
                            let mut t = lock(&self.table);
                            let q = t.accepted.entry(from).or_default();
                            q.push_back(id);
                            let old: Vec<u32> = (MAX_ACCEPTED..q.len())
                                .filter_map(|_| q.pop_front())
                                .collect();
                            for o in old {
                                t.remove((from, ROLE_ACCEPTOR, o));
                            }
                        }
                        on_accept(Fingerprint(from), near);
                        tx
                    }
                    None => return,
                };
                if let Err(TrySendError::Full(_)) = tx.try_send(payload[HEADER..].to_vec()) {
                    lock(&self.table).remove(key);
                }
            }
            Frame::RoomPeer(id) => {
                if let Some(room) = lock(&self.table).room.as_mut().filter(|r| r.peer.is_none()) {
                    room.peer = Some(id);
                    let _ = room.events.send(RoomEvent::Peer(id));
                }
            }
            Frame::RoomError(byte) => lock(&self.table).end_room(room_reason(byte)),
            Frame::Nack(peer, reason) if pins.contains(&Fingerprint(peer)) => {
                on_nack(peer, reason);
                lock(&self.table).remove_peer(peer);
            }
            _ => {}
        }
    }
}

async fn pump(far: DuplexStream, mut inbound: mpsc::Receiver<Vec<u8>>, mux: Mux, key: Key) {
    let (peer, role, id) = key;
    let (mut rd, mut wr) = tokio::io::split(far);
    let mut buf = vec![0u8; MAX_CHUNK];
    loop {
        tokio::select! {
            n = rd.read(&mut buf) => {
                let Ok(n @ 1..) = n else { break };
                let mut payload = Vec::with_capacity(HEADER + n);
                payload.push(role);
                payload.extend_from_slice(&id.to_be_bytes());
                payload.extend_from_slice(&buf[..n]);
                if mux.out.send(Frame::Send(peer, payload)).await.is_err() {
                    break;
                }
            }
            chunk = inbound.recv() => {
                let Some(chunk) = chunk else { break };
                if wr.write_all(&chunk).await.is_err() {
                    break;
                }
            }
        }
    }
    lock(&mux.table).remove(key);
}

fn room_reason(byte: u8) -> RoomReason {
    match byte {
        1 => RoomReason::Unknown,
        2 => RoomReason::Taken,
        3 => RoomReason::Expired,
        _ => RoomReason::Other,
    }
}

pub struct Room {
    mux: Mux,
    token: u64,
    events: mpsc::UnboundedReceiver<RoomEvent>,
    peer: Option<[u8; 32]>,
    link: Option<DuplexStream>,
}

impl Room {
    async fn next(&mut self) -> Result<(), RoomReason> {
        match self.events.recv().await {
            Some(RoomEvent::Peer(id)) => self.peer = Some(id),
            Some(RoomEvent::Link(s)) => self.link = Some(s),
            Some(RoomEvent::Failed(r)) => return Err(r),
            None => return Err(RoomReason::Ended),
        }
        Ok(())
    }

    pub async fn peer(&mut self) -> Result<Fingerprint, RoomReason> {
        loop {
            if let Some(id) = self.peer {
                return Ok(Fingerprint(id));
            }
            self.next().await?;
        }
    }

    pub async fn accept(&mut self) -> Result<DuplexStream, RoomReason> {
        loop {
            if let Some(s) = self.link.take() {
                return Ok(s);
            }
            self.next().await?;
        }
    }

    pub async fn dial(&mut self) -> Result<DuplexStream, RoomReason> {
        let peer = self.peer().await?;
        if lock(&self.mux.table)
            .room
            .as_ref()
            .is_none_or(|r| r.token != self.token)
        {
            return Err(RoomReason::Ended);
        }
        Ok(self.mux.dial(peer))
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        let mut t = lock(&self.mux.table);
        if t.room.as_ref().is_some_and(|r| r.token == self.token) {
            t.room = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tls::Identity;
    use std::sync::Mutex as StdMutex;
    use tokio::io::AsyncReadExt;

    fn every_frame() -> Vec<Frame> {
        vec![
            Frame::Hello(vec![]),
            Frame::Hello(vec![[1; 32], [2; 32]]),
            Frame::Send([3; 32], vec![1, 2]),
            Frame::Deliver([4; 32], vec![3]),
            Frame::Ping,
            Frame::Pong,
            Frame::Nack([5; 32], 2),
            Frame::RoomOpen(*b"0123ABCZ"),
            Frame::RoomJoin(*b"0123ABCZ"),
            Frame::RoomPeer([6; 32]),
            Frame::RoomError(3),
            Frame::Challenge([9; 32]),
            Frame::Auth {
                cert: vec![1, 2, 3],
                sig: [4; 64],
            },
        ]
    }

    #[test]
    fn frames_round_trip() {
        for f in every_frame() {
            assert_eq!(decode(&encode(&f)).unwrap(), f);
        }
    }

    #[test]
    fn challenge_and_auth_bytes() {
        assert_eq!(
            encode(&Frame::Challenge([9; 32])),
            [&[11u8][..], &[9; 32]].concat()
        );
        let auth = Frame::Auth {
            cert: vec![1, 2, 3],
            sig: [4; 64],
        };
        assert_eq!(encode(&auth), [&[12u8, 1, 2, 3][..], &[4; 64]].concat());
    }

    #[test]
    fn malformed_auth_and_challenge_are_rejected() {
        for bad in [
            [&[11u8][..], &[0; 31]].concat(),
            [&[11u8][..], &[0; 33]].concat(),
            [&[12u8][..], &[0; 64]].concat(),
            [&[12u8][..], &[0; 10]].concat(),
            vec![],
        ] {
            let got = decode(&bad).unwrap_err();
            assert_eq!(got.kind(), io::ErrorKind::InvalidData, "{bad:?}");
        }
    }

    #[derive(Default)]
    struct Queue(StdMutex<Vec<Pin<Box<dyn Future<Output = ()> + Send>>>>);

    impl Spawn for Queue {
        fn spawn(&self, task: Pin<Box<dyn Future<Output = ()> + Send>>) {
            self.0.lock().unwrap().push(task);
        }
    }

    #[derive(Debug)]
    struct One(Fingerprint);

    impl PinSet for One {
        fn contains(&self, fp: &Fingerprint) -> bool {
            *fp == self.0
        }
    }

    #[tokio::test]
    async fn mux_runs_on_any_spawner() {
        let queue = Arc::new(Queue::default());
        let (mux, _out) = Mux::new(queue.clone());
        let peer = Identity::generate().fingerprint();
        let accepted = StdMutex::new(None);
        let payload = [&[ROLE_DIALER][..], &7u32.to_be_bytes(), b"hi"].concat();
        mux.route(
            Frame::Deliver(peer.0, payload),
            &One(peer),
            &|fp, s| *accepted.lock().unwrap() = Some((fp, s)),
            &|_, _| {},
        );
        let tasks: Vec<_> = queue.0.lock().unwrap().drain(..).collect();
        assert_eq!(tasks.len(), 1);
        for t in tasks {
            tokio::spawn(t);
        }
        let (fp, mut s) = accepted.lock().unwrap().take().unwrap();
        assert_eq!(fp, peer);
        let mut buf = [0u8; 2];
        s.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"hi");
    }

    const P256_SPKI: [u8; 26] = [
        0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08,
        0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
    ];

    fn cert_point(cert: &[u8]) -> Vec<u8> {
        let at = cert
            .windows(P256_SPKI.len())
            .position(|w| w == P256_SPKI)
            .expect("P-256 key in certificate");
        cert[at + P256_SPKI.len()..at + P256_SPKI.len() + 65].to_vec()
    }

    fn verifies(cert: &[u8], nonce: &[u8; 32], origin: &str, sig: &[u8]) -> bool {
        ring::signature::UnparsedPublicKey::new(
            &ring::signature::ECDSA_P256_SHA256_FIXED,
            cert_point(cert),
        )
        .verify(&auth_message(nonce, origin), sig)
        .is_ok()
    }

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn auth_message_layout() {
        let origin = "https://relay.example";
        let m = auth_message(&[7; 32], origin);
        assert_eq!(m.len(), 22 + 1 + 32 + 21);
        assert_eq!(&m[..22], AUTH_LABEL);
        assert_eq!(m[22], 0);
        assert_eq!(&m[23..55], &[7; 32]);
        assert_eq!(&m[55..], origin.as_bytes());
    }

    #[test]
    fn auth_message_never_starts_like_certificate_verify() {
        let m = auth_message(&[0x20; 32], &" ".repeat(64));
        assert!(m[..64].iter().any(|b| *b != 0x20));
        assert_eq!(m[0], b'p');
    }

    #[test]
    fn auth_signature_verifies_with_the_certificate_key() {
        let id = Identity::generate();
        let origin = "https://localhost";
        let Frame::Auth { cert, sig } = auth_frame(&id, &[5; 32], origin).unwrap() else {
            panic!("not an AUTH frame");
        };
        assert_eq!(cert, id.cert.to_vec());
        assert!(verifies(&cert, &[5; 32], origin, &sig));
        assert!(!verifies(&cert, &[5; 32], "https://evil", &sig));
        assert!(!verifies(&cert, &[6; 32], origin, &sig));
    }

    #[test]
    fn rust_auth_fixture_verifies() {
        let raw = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../relay/testdata/rust-auth.json"
        ))
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let field = |k: &str| unhex(v[k].as_str().unwrap());
        let nonce: [u8; 32] = field("nonce").try_into().unwrap();
        let origin = v["origin"].as_str().unwrap();
        assert!(verifies(&field("cert"), &nonce, origin, &field("sig")));
    }
}
