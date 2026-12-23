#![cfg(not(target_arch = "wasm32"))]

mod switch;

use std::time::Duration;

use pastevia_lib::transport::{Delivery, Kind};
use pastevia_proto::relay::Frame;
use pastevia_proto::tls::{Identity, PinSet};
use pastevia_wasm::{Event, WebPins};
use switch::{NONCE, ORIGIN, Switch, hex, local, verifies};
use uuid::Uuid;

const THAI: &str = "สวัสดีครับ\nบรรทัดที่สอง";

#[tokio::test]
async fn session_logs_in_and_says_hello() {
    local(async {
        let desk = Identity::generate().fingerprint();
        let web = Switch::default().web(Identity::generate(), &[(desk, "desk")]);
        web.login().await;
        let sent = web.sent();
        let Frame::Auth { cert, sig } = &sent[0] else {
            panic!("first frame is not AUTH: {sent:?}");
        };
        assert!(verifies(cert, &NONCE, ORIGIN, sig));
        assert_eq!(sent[1], Frame::Hello(vec![desk.0]));
        assert_eq!(sent[2], Frame::Ping);
        assert_eq!(sent.len(), 3);
    })
    .await;
}

#[tokio::test]
async fn ready_waits_for_the_relay_to_answer() {
    local(async {
        let web = Switch::default().web(Identity::generate(), &[]);
        web.inject(Frame::Challenge([9; 32]));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(web.sent().len(), 3);
        assert!(web.no_event());
        web.inject(Frame::Pong);
        assert_eq!(web.event().await, Event::Ready);
        web.inject(Frame::Pong);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(web.no_event());
    })
    .await;
}

#[tokio::test]
async fn wrong_first_message_closes_the_session() {
    local(async {
        let web = Switch::default().web(Identity::generate(), &[]);
        web.inject(Frame::Ping);
        web.inject(Frame::Challenge(NONCE));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(web.sent().is_empty());
        assert!(web.no_event());
    })
    .await;
}

#[tokio::test]
async fn relay_ping_gets_pong_and_malformed_frames_are_ignored() {
    local(async {
        let web = Switch::default().web(Identity::generate(), &[]);
        web.login().await;
        web.session.receive(&[0xff, 1, 2]);
        web.inject(Frame::Ping);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(web.sent().last(), Some(&Frame::Pong));
    })
    .await;
}

#[tokio::test]
async fn text_reaches_a_desktop_and_is_acked() {
    local(async {
        let sw = Switch::default();
        let web_id = Identity::generate();
        let mut desk = sw
            .desktop(&[(web_id.fingerprint(), "browser", Kind::Web)])
            .await;
        let web = sw.web(web_id, &[(desk.fp, "desk")]);
        web.login().await;
        assert_eq!(web.session.send_text(desk.fp, THAI.into()).await, Ok(()));
        let Delivery::Text { text, .. } = desk.next().await else {
            panic!("not text");
        };
        assert_eq!(text, THAI);
        assert!(desk.nothing());
    })
    .await;
}

#[tokio::test]
async fn text_misrouted_to_another_pinned_device_is_refused() {
    local(async {
        let sw = Switch::default();
        let web_id = Identity::generate();
        let pin = [(web_id.fingerprint(), "browser", Kind::Web)];
        let mut a = sw.desktop(&pin).await;
        let mut b = sw.desktop(&pin).await;
        let web = sw.web(web_id, &[(a.fp, "a"), (b.fp, "b")]);
        web.login().await;
        sw.swap(a.fp, b.fp);
        assert_eq!(
            web.session.send_text(a.fp, THAI.into()).await,
            Err("device not trusted")
        );
        assert!(a.nothing() && b.nothing());
    })
    .await;
}

#[tokio::test]
async fn finished_sends_free_their_slots() {
    local(async {
        let sw = Switch::default();
        let web_id = Identity::generate();
        let mut desk = sw
            .desktop(&[(web_id.fingerprint(), "browser", Kind::Web)])
            .await;
        let web = sw.web(web_id, &[(desk.fp, "desk")]);
        web.login().await;
        for n in 0..4 {
            let sent = web.session.send_text(desk.fp, n.to_string()).await;
            assert_eq!(sent, Ok(()), "text {n}");
            desk.next().await;
        }
    })
    .await;
}

