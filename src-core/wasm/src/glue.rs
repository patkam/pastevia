use std::cell::Cell;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use js_sys::{Function, Object, Promise, Reflect, Uint8Array};
use pastevia_proto::relay::{Spawn, Task};
use pastevia_proto::tls::{Fingerprint, Identity};
use pastevia_proto::valid_name;
use serde::Deserialize;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, future_to_promise, spawn_local};

use crate::pins::WebPins;
use crate::runtime::Runtime;
use crate::session::{Event, WebSession, hex};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = setTimeout)]
    fn set_timeout(f: &Function, ms: i32) -> JsValue;
}

pub struct JsSleep(JsFuture);

impl Future for JsSleep {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        Pin::new(&mut self.0).poll(cx).map(|_| ())
    }
}

#[derive(Clone)]
pub struct JsRuntime;

impl Runtime for JsRuntime {
    type Sleep = JsSleep;

    fn sleep(&self, d: Duration) -> JsSleep {
        let ms = i32::try_from(d.as_millis()).unwrap_or(i32::MAX);
        JsSleep(JsFuture::from(Promise::new(&mut |resolve, _| {
            set_timeout(&resolve, ms);
        })))
    }

    fn spawn(&self, task: Pin<Box<dyn Future<Output = ()>>>) {
        spawn_local(task);
    }
}

pub struct JsSpawn;

impl Spawn for JsSpawn {
    fn spawn(&self, task: Task) {
        spawn_local(task);
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PinEntry {
    id: String,
    name: String,
}

fn unhex32(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

fn parse_pins(json: &str) -> Result<Vec<(Fingerprint, String)>, JsError> {
    let list: Vec<PinEntry> = serde_json::from_str(json).map_err(|_| JsError::new("bad pins"))?;
    list.into_iter()
        .map(|p| match unhex32(&p.id) {
            Some(id) if valid_name(&p.name) => Ok((Fingerprint(id), p.name)),
            _ => Err(JsError::new("bad pins")),
        })
        .collect()
}

fn object(fields: &[(&str, &str)]) -> JsValue {
    let o = Object::new();
    for (k, v) in fields {
        let _ = Reflect::set(&o, &JsValue::from_str(k), &JsValue::from_str(v));
    }
    o.into()
}

fn event_value(e: Event) -> JsValue {
    match e {
        Event::Ready => object(&[("type", "ready")]),
        Event::Closed => object(&[("type", "closed")]),
        Event::Received {
            from,
            from_id,
            text,
        } => object(&[
            ("type", "received"),
            ("from", &from),
            ("fromId", &from_id),
            ("text", &text),
        ]),
    }
}

#[wasm_bindgen]
pub fn generate_identity() -> Vec<u8> {
    Identity::generate().to_bytes()
}

#[wasm_bindgen]
pub fn identity_device_id(identity: &[u8]) -> Result<String, JsError> {
    Identity::from_bytes(identity)
        .map(|i| hex(&i.fingerprint().0))
        .map_err(|_| JsError::new("bad identity"))
}

#[wasm_bindgen]
pub fn room_code_hash(pairing: &str) -> Option<String> {
    crate::pair::room_code_hash(pairing)
}

#[wasm_bindgen]
pub struct Client {
    session: WebSession<JsRuntime>,
    alive: Cell<Option<u64>>,
}

#[wasm_bindgen]
impl Client {
    #[wasm_bindgen(constructor)]
    pub fn new(
        identity: &[u8],
        pins: &str,
        origin: String,
        send: Function,
        on_event: Function,
    ) -> Result<Client, JsError> {
        let identity = Identity::from_bytes(identity).map_err(|_| JsError::new("bad identity"))?;
        let pins = WebPins::new(parse_pins(pins)?);
        let out = Box::new(move |b: Vec<u8>| {
            let _ = send.call1(&JsValue::NULL, &Uint8Array::from(&b[..]));
        });
        let events = Box::new(move |e: Event| {
            let _ = on_event.call1(&JsValue::NULL, &event_value(e));
        });
        let session = WebSession::new(
            identity,
            pins,
            origin,
            JsRuntime,
            Arc::new(JsSpawn),
            out,
            events,
        );
        Ok(Client {
            session,
            alive: Cell::new(None),
        })
    }

    pub fn receive(&self, frame: &[u8]) {
        self.session.receive(frame);
        let epoch = self.session.epoch();
        if self.session.mux().is_some() && self.alive.get() != Some(epoch) {
            self.alive.set(Some(epoch));
            let s = self.session.clone();
            spawn_local(async move { s.keepalive().await });
        }
    }

    pub fn closed(&self) {
        self.session.closed();
    }

    pub fn send_text(&self, to: String, text: String) -> Promise {
        let s = self.session.clone();
        future_to_promise(async move {
            let to = unhex32(&to).ok_or_else(|| JsValue::from_str("send failed"))?;
            s.send_text(Fingerprint(to), text)
                .await
                .map(|()| JsValue::UNDEFINED)
                .map_err(JsValue::from_str)
        })
    }

    pub fn pair(&self, pairing: String, name: String) -> Promise {
        let s = self.session.clone();
        future_to_promise(async move {
            if !valid_name(&name) {
                return Err(JsValue::from_str("pairing failed"));
            }
            let (id, peer) = s.pair(&pairing, &name).await.map_err(JsValue::from_str)?;
            Ok(object(&[("id", &id), ("name", &peer)]))
        })
    }
}
