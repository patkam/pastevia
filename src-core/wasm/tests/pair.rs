#![cfg(not(target_arch = "wasm32"))]

mod switch;

use std::time::{Duration, Instant};

use pastevia_lib::transport::pairing::PairError;
use pastevia_lib::transport::{Kind, Peer};
use pastevia_proto::relay::{Frame, ROLE_ACCEPTOR, ROLE_DIALER};
use pastevia_proto::room::{draw, pairing_string};
use pastevia_proto::tls::{Identity, PinSet};
use pastevia_wasm::{Event, room_code_hash};
use switch::{Switch, hex, local};
use tokio::sync::oneshot;

fn sends_with_role(frames: &[Frame], role: u8) -> usize {
    frames
        .iter()
        .filter(|f| matches!(f, Frame::Send(_, p) if p[0] == role))
        .count()
}

fn joins(frames: &[Frame]) -> usize {
    frames
        .iter()
        .filter(|f| matches!(f, Frame::RoomJoin(_)))
        .count()
}

#[tokio::test]
async fn browser_and_desktop_pair_as_web() {
    local(async {
        let sw = Switch::default();
        let desk = sw.desktop(&[]).await;
        let web = sw.web(Identity::generate(), &[]);
        web.login().await;
        let (tx, rx) = oneshot::channel();
        let (d, w) = tokio::join!(
            desk.pair(move |s| {
                let _ = tx.send(s);
            }),
            async { web.session.pair(&rx.await.unwrap(), "browser").await }
        );
        assert_eq!(w, Ok((hex(&desk.fp.0), "desk".to_owned())));
        let expected = Peer {
            fingerprint: web.fp,
            name: "browser".into(),
            kind: Kind::Web,
            origin: pastevia_lib::transport::Origin::Lan,
        };
        assert_eq!(d.unwrap(), expected);
        assert_eq!(web.pins.trusted(), vec![(desk.fp, "desk".to_owned())]);
        assert!(web.pins.contains(&desk.fp));
        assert_eq!(desk.peers.list(), vec![expected]);
    })
    .await;
}

#[tokio::test]
async fn invalid_string_sends_nothing() {
    local(async {
        let web = Switch::default().web(Identity::generate(), &[]);
        web.login().await;
        let before = web.sent().len();
        assert_eq!(
            web.session.pair("0123-457Z", "browser").await,
            Err("check the pairing code")
        );
        assert_eq!(web.sent().len(), before);
    })
    .await;
}

#[tokio::test]
async fn pairing_needs_a_relay_session() {
    local(async {
        let (code, secret) = draw().unwrap();
        let web = Switch::default().web(Identity::generate(), &[]);
        let s = pairing_string(&code, &secret);
        assert_eq!(
            web.session.pair(&s, "browser").await,
            Err("relay not connected")
        );
    })
    .await;
}

#[tokio::test]
async fn wrong_secret_times_out_and_pins_nothing() {
    local(async {
        let sw = Switch::default();
        let desk = sw.desktop(&[]).await;
        let web = sw.web(Identity::generate(), &[]);
        web.login().await;
        let (tx, rx) = oneshot::channel();
        let started = Instant::now();
        let (d, w) = tokio::join!(
            desk.pair(move |s| {
                let _ = tx.send(s);
            }),
            async {
                let mut s: String = rx.await.unwrap();
                let last = s.pop().unwrap();
                s.push(if last == 'A' { 'B' } else { 'A' });
                let limit = Duration::from_millis(300);
                web.session.pair_within(&s, "browser", limit).await
            }
        );
        assert_eq!(w, Err("pairing timed out"));
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(d.unwrap_err(), PairError::Protocol);
        assert!(web.pins.trusted().is_empty());
        assert!(desk.peers.list().is_empty());
    })
    .await;
}

#[tokio::test]
async fn dropped_session_cancels_pairing() {
    local(async {
        let web = Switch::default().web(Identity::generate(), &[]);
        web.login().await;
        let (code, secret) = draw().unwrap();
        let s = pairing_string(&code, &secret);
        let (got, ()) = tokio::join!(web.session.pair(&s, "browser"), async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            web.session.closed();
        });
        assert_eq!(got, Err("pairing cancelled"));
        assert_eq!(web.event().await, Event::Closed);
        web.login().await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        let sent = web.sent();
        assert_eq!(joins(&sent), 1);
        assert_eq!(sends_with_role(&sent, ROLE_DIALER), 0);
    })
    .await;
}

#[tokio::test]
async fn frames_from_a_later_session_are_ignored() {
    local(async {
        let desk = Identity::generate().fingerprint();
        let web = Switch::default().web(Identity::generate(), &[]);
        web.login().await;
        let (code, secret) = draw().unwrap();
        let s = pairing_string(&code, &secret);
        let (got, ()) = tokio::join!(web.session.pair(&s, "browser"), async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            web.session.closed();
            web.inject(Frame::Challenge(switch::NONCE));
            tokio::time::sleep(Duration::from_millis(50)).await;
            web.inject(Frame::RoomPeer(desk.0));
        });
        assert_eq!(got, Err("pairing cancelled"));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(sends_with_role(&web.sent(), ROLE_DIALER), 0);
    })
    .await;
}

#[tokio::test]
async fn room_errors_map_to_fixed_strings() {
    local(async {
        let web = Switch::default().web(Identity::generate(), &[]);
        web.login().await;
        let cases = [
            (1, "pairing code not found"),
            (2, "pairing code already used"),
            (3, "pairing expired"),
            (9, "pairing failed"),
        ];
        for (byte, want) in cases {
            let (code, secret) = draw().unwrap();
            let s = pairing_string(&code, &secret);
            let (got, ()) = tokio::join!(web.session.pair(&s, "browser"), async {
                tokio::time::sleep(Duration::from_millis(20)).await;
                web.inject(Frame::RoomError(byte));
            });
            assert_eq!(got, Err(want), "room error {byte}");
        }
    })
    .await;
}

#[tokio::test]
async fn room_peer_never_reaches_browser_receiver() {
    local(async {
        let desk = Identity::generate().fingerprint();
        let web = Switch::default().web(Identity::generate(), &[(desk, "desk")]);
        web.login().await;
        let (code, secret) = draw().unwrap();
        let s = pairing_string(&code, &secret);
        let limit = Duration::from_millis(400);
        let (got, ()) = tokio::join!(web.session.pair_within(&s, "browser", limit), async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            web.inject(Frame::RoomPeer(desk.0));
            let mut payload = vec![ROLE_DIALER, 0, 0, 0, 9];
            payload.extend_from_slice(b"\x16\x03\x01\x00\x05hello");
            web.inject(Frame::Deliver(desk.0, payload));
        });
        assert!(got.is_err());
        assert!(web.no_event());
        assert_eq!(sends_with_role(&web.sent(), ROLE_ACCEPTOR), 0);
    })
    .await;
}

#[test]
fn room_code_hash_is_stable() {
    let (code, secret) = draw().unwrap();
    let s = pairing_string(&code, &secret);
    let loose = s.to_lowercase().replace('0', "o").replace('1', "l");
    let h = room_code_hash(&s).unwrap();
    assert_eq!(h.len(), 64);
    assert_eq!(room_code_hash(&loose), Some(h.clone()));
    let (other, _) = draw().unwrap();
    assert_ne!(room_code_hash(&pairing_string(&other, &secret)), Some(h));
    assert_eq!(room_code_hash("0123-457Z"), None);
}
