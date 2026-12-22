use uuid::Uuid;

pub use pastevia_proto::protocol::*;

use crate::picture::Mime;

pub fn chunks(
    own_id: &str,
    first_sequence: u64,
    transfer_id: Uuid,
    mime: Mime,
    bytes: &[u8],
) -> Vec<Envelope> {
    let parts: Vec<&[u8]> = bytes.chunks(CHUNK_BYTES).collect();
    let count = parts.len() as u32;
    parts
        .into_iter()
        .enumerate()
        .map(|(i, data)| Envelope {
            message_id: if i == 0 { transfer_id } else { Uuid::new_v4() },
            origin_device_id: own_id.to_owned(),
            sequence: first_sequence + i as u64,
            body: Body::ClipboardChunk {
                transfer_id,
                index: i as u32,
                count,
                mime,
                size: bytes.len() as u64,
                data: data.to_vec(),
            },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture::{MAX_IMAGE_BYTES, Picture};
    use serde_json::Value;

    const ID: &str = "0123456789abcdef0123456789abcdef";

    fn with(e: &Envelope, f: impl FnOnce(&mut Value)) -> Vec<u8> {
        let mut v: Value = serde_json::from_slice(&encode(e)).unwrap();
        f(&mut v);
        serde_json::to_vec(&v).unwrap()
    }

    fn picture(len: usize) -> Picture {
        Picture {
            mime: Mime::Png,
            bytes: (0..len).map(|i| (i % 251) as u8).collect(),
            width: 1,
            height: 1,
        }
    }

    fn chunk_data(e: &Envelope) -> &[u8] {
        match &e.body {
            Body::ClipboardChunk { data, .. } => data,
            _ => panic!("not a chunk"),
        }
    }

    #[test]
    fn chunks_cover_the_picture() {
        for len in [1, CHUNK_BYTES, CHUNK_BYTES + 1, 3 * CHUNK_BYTES] {
            let p = picture(len);
            let transfer = uuid::Uuid::new_v4();
            let list = chunks(ID, 4, transfer, Mime::Png, &p.bytes);
            assert_eq!(list.len(), len.div_ceil(CHUNK_BYTES), "{len}");
            assert_eq!(list[0].message_id, transfer);
            let mut joined = Vec::new();
            for (i, e) in list.iter().enumerate() {
                assert_eq!(e.sequence, 4 + i as u64);
                assert_eq!(e.origin_device_id, ID);
                let back = decode(&encode(e)).unwrap();
                assert_eq!(&back, e);
                match &back.body {
                    Body::ClipboardChunk {
                        transfer_id,
                        index,
                        count,
                        mime,
                        size,
                        ..
                    } => {
                        assert_eq!(*transfer_id, transfer);
                        assert_eq!(*index as usize, i);
                        assert_eq!(*count as usize, list.len());
                        assert_eq!(*mime, Mime::Png);
                        assert_eq!(*size, len as u64);
                    }
                    _ => panic!("not a chunk"),
                }
                joined.extend_from_slice(chunk_data(&back));
            }
            assert_eq!(joined, p.bytes, "{len}");
        }
    }

    #[test]
    fn chunk_wire_shape() {
        let e = &chunks(ID, 0, uuid::Uuid::new_v4(), Mime::Png, &picture(3).bytes)[0];
        let v: Value = serde_json::from_slice(&encode(e)).unwrap();
        assert_eq!(v["type"], "clipboard.chunk");
        assert_eq!(v["payload"]["mimeType"], "image/png");
        assert_eq!(v["payload"]["size"], 3);
        assert_eq!(v["payload"]["count"], 1);
        assert_eq!(v["payload"]["index"], 0);
        assert_eq!(v["payload"]["data"], "AAEC");
        assert_eq!(v["payload"]["transferId"], e.message_id.to_string());
    }

    #[test]
    fn chunk_frame_fits() {
        let list = chunks(
            ID,
            0,
            uuid::Uuid::new_v4(),
            Mime::Png,
            &picture(2 * CHUNK_BYTES).bytes,
        );
        assert!(encode(&list[0]).len() <= MAX_FRAME);
    }

    fn chunk_reason(len: usize, index: usize, f: impl FnOnce(&mut Value)) -> Rejection {
        let list = chunks(ID, 0, uuid::Uuid::new_v4(), Mime::Png, &picture(len).bytes);
        let e = &list[index];
        let frame = with(e, |v| f(&mut v["payload"]));
        let r = decode(&frame).unwrap_err();
        assert_eq!(r.message_id, Some(e.message_id));
        r
    }

    fn b64(bytes: &[u8]) -> Value {
        use base64::Engine;
        Value::String(base64::engine::general_purpose::STANDARD.encode(bytes))
    }

    type Case = (Reason, usize, usize, Box<dyn FnOnce(&mut Value)>);

    #[test]
    fn chunk_rejections() {
        let two = 2 * CHUNK_BYTES - 5;
        let cases: Vec<Case> = vec![
            (
                Reason::UnsupportedMime,
                3,
                0,
                Box::new(|p| p["mimeType"] = "image/gif".into()),
            ),
            (
                Reason::TooLarge,
                3,
                0,
                Box::new(|p| p["size"] = (MAX_IMAGE_BYTES + 1).into()),
            ),
            (Reason::Malformed, 3, 0, Box::new(|p| p["size"] = 0.into())),
            (
                Reason::Malformed,
                two,
                0,
                Box::new(|p| p["count"] = 3.into()),
            ),
            (
                Reason::Malformed,
                two,
                1,
                Box::new(|p| p["index"] = 2.into()),
            ),
            (
                Reason::Malformed,
                two,
                0,
                Box::new(|p| p["data"] = b64(&[1; CHUNK_BYTES - 1])),
            ),
            (
                Reason::Malformed,
                two,
                1,
                Box::new(|p| p["data"] = b64(&[1; CHUNK_BYTES - 6])),
            ),
            (
                Reason::Malformed,
                two,
                1,
                Box::new(|p| p["data"] = b64(&[1; CHUNK_BYTES - 4])),
            ),
            (
                Reason::Malformed,
                3,
                0,
                Box::new(|p| p["data"] = "@@@@".into()),
            ),
            (Reason::Malformed, 3, 0, Box::new(|p| p["extra"] = 1.into())),
        ];
        for (i, (want, len, index, f)) in cases.into_iter().enumerate() {
            assert_eq!(chunk_reason(len, index, f).reason, want, "case {i}");
        }
    }

    #[test]
    fn chunk_debug_hides_data() {
        let e = &chunks(ID, 0, uuid::Uuid::new_v4(), Mime::Png, &picture(70).bytes)[0];
        let s = format!("{e:?}");
        assert!(s.contains("ClipboardChunk"));
        assert!(s.contains("70"));
        assert!(!s.contains("[0, 1, 2"));
    }

    fn nested_raw_values(layers: usize) -> String {
        let mut nested = "1".to_owned();
        for _ in 0..layers {
            let text = format!("{}{nested}{}", "[".repeat(120), "]".repeat(120))
                .replace('\\', "\\u005c")
                .replace('"', "\\u0022");
            nested = format!(r#"{{"$serde_json::private::RawValue":"{text}"}}"#);
        }
        nested
    }

    #[test]
    fn nested_raw_values_do_not_overflow_the_stack() {
        let frame = nested_raw_values(186);
        assert!(frame.len() <= MAX_FRAME);
        let rejection = decode(frame.as_bytes()).unwrap_err();
        assert_eq!(rejection.reason, Reason::Malformed);
    }

    #[test]
    fn rich_size_over_1_mib_is_too_large() {
        let bytes = vec![b' '; pastevia_rich::MAX_BYTES];
        let list = chunks(ID, 0, uuid::Uuid::new_v4(), Mime::Rich, &bytes);
        assert_eq!(decode(&encode(&list[0])).as_ref(), Ok(&list[0]));
        let over = with(&list[0], |v| v["payload"]["size"] = 1_048_577.into());
        assert_eq!(decode(&over).unwrap_err().reason, Reason::TooLarge);
        assert_eq!(Mime::Png.max_bytes(), MAX_IMAGE_BYTES);
        assert_eq!(Mime::Jpeg.max_bytes(), MAX_IMAGE_BYTES);
    }

    #[test]
    fn file_size_is_checked_first() {
        let list = chunks(ID, 0, uuid::Uuid::new_v4(), Mime::File, &[7; 100]);
        assert_eq!(decode(&encode(&list[0])).as_ref(), Ok(&list[0]));
        let sized = |size: u64| {
            decode(&with(&list[0], |v| {
                v["payload"]["size"] = size.into();
                v["payload"]["count"] = size.div_ceil(CHUNK_BYTES as u64).into();
                v["payload"]["data"] = "A".repeat(CHUNK_BYTES / 3 * 4).into();
            }))
        };
        assert!(sized(26_214_400).is_ok());
        assert_eq!(sized(26_214_401).unwrap_err().reason, Reason::TooLarge);
    }
}