#[tokio::test]
async fn desktop_text_reaches_the_page_once() {
    local(async {
        let sw = Switch::default();
        let web_id = Identity::generate();
        let desk = sw
            .desktop(&[(web_id.fingerprint(), "browser", Kind::Web)])
            .await;
        let web = sw.web(web_id, &[(desk.fp, "desk")]);
        web.login().await;
        let id = Uuid::new_v4();
        assert_eq!(desk.send(web.fp, id, THAI).await, Ok(()));
        assert_eq!(
            web.event().await,
            Event::Received {
                from: "desk".into(),
                from_id: hex(&desk.fp.0),
                text: THAI.into(),
            }
        );
        assert_eq!(desk.send(web.fp, id, THAI).await, Ok(()));
        assert!(web.no_event());
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn unpinned_sender_is_dropped() {
    local(async {
        let sw = Switch::default();
        let quiet = sw.web(Identity::generate(), &[]);
        quiet.login().await;
        let loud = sw.web(Identity::generate(), &[(quiet.fp, "quiet")]);
        loud.login().await;
        assert!(loud.session.send_text(quiet.fp, THAI.into()).await.is_err());
        assert!(quiet.no_event());
        assert_eq!(quiet.sends(), 0);
    })
    .await;
}

#[tokio::test]
async fn pending_pin_is_not_trusted() {
    local(async {
        let fp = Identity::generate().fingerprint();
        let pins = WebPins::new(vec![]);
        pins.add_pending(fp, "desk".into());
        assert!(!pins.contains(&fp));
        let web = Switch::default().web_with(Identity::generate(), pins.clone());
        web.login().await;
        web.session.closed();
        assert_eq!(web.event().await, Event::Closed);
        web.login().await;
        assert!(pins.promote(&fp));
        assert!(pins.contains(&fp));
        assert_eq!(pins.trusted(), vec![(fp, "desk".to_owned())]);
        let hellos: Vec<Frame> = web
            .sent()
            .into_iter()
            .filter(|f| matches!(f, Frame::Hello(_)))
            .collect();
        assert_eq!(hellos, vec![Frame::Hello(vec![]), Frame::Hello(vec![])]);
        assert!(!pins.promote(&fp));
    })
    .await;
}

#[tokio::test]
async fn dropped_pending_pin_cannot_be_promoted() {
    let fp = Identity::generate().fingerprint();
    let pins = WebPins::new(vec![]);
    pins.add_pending(fp, "desk".into());
    pins.drop_pending(&fp);
    assert!(!pins.promote(&fp));
    assert!(pins.trusted().is_empty());
}

#[tokio::test]
async fn oversize_text_is_refused_before_dialing() {
    local(async {
        let desk = Identity::generate().fingerprint();
        let web = Switch::default().web(Identity::generate(), &[(desk, "desk")]);
        web.login().await;
        let big = "a".repeat(64 * 1024 + 1);
        assert_eq!(
            web.session.send_text(desk, big).await,
            Err("text too large")
        );
        assert_eq!(web.sends(), 0);
    })
    .await;
}

#[tokio::test]
async fn offline_device_is_reported() {
    local(async {
        let ghost = Identity::generate().fingerprint();
        let web = Switch::default().web(Identity::generate(), &[(ghost, "ghost")]);
        web.login().await;
        assert_eq!(
            web.session.send_text(ghost, THAI.into()).await,
            Err("device offline")
        );
    })
    .await;
}

#[tokio::test]
async fn closed_session_refuses_sends() {
    local(async {
        let desk = Identity::generate().fingerprint();
        let web = Switch::default().web(Identity::generate(), &[(desk, "desk")]);
        assert_eq!(
            web.session.send_text(desk, "x".into()).await,
            Err("relay not connected")
        );
        web.login().await;
        web.session.closed();
        assert_eq!(web.event().await, Event::Closed);
        assert_eq!(
            web.session.send_text(desk, "x".into()).await,
            Err("relay not connected")
        );
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn keepalive_pings_until_closed() {
    local(async {
        let web = Switch::default().web(Identity::generate(), &[]);
        web.login().await;
        let at_login = web.sent().len();
        let s = web.session.clone();
        let task = tokio::task::spawn_local(async move { s.keepalive().await });
        tokio::time::sleep(Duration::from_secs(31)).await;
        assert_eq!(web.sent().last(), Some(&Frame::Ping));
        web.session.closed();
        tokio::time::sleep(Duration::from_secs(31)).await;
        assert!(task.is_finished());
        let after = web.sent()[at_login..].to_vec();
        assert_eq!(after, vec![Frame::Ping]);
    })
    .await;
}
