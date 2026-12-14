use std::fmt;
use std::time::Duration;

use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};

use tokio::io::{AsyncRead, AsyncWrite};

use crate::link::{PairingLink, TransportError};
use crate::pairing::{Msg, PairError, checked, read_msg, write_msg};
use crate::tls::Fingerprint;

pub const ROOM_DEADLINE: Duration = Duration::from_secs(120);

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const LABEL_I: &[u8] = b"pastevia-pair-relay-v1-I";
const LABEL_R: &[u8] = b"pastevia-pair-relay-v1-R";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoomCode([u8; 8]);

impl RoomCode {
    fn from_random(bytes: [u8; 5]) -> Self {
        let mut out = [0u8; 8];
        out.copy_from_slice(encode(&bytes).as_bytes());
        Self(out)
    }

    pub fn as_bytes(&self) -> &[u8; 8] {
        &self.0
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.0).expect("room codes are ASCII")
    }
}

pub struct RoomSecret([u8; 10]);

impl Drop for RoomSecret {
    fn drop(&mut self) {
        self.0.fill(0);
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    }
}

impl fmt::Debug for RoomSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RoomSecret(..)")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Initiator,
    Responder,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomReason {
    Unknown,
    Taken,
    Expired,
    Other,
    Ended,
    SecondLink,
}

fn encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for &b in bytes {
        acc = (acc << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(char::from(ALPHABET[((acc >> bits) & 31) as usize]));
        }
    }
    out
}

fn value(c: u8) -> Option<u8> {
    let c = match c.to_ascii_uppercase() {
        b'I' | b'L' => b'1',
        b'O' => b'0',
        c => c,
    };
    ALPHABET
        .iter()
        .position(|&a| a == c)
        .map(|i| u8::try_from(i).expect("alphabet has 32 entries"))
}

fn fill<const N: usize>(rng: &SystemRandom) -> Result<[u8; N], PairError> {
    let mut out = [0u8; N];
    rng.fill(&mut out)
        .map_err(|_| PairError::Transport(TransportError::Io))?;
    Ok(out)
}

pub fn draw() -> Result<(RoomCode, RoomSecret), PairError> {
    let rng = SystemRandom::new();
    let code = RoomCode::from_random(fill(&rng)?);
    let secret = RoomSecret(fill(&rng)?);
    Ok((code, secret))
}

pub fn pairing_string(code: &RoomCode, secret: &RoomSecret) -> String {
    let all = format!("{}{}", code.as_str(), encode(&secret.0));
    all.as_bytes()
        .chunks(4)
        .map(|c| std::str::from_utf8(c).expect("ASCII"))
        .collect::<Vec<_>>()
        .join("-")
}

pub fn parse_pairing_string(input: &str) -> Option<(RoomCode, RoomSecret)> {
    let values: Vec<u8> = input
        .bytes()
        .filter(|&b| b != b'-' && b != b' ')
        .map(value)
        .collect::<Option<_>>()?;
    if values.len() != 24 {
        return None;
    }
    let mut code = [0u8; 8];
    for (c, &v) in code.iter_mut().zip(&values[..8]) {
        *c = ALPHABET[usize::from(v)];
    }
    let mut secret = [0u8; 10];
    let (mut acc, mut bits, mut at) = (0u32, 0u32, 0);
    for &v in &values[8..] {
        acc = (acc << 5) | u32::from(v);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            secret[at] = u8::try_from((acc >> bits) & 0xff).expect("masked");
            at += 1;
        }
    }
    Some((RoomCode(code), RoomSecret(secret)))
}

fn proof_input(
    side: Side,
    binding: &[u8; 32],
    fp_i: &Fingerprint,
    fp_r: &Fingerprint,
    code: &RoomCode,
) -> Vec<u8> {
    let label = match side {
        Side::Initiator => LABEL_I,
        Side::Responder => LABEL_R,
    };
    [label, binding, &fp_i.0, &fp_r.0, &code.0].concat()
}

pub fn room_proof(
    side: Side,
    secret: &RoomSecret,
    binding: &[u8; 32],
    fp_i: &Fingerprint,
    fp_r: &Fingerprint,
    code: &RoomCode,
) -> [u8; 32] {
    let key = hmac::Key::new(hmac::HMAC_SHA256, &secret.0);
    hmac::sign(&key, &proof_input(side, binding, fp_i, fp_r, code))
        .as_ref()
        .try_into()
        .expect("HMAC-SHA256 is 32 bytes")
}

