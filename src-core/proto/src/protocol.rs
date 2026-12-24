use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::mime::Mime;
use crate::tls::Fingerprint;
use crate::{is_device_id, valid_name};

pub const VERSION: u32 = 1;
pub const MAX_TEXT_BYTES: usize = 64 * 1024;
pub const MAX_FRAME: usize = 6 * MAX_TEXT_BYTES + 4 * 1024;
pub const CHUNK_BYTES: usize = 48 * 1024;

const MIME_TEXT: &str = "text/plain";
pub const MAX_MEMBERS: usize = 64;
pub const MAX_REVOKED: usize = 4096;
const KNOWN: [&str; 8] = [
    "hello",
    "clipboard.sync",
    "clipboard.chunk",
    "ack",
    "reject",
    "ping",
    "pong",
    "members",
];
const RESERVED: [&str; 2] = ["pair.request", "pair.response"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Envelope {
    pub message_id: Uuid,
    pub origin_device_id: String,
    pub sequence: u64,
    pub body: Body,
}

#[derive(Clone, PartialEq, Eq)]
pub enum Body {
    Hello,
    ClipboardSync {
        text: String,
    },
    ClipboardChunk {
        transfer_id: Uuid,
        index: u32,
        count: u32,
        mime: Mime,
        size: u64,
        data: Vec<u8>,
    },
    Ack {
        message_id: Uuid,
    },
    Reject {
        message_id: Option<Uuid>,
        reason: Reason,
    },
    Ping,
    Pong,
    Members(Members),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Known {
    pub fingerprint: Fingerprint,
    pub name: String,
    pub by: Option<Fingerprint>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Members {
    pub approved: Vec<(Fingerprint, String)>,
    pub known: Vec<Known>,
    pub left: Vec<Fingerprint>,
    pub revoked: Vec<Fingerprint>,
}

impl std::fmt::Debug for Body {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Body::Hello => f.write_str("Hello"),
            Body::ClipboardSync { text } => f
                .debug_struct("ClipboardSync")
                .field("len", &text.len())
                .finish(),
            Body::ClipboardChunk {
                transfer_id,
                index,
                count,
                mime,
                size,
                data,
            } => f
                .debug_struct("ClipboardChunk")
                .field("transfer_id", transfer_id)
                .field("index", index)
                .field("count", count)
                .field("mime", mime)
                .field("size", size)
                .field("len", &data.len())
                .finish(),
            Body::Ack { message_id } => f
                .debug_struct("Ack")
                .field("message_id", message_id)
                .finish(),
            Body::Reject { message_id, reason } => f
                .debug_struct("Reject")
                .field("message_id", message_id)
                .field("reason", reason)
                .finish(),
            Body::Ping => f.write_str("Ping"),
            Body::Pong => f.write_str("Pong"),
            Body::Members(m) => f
                .debug_struct("Members")
                .field("approved", &m.approved.len())
                .field("known", &m.known.len())
                .field("left", &m.left.len())
                .field("revoked", &m.revoked.len())
                .finish(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    UnsupportedVersion,
    UnknownType,
    UnsupportedType,
    Malformed,
    InvalidUtf8,
    TooLarge,
    UnsupportedMime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rejection {
    pub message_id: Option<Uuid>,
    pub reason: Reason,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Raw {
    version: u32,
    message_id: Uuid,
    origin_device_id: String,
    #[serde(rename = "type")]
    kind: String,
    sequence: u64,
    payload: Value,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SyncPayload {
    mime_type: String,
    size: u64,
    text: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChunkPayload {
    transfer_id: Uuid,
    index: u32,
    count: u32,
    mime_type: String,
    size: u64,
    data: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AckPayload {
    message_id: Uuid,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RejectPayload {
    message_id: Option<Uuid>,
    reason: Reason,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ApprovedPayload {
    fp: String,
    name: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct KnownPayload {
    fp: String,
    name: String,
    by: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MembersPayload {
    approved: Vec<ApprovedPayload>,
    known: Vec<KnownPayload>,
    left: Vec<String>,
    revoked: Vec<String>,
}

impl From<&Members> for MembersPayload {
    fn from(m: &Members) -> Self {
        Self {
            approved: m
                .approved
                .iter()
                .map(|(fp, name)| ApprovedPayload {
                    fp: fp.hex(),
                    name: name.clone(),
                })
                .collect(),
            known: m
                .known
                .iter()
                .map(|k| KnownPayload {
                    fp: k.fingerprint.hex(),
                    name: k.name.clone(),
                    by: k.by.map(|by| by.hex()),
                })
                .collect(),
            left: m.left.iter().map(Fingerprint::hex).collect(),
            revoked: m.revoked.iter().map(Fingerprint::hex).collect(),
        }
    }
}

impl MembersPayload {
    fn check(self) -> Result<Members, Reason> {
        if self.approved.len() > MAX_MEMBERS
            || self.known.len() > MAX_MEMBERS
            || self.left.len() > MAX_MEMBERS
            || self.revoked.len() > MAX_REVOKED
        {
            return Err(Reason::TooLarge);
        }
        let fp = |s: &String| Fingerprint::from_hex(s).ok_or(Reason::Malformed);
        let named = |name: String| {
            if valid_name(&name) {
                Ok(name)
            } else {
                Err(Reason::Malformed)
            }
        };
        Ok(Members {
            approved: self
                .approved
                .into_iter()
                .map(|a| Ok((fp(&a.fp)?, named(a.name)?)))
                .collect::<Result<_, _>>()?,
            known: self
                .known
                .into_iter()
                .map(|k| {
                    Ok(Known {
                        fingerprint: fp(&k.fp)?,
                        name: named(k.name)?,
                        by: k.by.as_ref().map(fp).transpose()?,
                    })
                })
                .collect::<Result<_, _>>()?,
            left: self.left.iter().map(fp).collect::<Result<_, _>>()?,
            revoked: self.revoked.iter().map(fp).collect::<Result<_, _>>()?,
        })
    }
}

impl Envelope {
    pub fn ack(&self, own_id: &str, sequence: u64) -> Envelope {
        reply(
            own_id,
            sequence,
            Body::Ack {
                message_id: self.message_id,
            },
        )
    }
}

impl Rejection {
    pub fn reply(&self, own_id: &str, sequence: u64) -> Envelope {
        reply(
            own_id,
            sequence,
            Body::Reject {
                message_id: self.message_id,
                reason: self.reason,
            },
        )
    }
}

fn reply(own_id: &str, sequence: u64, body: Body) -> Envelope {
    Envelope {
        message_id: Uuid::new_v4(),
        origin_device_id: own_id.to_owned(),
        sequence,
        body,
    }
}

pub fn encode(envelope: &Envelope) -> Vec<u8> {
    let (kind, payload) = match &envelope.body {
        Body::Hello => ("hello", serde_json::to_value(Empty {})),
        Body::ClipboardSync { text } => (
            "clipboard.sync",
            serde_json::to_value(SyncPayload {
                mime_type: MIME_TEXT.to_owned(),
                size: text.len() as u64,
                text: text.clone(),
            }),
        ),
        Body::ClipboardChunk {
            transfer_id,
            index,
            count,
            mime,
            size,
            data,
        } => (
            "clipboard.chunk",
            serde_json::to_value(ChunkPayload {
                transfer_id: *transfer_id,
                index: *index,
                count: *count,
                mime_type: mime.as_str().to_owned(),
                size: *size,
                data: STANDARD.encode(data),
            }),
        ),
        Body::Ack { message_id } => (
            "ack",
            serde_json::to_value(AckPayload {
                message_id: *message_id,
            }),
        ),
        Body::Reject { message_id, reason } => (
            "reject",
            serde_json::to_value(RejectPayload {
                message_id: *message_id,
                reason: *reason,
            }),
        ),
        Body::Ping => ("ping", serde_json::to_value(Empty {})),
        Body::Pong => ("pong", serde_json::to_value(Empty {})),
        Body::Members(m) => ("members", serde_json::to_value(MembersPayload::from(m))),
    };
    let raw = Raw {
        version: VERSION,
        message_id: envelope.message_id,
        origin_device_id: envelope.origin_device_id.clone(),
        kind: kind.to_owned(),
        sequence: envelope.sequence,
        payload: payload.expect("protocol types always serialize"),
    };
    serde_json::to_vec(&raw).expect("protocol types always serialize")
}

pub fn decode(frame: &[u8]) -> Result<Envelope, Rejection> {
    let early = |reason| Rejection {
        message_id: None,
        reason,
    };
    if frame.len() > MAX_FRAME {
        return Err(early(Reason::TooLarge));
    }
    let text = std::str::from_utf8(frame).map_err(|_| early(Reason::InvalidUtf8))?;
    let value: Value = serde_json::from_str(text).map_err(|_| early(Reason::Malformed))?;

    let message_id = value
        .get("messageId")
        .and_then(Value::as_str)
        .and_then(|s| Uuid::parse_str(s).ok());
    let fail = |reason| Rejection { message_id, reason };

    match value.get("version").and_then(Value::as_u64) {
        None => return Err(fail(Reason::Malformed)),
        Some(v) if v != u64::from(VERSION) => return Err(fail(Reason::UnsupportedVersion)),
        Some(_) => {}
    }
    let raw: Raw = serde_json::from_value(value).map_err(|_| fail(Reason::Malformed))?;
    let kind = raw.kind.as_str();
    if !KNOWN.contains(&kind) {
        return Err(fail(if RESERVED.contains(&kind) {
            Reason::UnsupportedType
        } else {
            Reason::UnknownType
        }));
    }
    if !is_device_id(&raw.origin_device_id) {
        return Err(fail(Reason::Malformed));
    }
    let body = body_of(kind, raw.payload).map_err(fail)?;
    Ok(Envelope {
        message_id: raw.message_id,
        origin_device_id: raw.origin_device_id,
        sequence: raw.sequence,
        body,
    })
}

fn body_of(kind: &str, payload: Value) -> Result<Body, Reason> {
    fn parse<T: DeserializeOwned>(payload: Value) -> Result<T, Reason> {
        if !payload.is_object() {
            return Err(Reason::Malformed);
        }
        serde_json::from_value(payload).map_err(|_| Reason::Malformed)
    }
    Ok(match kind {
        "clipboard.sync" => {
            let p: SyncPayload = parse(payload)?;
            if p.mime_type != MIME_TEXT {
                return Err(Reason::UnsupportedMime);
            }
            if p.text.len() > MAX_TEXT_BYTES {
                return Err(Reason::TooLarge);
            }
            if p.size != p.text.len() as u64 {
                return Err(Reason::Malformed);
            }
            Body::ClipboardSync { text: p.text }
        }
        "clipboard.chunk" => chunk_of(parse(payload)?)?,
        "members" => Body::Members(parse::<MembersPayload>(payload)?.check()?),
        "ack" => Body::Ack {
            message_id: parse::<AckPayload>(payload)?.message_id,
        },
        "reject" => {
            let p: RejectPayload = parse(payload)?;
            Body::Reject {
                message_id: p.message_id,
                reason: p.reason,
            }
        }
        other => {
            parse::<Empty>(payload)?;
            match other {
                "hello" => Body::Hello,
                "ping" => Body::Ping,
                "pong" => Body::Pong,
                _ => return Err(Reason::UnknownType),
            }
        }
    })
}

fn chunk_of(p: ChunkPayload) -> Result<Body, Reason> {
    let mime = Mime::parse(&p.mime_type).ok_or(Reason::UnsupportedMime)?;
    if p.size > mime.max_bytes() as u64 {
        return Err(Reason::TooLarge);
    }
    let chunk = CHUNK_BYTES as u64;
    if p.size == 0 || u64::from(p.count) != p.size.div_ceil(chunk) || p.index >= p.count {
        return Err(Reason::Malformed);
    }
    let data = STANDARD.decode(&p.data).map_err(|_| Reason::Malformed)?;
    let expected = (p.size - chunk * u64::from(p.index)).min(chunk);
    if data.len() as u64 != expected {
        return Err(Reason::Malformed);
    }
    Ok(Body::ClipboardChunk {
        transfer_id: p.transfer_id,
        index: p.index,
        count: p.count,
        mime,
        size: p.size,
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const ID: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn envelope_bytes_unchanged() {
        let sync = Envelope {
            message_id: Uuid::from_u128(1),
            origin_device_id: ID.to_owned(),
            sequence: 7,
            body: Body::ClipboardSync {
                text: "สวัสดี\nhi".to_owned(),
            },
        };
        let chunk = Envelope {
            message_id: Uuid::from_u128(2),
            origin_device_id: ID.to_owned(),
            sequence: 8,
            body: Body::ClipboardChunk {
                transfer_id: Uuid::from_u128(2),
                index: 0,
                count: 1,
                mime: Mime::Png,
                size: 3,
                data: vec![1, 2, 3],
            },
        };
        assert_eq!(
            String::from_utf8(encode(&sync)).unwrap(),
            r#"{"version":1,"messageId":"00000000-0000-0000-0000-000000000001","originDeviceId":"0123456789abcdef0123456789abcdef","type":"clipboard.sync","sequence":7,"payload":{"mimeType":"text/plain","size":21,"text":"สวัสดี\nhi"}}"#
        );
        assert_eq!(
            String::from_utf8(encode(&chunk)).unwrap(),
            r#"{"version":1,"messageId":"00000000-0000-0000-0000-000000000002","originDeviceId":"0123456789abcdef0123456789abcdef","type":"clipboard.chunk","sequence":8,"payload":{"count":1,"data":"AQID","index":0,"mimeType":"image/png","size":3,"transferId":"00000000-0000-0000-0000-000000000002"}}"#
        );
    }
    const OTHER: &str = "fedcba9876543210fedcba9876543210";

    fn env(body: Body) -> Envelope {
        Envelope {
            message_id: uuid::Uuid::new_v4(),
            origin_device_id: ID.to_owned(),
            sequence: 7,
            body,
        }
    }

    #[test]
    fn members_bytes_and_limits() {
        let fp = |n: u8| Fingerprint([n; 32]);
        let full = Members {
            approved: vec![(fp(1), "โต๊ะ".to_owned())],
            known: vec![
                Known {
                    fingerprint: fp(2),
                    name: "a".to_owned(),
                    by: None,
                },
                Known {
                    fingerprint: fp(3),
                    name: "b".to_owned(),
                    by: Some(fp(2)),
                },
            ],
            left: vec![fp(4)],
            revoked: vec![fp(5)],
        };
        let e = env(Body::Members(full.clone()));
        let bytes = encode(&e);
        assert_eq!(decode(&bytes).unwrap(), e);
        let v: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["type"], "members");
        assert_eq!(v["payload"]["approved"][0]["fp"], "01".repeat(32));
        assert_eq!(v["payload"]["known"][0]["by"], Value::Null);
        assert_eq!(
            format!("{:?}", e.body),
            "Members { approved: 1, known: 2, left: 1, revoked: 1 }"
        );
        let most = env(Body::Members(Members {
            revoked: vec![fp(9); MAX_REVOKED],
            ..Members::default()
        }));
        assert_eq!(decode(&encode(&most)).unwrap(), most);
        let over = |m: Members| decode(&encode(&env(Body::Members(m)))).unwrap_err().reason;
        assert_eq!(
            over(Members {
                revoked: vec![fp(9); MAX_REVOKED + 1],
                ..Members::default()
            }),
            Reason::TooLarge
        );
        assert_eq!(
            over(Members {
                approved: vec![(fp(1), "a".into()); MAX_MEMBERS + 1],
                ..Members::default()
            }),
            Reason::TooLarge
        );
        assert_eq!(
            over(Members {
                approved: vec![(fp(1), String::new())],
                ..Members::default()
            }),
            Reason::Malformed
        );
        for (field, bad) in [
            ("revoked", serde_json::json!(["AB"])),
            ("left", serde_json::json!(["Z".repeat(64)])),
            (
                "known",
                serde_json::json!([{"fp": "01".repeat(32), "name": "a", "by": "x"}]),
            ),
            (
                "approved",
                serde_json::json!([{"fp": "01".repeat(32), "name": "a", "kind": 1}]),
            ),
        ] {
            let mut v = v.clone();
            v["payload"][field] = bad;
            let got = decode(v.to_string().as_bytes()).unwrap_err().reason;
            assert_eq!(got, Reason::Malformed, "{field}");
        }
    }

    #[test]
    fn round_trips_every_type() {
        let bodies = [
            Body::Hello,
            Body::ClipboardSync {
                text: "สวัสดี\r\nบรรทัดสอง 🙂".to_owned(),
            },
            Body::Ack {
                message_id: uuid::Uuid::new_v4(),
            },
            Body::Reject {
                message_id: None,
                reason: Reason::TooLarge,
            },
            Body::Ping,
            Body::Pong,
        ];
        for body in bodies {
            let e = env(body);
            assert_eq!(decode(&encode(&e)), Ok(e));
        }
    }

    #[test]
    fn sync_wire_shape() {
        let e = env(Body::ClipboardSync {
            text: "สวัสดี\nhi".to_owned(),
        });
        let v: Value = serde_json::from_slice(&encode(&e)).unwrap();
        assert_eq!(v["version"], 1);
        assert_eq!(v["type"], "clipboard.sync");
        assert_eq!(v["payload"]["mimeType"], "text/plain");
        assert_eq!(v["payload"]["size"], 21);
        assert_eq!(v["sequence"], 7);
    }

    #[test]
    fn ack_points_at_the_message() {
        let e = env(Body::Ping);
        let a = e.ack(OTHER, 1);
        assert_eq!(
            a.body,
            Body::Ack {
                message_id: e.message_id
            }
        );
        assert_eq!(a.origin_device_id, OTHER);
        assert_eq!(a.sequence, 1);
        assert_ne!(a.message_id, e.message_id);
    }

    #[test]
    fn rejection_reply_carries_reason() {
        let id = uuid::Uuid::new_v4();
        let r = Rejection {
            message_id: Some(id),
            reason: Reason::Malformed,
        }
        .reply(OTHER, 2);
        assert_eq!(
            r.body,
            Body::Reject {
                message_id: Some(id),
                reason: Reason::Malformed
            }
        );
        let v: Value = serde_json::from_slice(&encode(&r)).unwrap();
        assert_eq!(v["payload"]["reason"], "malformed");
    }

    fn sync(text: &str) -> Envelope {
        env(Body::ClipboardSync {
            text: text.to_owned(),
        })
    }

    fn with(e: &Envelope, f: impl FnOnce(&mut Value)) -> Vec<u8> {
        let mut v: Value = serde_json::from_slice(&encode(e)).unwrap();
        f(&mut v);
        serde_json::to_vec(&v).unwrap()
    }

    fn reason(frame: &[u8]) -> Reason {
        decode(frame).unwrap_err().reason
    }

    #[test]
    fn rejects_oversized_frame_before_parsing() {
        let r = decode(&vec![b' '; MAX_FRAME + 1]).unwrap_err();
        assert_eq!(r.reason, Reason::TooLarge);
        assert_eq!(r.message_id, None);
    }

    #[test]
    fn rejects_invalid_utf8() {
        let mut frame = encode(&sync("ab"));
        let key = br#""text":"ab""#;
        let at = frame.windows(key.len()).position(|w| w == key).unwrap();
        frame[at + key.len() - 2] = 0xFF;
        assert_eq!(reason(&frame), Reason::InvalidUtf8);
    }

    #[test]
    fn payload_must_be_an_object() {
        let as_array = with(&sync("x"), |v| {
            v["payload"] = serde_json::json!(["text/plain", 1, "x"])
        });
        let empty_array = with(&env(Body::Ping), |v| v["payload"] = serde_json::json!([]));
        for frame in [as_array, empty_array] {
            assert_eq!(reason(&frame), Reason::Malformed);
        }
    }

    #[test]
    fn debug_hides_clipboard_text() {
        let shown = format!("{:?}", sync("SECRET-123"));
        assert!(!shown.contains("SECRET-123"), "{shown}");
        assert!(shown.contains("len: 10"), "{shown}");
    }

    #[test]
    fn rejects_non_json_and_missing_fields() {
        let e = env(Body::Ping);
        let no_seq = with(&e, |v| {
            v.as_object_mut().unwrap().remove("sequence");
        });
        let neg_seq = with(&e, |v| v["sequence"] = (-1).into());
        for frame in [&b"not json"[..], b"{}", &no_seq, &neg_seq] {
            assert_eq!(reason(frame), Reason::Malformed);
        }
    }

    #[test]
    fn version_is_checked_before_shape() {
        let e = env(Body::Ping);
        let future = with(&e, |v| {
            v["version"] = 2.into();
            v["newField"] = 1.into();
            v["type"] = "future.thing".into();
        });
        let r = decode(&future).unwrap_err();
        assert_eq!(r.reason, Reason::UnsupportedVersion);
        assert_eq!(r.message_id, Some(e.message_id));
        assert_eq!(
            reason(&with(&e, |v| v["version"] = "1".into())),
            Reason::Malformed
        );
    }

    #[test]
    fn rejects_reserved_and_unknown_types() {
        let e = env(Body::Ping);
        for kind in ["pair.request", "pair.response"] {
            let frame = with(&e, |v| v["type"] = kind.into());
            assert_eq!(reason(&frame), Reason::UnsupportedType, "{kind}");
        }
        for kind in ["clipboard.SYNC", ""] {
            let frame = with(&e, |v| v["type"] = kind.into());
            assert_eq!(reason(&frame), Reason::UnknownType, "{kind:?}");
        }
    }

    #[test]
    fn rejects_bad_device_id_and_unknown_payload_fields() {
        let ping = env(Body::Ping);
        let upper = with(&ping, |v| v["originDeviceId"] = ID.to_uppercase().into());
        let short = with(&ping, |v| v["originDeviceId"] = ID[..31].into());
        let hello = with(&env(Body::Hello), |v| v["payload"]["extra"] = true.into());
        let text = with(&sync("x"), |v| v["payload"]["extra"] = true.into());
        let bad_reason = with(
            &env(Body::Reject {
                message_id: None,
                reason: Reason::Malformed,
            }),
            |v| v["payload"]["reason"] = "nope".into(),
        );
        for frame in [upper, short, hello, text, bad_reason] {
            assert_eq!(reason(&frame), Reason::Malformed);
        }
    }

    #[test]
    fn rejects_wrong_mime() {
        for mime in ["text/html", "image/png"] {
            let frame = with(&sync("x"), |v| v["payload"]["mimeType"] = mime.into());
            assert_eq!(reason(&frame), Reason::UnsupportedMime, "{mime}");
        }
    }

    #[test]
    fn size_must_match_bytes() {
        let frame = with(&sync("สวัสดี"), |v| {
            v["payload"]["size"] = 6.into()
        });
        assert_eq!(reason(&frame), Reason::Malformed);
    }

    #[test]
    fn text_limit_is_in_bytes() {
        let at_limit = "ก".repeat(21_845) + "a";
        assert_eq!(at_limit.len(), MAX_TEXT_BYTES);
        assert!(decode(&encode(&sync(&at_limit))).is_ok());
        let over = at_limit + "a";
        assert_eq!(reason(&encode(&sync(&over))), Reason::TooLarge);
    }

    #[test]
    fn worst_case_escaping_fits_the_frame() {
        let e = sync(&"\u{1}".repeat(MAX_TEXT_BYTES));
        let frame = encode(&e);
        assert!(frame.len() <= MAX_FRAME, "{}", frame.len());
        assert_eq!(decode(&frame), Ok(e));
    }

    #[test]
    fn lone_surrogate_is_malformed() {
        let frame = String::from_utf8(encode(&sync("X")))
            .unwrap()
            .replace(r#""text":"X""#, r#""text":"\ud800""#);
        assert!(frame.contains(r"\ud800"));
        assert_eq!(reason(frame.as_bytes()), Reason::Malformed);
    }

    #[test]
    fn rejection_never_carries_text() {
        let frame = with(&sync("SECRET-123"), |v| {
            v["payload"]["mimeType"] = "text/html".into()
        });
        let shown = format!("{:?}", decode(&frame));
        assert!(!shown.contains("SECRET-123"), "{shown}");
    }
}
