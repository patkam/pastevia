#![cfg(target_arch = "wasm32")]

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use pastevia_proto::relay::{Frame, decode, encode};
use pastevia_proto::tls::{Fingerprint, Identity};
use pastevia_wasm::{Event, JsRuntime, JsSpawn, Runtime, WebPins, WebSession};
use wasm_bindgen_futures::spawn_local;
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};

wasm_bindgen_test_configure!(run_in_browser);

const THAI: &str = "สวัสดีครับ\nบรรทัดที่สอง";

type Map = Rc<RefCell<HashMap<[u8; 32], WebSession<JsRuntime>>>>;
type Events = Rc<RefCell<Vec<Event>>>;

fn web(
    map: &Map,
    id: Identity,
    at: Fingerprint,
    pins: &[(Fingerprint, &str)],
) -> (WebSession<JsRuntime>, Events) {
    let me = at.0;
    let pins = WebPins::new(pins.iter().map(|(f, n)| (*f, n.to_string())).collect());
    let routes = map.clone();
    let out = Box::new(move |b: Vec<u8>| {
        let routes = routes.clone();
        spawn_local(async move {
            if let Ok(Frame::Send(to, p)) = decode(&b) {
                let target = routes.borrow().get(&to).cloned();
                if let Some(t) = target {
                    t.receive(&encode(&Frame::Deliver(me, p)));
                }
            }
        });
    });
    let events: Events = Rc::default();
    let ev = events.clone();
    let session = WebSession::new(
        id,
        pins,
        "https://localhost".into(),
        JsRuntime,
        Arc::new(JsSpawn),
        out,
        Box::new(move |e| ev.borrow_mut().push(e)),
    );
    map.borrow_mut().insert(at.0, session.clone());
    session.receive(&encode(&Frame::Challenge([3; 32])));
    (session, events)
}

fn received(events: &Events) -> Vec<String> {
    events
        .borrow()
        .iter()
        .filter_map(|e| match e {
            Event::Received { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[wasm_bindgen_test]
async fn pinned_round_trip_in_the_browser() {
    let map = Map::default();
    let (a_id, b_id) = (Identity::generate(), Identity::generate());
    let (a_fp, b_fp) = (a_id.fingerprint(), b_id.fingerprint());
    let (a, a_events) = web(&map, a_id, a_fp, &[(b_fp, "b")]);
    let (b, b_events) = web(&map, b_id, b_fp, &[(a_fp, "a")]);
    assert_eq!(a.send_text(b_fp, THAI.into()).await, Ok(()));
    assert_eq!(received(&b_events), vec![THAI.to_owned()]);
    assert_eq!(b.send_text(a_fp, "back".into()).await, Ok(()));
    assert_eq!(received(&a_events), vec!["back".to_owned()]);
    JsRuntime.sleep(std::time::Duration::from_millis(50)).await;
    assert_eq!(received(&b_events).len(), 1);
}

#[wasm_bindgen_test]
async fn wrong_pin_is_refused_in_the_browser() {
    let map = Map::default();
    let (sender_id, expected_id, impostor_id) = (
        Identity::generate(),
        Identity::generate(),
        Identity::generate(),
    );
    let (sender_fp, expected_fp) = (sender_id.fingerprint(), expected_id.fingerprint());
    let (sender, _) = web(&map, sender_id, sender_fp, &[(expected_fp, "expected")]);
    let (_impostor, impostor_events) =
        web(&map, impostor_id, expected_fp, &[(sender_fp, "sender")]);
    assert_eq!(
        sender.send_text(expected_fp, THAI.into()).await,
        Err("device not trusted")
    );
    assert!(received(&impostor_events).is_empty());
}