#[allow(clippy::too_many_arguments)]
pub fn room_proof_ok(
    side: Side,
    secret: &RoomSecret,
    binding: &[u8; 32],
    fp_i: &Fingerprint,
    fp_r: &Fingerprint,
    code: &RoomCode,
    mac: &[u8; 32],
) -> bool {
    let key = hmac::Key::new(hmac::HMAC_SHA256, &secret.0);
    hmac::verify(&key, &proof_input(side, binding, fp_i, fp_r, code), mac).is_ok()
}

pub struct RoomArming {
    pub own: Fingerprint,
    pub peer: Fingerprint,
    pub code: RoomCode,
    pub secret: RoomSecret,
}

fn bound<S: AsyncRead + AsyncWrite + Unpin>(
    link: &PairingLink<S>,
    arming: &RoomArming,
) -> Result<[u8; 32], PairError> {
    if link.peer_fingerprint() != arming.peer {
        return Err(PairError::Mismatch);
    }
    Ok(link.channel_binding())
}

pub async fn initiate_room<S: AsyncRead + AsyncWrite + Unpin>(
    link: &mut PairingLink<S>,
    arming: RoomArming,
    name: &str,
) -> Result<String, PairError> {
    let b = bound(link, &arming)?;
    let (fi, fr, code, s) = (&arming.own, &arming.peer, &arming.code, &arming.secret);
    let mac = room_proof(Side::Initiator, s, &b, fi, fr, code);
    write_msg(&mut link.stream, &Msg::RoomProof { mac }).await?;
    let Msg::RoomProof { mac } = read_msg(&mut link.stream).await? else {
        return Err(PairError::Protocol);
    };
    if !room_proof_ok(Side::Responder, s, &b, fi, fr, code, &mac) {
        return Err(PairError::Protocol);
    }
    drop(arming);
    let ready = Msg::Ready {
        name: name.to_owned(),
    };
    write_msg(&mut link.stream, &ready).await?;
    let Msg::Ready { name: peer } = read_msg(&mut link.stream).await? else {
        return Err(PairError::Protocol);
    };
    checked(peer)
}

pub async fn respond_room<S: AsyncRead + AsyncWrite + Unpin>(
    link: &mut PairingLink<S>,
    arming: RoomArming,
    name: &str,
) -> Result<String, PairError> {
    let b = bound(link, &arming)?;
    let Msg::RoomProof { mac } = read_msg(&mut link.stream).await? else {
        return Err(PairError::Protocol);
    };
    let (fi, fr, code, s) = (&arming.peer, &arming.own, &arming.code, &arming.secret);
    if !room_proof_ok(Side::Initiator, s, &b, fi, fr, code, &mac) {
        return Err(PairError::Protocol);
    }
    let mac = room_proof(Side::Responder, s, &b, fi, fr, code);
    drop(arming);
    write_msg(&mut link.stream, &Msg::RoomProof { mac }).await?;
    let Msg::Ready { name: peer } = read_msg(&mut link.stream).await? else {
        return Err(PairError::Protocol);
    };
    let peer = checked(peer)?;
    let ready = Msg::Ready {
        name: name.to_owned(),
    };
    write_msg(&mut link.stream, &ready).await?;
    Ok(peer)
}

