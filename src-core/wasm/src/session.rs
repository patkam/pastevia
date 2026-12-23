use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use pastevia_proto::protocol::MAX_TEXT_BYTES;
use pastevia_proto::relay::{Frame, Mux, Spawn, auth_frame, decode, encode};
use pastevia_proto::tls::{Fingerprint, Identity, Tls};
use tokio::io::DuplexStream;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::pins::WebPins;
use crate::runtime::Runtime;
use crate::text::{self, Fail};

const PING_AFTER: Duration = Duration::from_secs(30);
const SEEN: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Received {
        from: String,
        from_id: String,
        text: String,
    },
    Ready,
    Closed,
}

enum Phase {
    Waiting,
    Ready(Mux),
    Dead,
}

struct State {
    epoch: u64,
    phase: Phase,
    answered: bool,
}

struct Inner<R: Runtime> {
    identity: Identity,
    own_id: String,
    pins: WebPins,
    origin: String,
    rt: R,
    spawn: Arc<dyn Spawn>,
    out: Box<dyn Fn(Vec<u8>)>,
    events: Box<dyn Fn(Event)>,
    state: RefCell<State>,
    nacks: RefCell<HashMap<[u8; 32], u8>>,
    seen: RefCell<VecDeque<Uuid>>,
}

pub struct WebSession<R: Runtime> {
    inner: Rc<Inner<R>>,
}

impl<R: Runtime> Clone for WebSession<R> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

pub(crate) fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl<R: Runtime> WebSession<R> {
    pub fn new(
        identity: Identity,
        pins: WebPins,
        origin: String,
        rt: R,
        spawn: Arc<dyn Spawn>,
        out: Box<dyn Fn(Vec<u8>)>,
        events: Box<dyn Fn(Event)>,
    ) -> Self {
        let own_id = identity.device_id();
        Self {
            inner: Rc::new(Inner {
                identity,
                own_id,
                pins,
                origin,
                rt,
                spawn,
                out,
                events,
                state: RefCell::new(State {
                    epoch: 0,
                    phase: Phase::Waiting,
                    answered: false,
                }),
                nacks: RefCell::default(),
                seen: RefCell::default(),
            }),
        }
    }

    pub(crate) fn epoch(&self) -> u64 {
        self.inner.state.borrow().epoch
    }

    pub(crate) fn mux(&self) -> Option<Mux> {
        match &self.inner.state.borrow().phase {
            Phase::Ready(m) => Some(m.clone()),
            _ => None,
        }
    }

    pub(crate) fn pins(&self) -> &WebPins {
        &self.inner.pins
    }

    pub(crate) fn identity(&self) -> &Identity {
        &self.inner.identity
    }

    pub(crate) fn runtime(&self) -> &R {
        &self.inner.rt
    }

    pub fn receive(&self, message: &[u8]) {
        let frame = decode(message);
        if frame.is_ok() && self.first_answer() {
            (self.inner.events)(Event::Ready);
        }
        let mut st = self.inner.state.borrow_mut();
        let mux = match (&st.phase, frame) {
            (Phase::Waiting, Ok(Frame::Challenge(nonce))) => {
                let auth = auth_frame(&self.inner.identity, &nonce, &self.inner.origin);
                let Ok(auth) = auth else {
                    st.phase = Phase::Dead;
                    return;
                };
                let (mux, rx) = Mux::new(self.inner.spawn.clone());
                st.phase = Phase::Ready(mux);
                st.answered = false;
                let epoch = st.epoch;
                drop(st);
                (self.inner.out)(encode(&auth));
                (self.inner.out)(encode(&Frame::Hello(self.inner.pins.ids())));
                (self.inner.out)(encode(&Frame::Ping));
                self.forward(rx, epoch);
                return;
            }
            (Phase::Waiting, _) => {
                st.phase = Phase::Dead;
                return;
            }
            (Phase::Ready(_), Ok(Frame::Ping)) => {
                drop(st);
                (self.inner.out)(encode(&Frame::Pong));
                return;
            }
            (Phase::Ready(m), Ok(f)) => (m.clone(), f),
            _ => return,
        };
        let epoch = st.epoch;
        drop(st);
        let (mux, frame) = mux;
        let weak = Rc::downgrade(&self.inner);
        mux.route(
            frame,
            &self.inner.pins,
            &|_, stream| self.accept(stream, epoch),
            &|peer, reason| {
                if let Some(inner) = weak.upgrade() {
                    inner.nacks.borrow_mut().insert(peer, reason);
                }
            },
        );
    }

    fn first_answer(&self) -> bool {
        let mut st = self.inner.state.borrow_mut();
        let first = matches!(st.phase, Phase::Ready(_)) && !st.answered;
        st.answered |= first;
        first
    }

    fn forward(&self, mut rx: mpsc::Receiver<Frame>, epoch: u64) {
        let weak = Rc::downgrade(&self.inner);
        self.inner.rt.spawn(Box::pin(async move {
            while let Some(f) = rx.recv().await {
                let Some(inner) = weak.upgrade() else { break };
                if inner.state.borrow().epoch != epoch {
                    break;
                }
                (inner.out)(encode(&f));
            }
        }));
    }

    fn accept(&self, stream: DuplexStream, epoch: u64) {
        let weak: Weak<Inner<R>> = Rc::downgrade(&self.inner);
        let rt = self.inner.rt.clone();
        let own = self.inner.own_id.clone();
        let tls = Tls::pinned(&self.inner.identity, self.inner.pins.clone());
        self.inner.rt.spawn(Box::pin(async move {
            text::serve(&rt, stream, &own, &tls, |peer, id, text| {
                let Some(inner) = weak.upgrade() else { return };
                if inner.state.borrow().epoch != epoch {
                    return;
                }
                let mut seen = inner.seen.borrow_mut();
                if seen.contains(&id) {
                    return;
                }
                if seen.len() >= SEEN {
                    seen.pop_front();
                }
                seen.push_back(id);
                drop(seen);
                let from = inner.pins.name(&peer).unwrap_or_default();
                (inner.events)(Event::Received {
                    from,
                    from_id: hex(&peer.0),
                    text,
                });
            })
            .await;
        }));
    }

    pub fn closed(&self) {
        let old = {
            let mut st = self.inner.state.borrow_mut();
            st.epoch += 1;
            std::mem::replace(&mut st.phase, Phase::Waiting)
        };
        if let Phase::Ready(m) = old {
            m.end();
        }
        (self.inner.events)(Event::Closed);
    }

    pub async fn keepalive(&self) {
        let epoch = self.epoch();
        loop {
            self.inner.rt.sleep(PING_AFTER).await;
            if self.epoch() != epoch || self.mux().is_none() {
                return;
            }
            (self.inner.out)(encode(&Frame::Ping));
        }
    }

    pub async fn send_text(&self, to: Fingerprint, text: String) -> Result<(), &'static str> {
        if text.len() > MAX_TEXT_BYTES {
            return Err("text too large");
        }
        let mux = self.mux().ok_or("relay not connected")?;
        self.inner.nacks.borrow_mut().remove(&to.0);
        let tls = Tls::pinned(&self.inner.identity, self.inner.pins.clone());
        let sent = text::send(
            &self.inner.rt,
            mux.dial(to),
            to,
            &self.inner.own_id,
            &tls,
            text,
        )
        .await;
        sent.map_err(|f| match f {
            Fail::Untrusted => "device not trusted",
            _ if self.inner.nacks.borrow_mut().remove(&to.0) == Some(1) => "device offline",
            Fail::NoReply => "no reply",
            Fail::Other => "send failed",
        })
    }
}
