use std::time::Duration;

use pastevia_proto::link::{self, Link, TransportError};
use pastevia_proto::protocol::{Body, Envelope, Reason};
use pastevia_proto::tls::{Fingerprint, Tls};
use tokio::io::DuplexStream;
use uuid::Uuid;

use crate::runtime::{Runtime, within};

pub(crate) const CONNECT: Duration = Duration::from_secs(5);
pub(crate) const REPLY: Duration = Duration::from_secs(5);
pub(crate) const CLOSE: Duration = Duration::from_secs(1);
pub(crate) const HEARTBEAT: Duration = Duration::from_secs(15);

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Fail {
    Untrusted,
    NoReply,
    Other,
}

fn fail(e: TransportError) -> Fail {
    match e {
        TransportError::Untrusted | TransportError::Refused => Fail::Untrusted,
        _ => Fail::Other,
    }
}

fn envelope(own: &str, seq: &mut u64, message_id: Uuid, body: Body) -> Envelope {
    let e = Envelope {
        message_id,
        origin_device_id: own.to_owned(),
        sequence: *seq,
        body,
    };
    *seq += 1;
    e
}

async fn greet<R: Runtime, L: Link>(
    rt: &R,
    link: &mut L,
    own: &str,
    seq: &mut u64,
) -> Result<(), TransportError> {
    link.send(&envelope(own, seq, Uuid::new_v4(), Body::Hello))
        .await?;
    let e = within(rt, REPLY, link.recv())
        .await
        .ok_or(TransportError::Timeout)??;
    if e.body != Body::Hello || e.origin_device_id == own {
        return Err(TransportError::Unexpected);
    }
    Ok(())
}

pub(crate) async fn send<R: Runtime>(
    rt: &R,
    io: DuplexStream,
    to: Fingerprint,
    own: &str,
    tls: &Tls,
    text: String,
) -> Result<(), Fail> {
    let mut link = within(rt, CONNECT, link::client(io, own, tls))
        .await
        .ok_or(Fail::Other)?
        .map_err(fail)?;
    let sent = if link.peer_fingerprint() == to {
        exchange(rt, &mut link, own, text).await
    } else {
        Err(Fail::Untrusted)
    };
    within(rt, CLOSE, link.close()).await;
    sent
}

async fn exchange<R: Runtime, L: Link>(
    rt: &R,
    link: &mut L,
    own: &str,
    text: String,
) -> Result<(), Fail> {
    let mut seq = 0;
    greet(rt, link, own, &mut seq).await.map_err(fail)?;
    let id = Uuid::new_v4();
    let sync = envelope(own, &mut seq, id, Body::ClipboardSync { text });
    link.send(&sync).await.map_err(fail)?;
    match within(rt, REPLY, link.recv()).await {
        None => Err(Fail::NoReply),
        Some(Ok(Envelope {
            body: Body::Ack { message_id },
            ..
        })) if message_id == id => Ok(()),
        Some(Ok(_)) => Err(Fail::Other),
        Some(Err(e)) => Err(fail(e)),
    }
}

pub(crate) async fn serve<R: Runtime>(
    rt: &R,
    io: DuplexStream,
    own: &str,
    tls: &Tls,
    deliver: impl Fn(Fingerprint, Uuid, String),
) {
    let Some(Ok(mut link)) = within(rt, CONNECT, link::server(io, own, tls)).await else {
        return;
    };
    let mut seq = 0;
    if greet(rt, &mut link, own, &mut seq).await.is_err() {
        return;
    }
    let peer = link.peer_fingerprint();
    loop {
        let Some(Ok(e)) = within(rt, HEARTBEAT + REPLY, link.recv()).await else {
            return;
        };
        let reply = match e.body {
            Body::Ping => Body::Pong,
            Body::ClipboardSync { text } => {
                deliver(peer, e.message_id, text);
                Body::Ack {
                    message_id: e.message_id,
                }
            }
            _ => {
                let reject = Body::Reject {
                    message_id: Some(e.message_id),
                    reason: Reason::UnsupportedType,
                };
                let _ = link
                    .send(&envelope(own, &mut seq, Uuid::new_v4(), reject))
                    .await;
                return;
            }
        };
        if link
            .send(&envelope(own, &mut seq, Uuid::new_v4(), reply))
            .await
            .is_err()
        {
            return;
        }
    }
}