pub async fn confirm_room<S: AsyncRead + AsyncWrite + Unpin>(
    link: &mut PairingLink<S>,
) -> Result<(), PairError> {
    write_msg(&mut link.stream, &Msg::Confirm { accepted: true }).await?;
    match read_msg(&mut link.stream).await? {
        Msg::Confirm { accepted: true } => Ok(()),
        Msg::Confirm { accepted: false } => Err(PairError::Rejected),
        _ => Err(PairError::Protocol),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    fn vector() -> (RoomSecret, [u8; 32], Fingerprint, Fingerprint, RoomCode) {
        let secret = RoomSecret((1..=10).collect::<Vec<u8>>().try_into().unwrap());
        (
            secret,
            [0x11; 32],
            Fingerprint([0x22; 32]),
            Fingerprint([0x33; 32]),
            RoomCode(*b"0123ABCZ"),
        )
    }

    #[test]
    fn proofs_match_fixed_vectors() {
        let (secret, b, fi, fr, code) = vector();
        assert_eq!(
            hex(&room_proof(Side::Initiator, &secret, &b, &fi, &fr, &code)),
            "5a81c5c74f2c7f92c5e1b3437cecf176f41ad73cc2e70148709357a0df62f584"
        );
        assert_eq!(
            hex(&room_proof(Side::Responder, &secret, &b, &fi, &fr, &code)),
            "aa488298c500caae3472dc3dee0eb513ce6a0709138801a1e3a14a9a58f34e59"
        );
    }

    #[test]
    fn reflected_initiator_proof_is_refused_as_responder() {
        let (secret, b, fi, fr, code) = vector();
        let mac = room_proof(Side::Initiator, &secret, &b, &fi, &fr, &code);
        assert!(room_proof_ok(
            Side::Initiator,
            &secret,
            &b,
            &fi,
            &fr,
            &code,
            &mac
        ));
        assert!(!room_proof_ok(
            Side::Responder,
            &secret,
            &b,
            &fi,
            &fr,
            &code,
            &mac
        ));
    }

    #[test]
    fn proof_over_other_inputs_is_refused() {
        let (secret, b, fi, fr, code) = vector();
        let mac = room_proof(Side::Initiator, &secret, &b, &fi, &fr, &code);
        let mut b2 = b;
        b2[0] ^= 1;
        let mut fi2 = fi;
        fi2.0[31] ^= 1;
        let mut fr2 = fr;
        fr2.0[0] ^= 1;
        let code2 = RoomCode(*b"0123ABCY");
        let mut s2 = [0u8; 10];
        s2.copy_from_slice(&secret.0);
        s2[9] ^= 1;
        let secret2 = RoomSecret(s2);
        let side = Side::Initiator;
        assert!(!room_proof_ok(side, &secret, &b2, &fi, &fr, &code, &mac));
        assert!(!room_proof_ok(side, &secret, &b, &fi2, &fr, &code, &mac));
        assert!(!room_proof_ok(side, &secret, &b, &fi, &fr2, &code, &mac));
        assert!(!room_proof_ok(side, &secret, &b, &fi, &fr, &code2, &mac));
        assert!(!room_proof_ok(side, &secret2, &b, &fi, &fr, &code, &mac));
    }

    #[test]
    fn pairing_string_round_trips_and_encodes_known_bytes() {
        let (secret, _, _, _, _) = vector();
        let code = RoomCode::from_random([0x00, 0x44, 0x32, 0x14, 0xff]);
        assert_eq!(code.as_str(), "0123457Z");
        let shown = pairing_string(&code, &secret);
        assert_eq!(shown, "0123-457Z-0410-6105-0R3G-G28A");
        let (c, s) = parse_pairing_string(&shown).unwrap();
        assert_eq!(c.as_bytes(), code.as_bytes());
        assert_eq!(s.0, secret.0);
    }

    #[test]
    fn pairing_string_decodes_canonically() {
        let (c, s) = parse_pairing_string(" o123 457z-o4io-6l05-0r3g-g28a ").unwrap();
        assert_eq!(c.as_str(), "0123457Z");
        assert_eq!(s.0, vector().0.0);
    }

    #[test]
    fn pairing_string_refuses_bad_input() {
        for bad in [
            "",
            "0123457Z041061050R3GG28",
            "0123457Z041061050R3GG28AA",
            "0123457Z041061050R3GG28U",
            "0123457Z041061050R3GG28*",
            "0123457Z041061050R3GG2",
        ] {
            assert!(parse_pairing_string(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn draw_gives_separate_code_and_secret() {
        let (c1, s1) = draw().unwrap();
        let (c2, s2) = draw().unwrap();
        assert_ne!(c1.as_bytes(), c2.as_bytes());
        assert_ne!(s1.0, s2.0);
        assert!(c1.as_str().bytes().all(|b| ALPHABET.contains(&b)));
        assert_eq!(c1.as_str().len(), 8);
    }

    use crate::link::{PairingLink, tls_client};
    use crate::pairing::{Msg, read_msg, write_msg};
    use crate::tls::{Identity, Tls, Trust};
    use tokio::io::{AsyncWriteExt, DuplexStream, duplex};
    use tokio_rustls::{TlsAcceptor, TlsStream};

    struct Ends {
        init: PairingLink<DuplexStream>,
        resp: PairingLink<DuplexStream>,
        i: Fingerprint,
        r: Fingerprint,
    }

    async fn ends() -> Ends {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (near, far) = duplex(1 << 16);
        let (ta, tb) = (Tls::new(&a, Trust::Pairing), Tls::new(&b, Trust::Pairing));
        let acceptor = TlsAcceptor::from(tb.server());
        let (c, s) = tokio::join!(tls_client(near, &ta), acceptor.accept(far));
        Ends {
            init: PairingLink::new(TlsStream::Client(c.unwrap())).unwrap(),
            resp: PairingLink::new(TlsStream::Server(s.unwrap())).unwrap(),
            i: a.fingerprint(),
            r: b.fingerprint(),
        }
    }

    fn secret() -> RoomSecret {
        vector().0
    }

    fn code() -> RoomCode {
        RoomCode(*b"0123ABCZ")
    }

    fn arming(own: Fingerprint, peer: Fingerprint, secret: RoomSecret) -> RoomArming {
        RoomArming {
            own,
            peer,
            code: code(),
            secret,
        }
    }

    #[tokio::test]
    async fn room_exchange_trades_names() {
        let Ends {
            mut init,
            mut resp,
            i,
            r,
        } = ends().await;
        let (a, b) = tokio::join!(
            initiate_room(&mut init, arming(i, r, secret()), "browser"),
            respond_room(&mut resp, arming(r, i, secret()), "desk"),
        );
        assert_eq!(a.unwrap(), "desk");
        assert_eq!(b.unwrap(), "browser");
        let (a, b) = tokio::join!(confirm_room(&mut init), confirm_room(&mut resp));
        assert!(a.is_ok() && b.is_ok());
    }

    #[tokio::test]
    async fn responder_refuses_anything_but_a_proof_first() {
        let firsts = [
            Some(Msg::Hello {
                name: "x".into(),
                commit: [1; 32],
            }),
            Some(Msg::Nonce {
                name: "x".into(),
                nonce: [1; 32],
            }),
            Some(Msg::Reveal { nonce: [1; 32] }),
            Some(Msg::Proof {
                name: "x".into(),
                mac: [1; 32],
            }),
            None,
        ];
        for first in firsts {
            let Ends {
                mut init,
                mut resp,
                i,
                r,
            } = ends().await;
            match &first {
                Some(m) => write_msg(&mut init.stream, m).await.unwrap(),
                None => init.stream.write_all(&[0, 3, 1, 2, 3]).await.unwrap(),
            }
            let got = respond_room(&mut resp, arming(r, i, secret()), "desk").await;
            assert_eq!(got.unwrap_err(), PairError::Protocol);
            drop(resp);
            assert!(read_msg(&mut init.stream).await.is_err());
        }
    }

    #[tokio::test]
    async fn wrong_secret_ends_without_reply() {
        let Ends {
            mut init,
            mut resp,
            i,
            r,
        } = ends().await;
        let wrong = RoomSecret([9; 10]);
        let resp_side = async {
            let got = respond_room(&mut resp, arming(r, i, secret()), "desk").await;
            drop(resp);
            got
        };
        let (a, b) = tokio::join!(
            initiate_room(&mut init, arming(i, r, wrong), "browser"),
            resp_side,
        );
        assert_eq!(b.unwrap_err(), PairError::Protocol);
        assert!(a.is_err());
    }

    #[tokio::test]
    async fn bad_responder_proof_fails_initiator() {
        let Ends {
            mut init,
            mut resp,
            i,
            r,
        } = ends().await;
        let reflect = async {
            let m = read_msg(&mut resp.stream).await.unwrap();
            write_msg(&mut resp.stream, &m).await.unwrap();
            read_msg(&mut resp.stream).await
        };
        let a = async {
            let got = initiate_room(&mut init, arming(i, r, secret()), "browser").await;
            drop(init);
            got
        };
        let (a, after) = tokio::join!(a, reflect);
        assert_eq!(a.unwrap_err(), PairError::Protocol);
        assert!(after.is_err());
    }

    #[tokio::test]
    async fn certificate_other_than_room_peer_is_mismatch() {
        let Ends {
            mut init,
            mut resp,
            i,
            r,
        } = ends().await;
        let other = Identity::generate().fingerprint();
        let got = initiate_room(&mut init, arming(i, other, secret()), "browser").await;
        assert_eq!(got.unwrap_err(), PairError::Mismatch);
        let got = respond_room(&mut resp, arming(r, other, secret()), "desk").await;
        assert_eq!(got.unwrap_err(), PairError::Mismatch);
        drop(resp);
        assert!(read_msg(&mut init.stream).await.is_err());
    }

    #[tokio::test]
    async fn refused_confirm_is_rejected() {
        let Ends {
            mut init, mut resp, ..
        } = ends().await;
        let no = async {
            write_msg(&mut resp.stream, &Msg::Confirm { accepted: false })
                .await
                .unwrap();
            read_msg(&mut resp.stream).await.unwrap();
        };
        let (got, ()) = tokio::join!(confirm_room(&mut init), no);
        assert_eq!(got.unwrap_err(), PairError::Rejected);
    }

    #[tokio::test]
    async fn room_proof_frame_bytes() {
        let mut out = Vec::new();
        write_msg(&mut out, &Msg::RoomProof { mac: [7; 32] })
            .await
            .unwrap();
        let sevens = vec!["7"; 32].join(",");
        let json = format!(r#"{{"type":"roomProof","mac":[{sevens}]}}"#);
        let len = u16::try_from(json.len()).unwrap().to_be_bytes();
        assert_eq!(out, [&len[..], json.as_bytes()].concat());
    }

    #[test]
    fn secret_debug_hides_bytes() {
        assert_eq!(format!("{:?}", vector().0), "RoomSecret(..)");
    }
}
