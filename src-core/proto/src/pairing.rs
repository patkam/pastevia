use std::fmt;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::link::TransportError;
use crate::room::RoomReason;
use crate::valid_name;

pub const MAX_PAIR_FRAME: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairError {
    Transport(TransportError),
    Protocol,
    Rejected,
    Expired,
    Timeout,
    Store,
    Mismatch,
    Room(RoomReason),
    Offline,
}

impl fmt::Display for PairError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Transport(_) => "pairing connection failed",
            Self::Protocol => "pairing protocol error",
            Self::Rejected => "pairing rejected",
            Self::Expired => "pairing wait expired",
            Self::Timeout => "pairing timed out",
            Self::Store => "could not save the paired device",
            Self::Mismatch => "pairing device mismatch",
            Self::Room(_) => "pairing room failed",
            Self::Offline => "relay offline",
        })
    }
}

impl std::error::Error for PairError {}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum Msg {
    Hello { name: String, commit: [u8; 32] },
    Nonce { name: String, nonce: [u8; 32] },
    Reveal { nonce: [u8; 32] },
    Confirm { accepted: bool },
    Proof { name: String, mac: [u8; 32] },
    Ready { name: String },
    RoomProof { mac: [u8; 32] },
}

fn io(e: std::io::Error) -> PairError {
    PairError::Transport(match e.kind() {
        std::io::ErrorKind::UnexpectedEof
        | std::io::ErrorKind::ConnectionReset
        | std::io::ErrorKind::ConnectionAborted
        | std::io::ErrorKind::BrokenPipe => TransportError::Closed,
        _ => TransportError::Io,
    })
}

pub async fn write_msg<S: AsyncWrite + Unpin>(s: &mut S, m: &Msg) -> Result<(), PairError> {
    let body = serde_json::to_vec(m).expect("pairing messages serialize");
    let len = u16::try_from(body.len()).expect("pairing messages are small");
    s.write_all(&len.to_be_bytes()).await.map_err(io)?;
    s.write_all(&body).await.map_err(io)?;
    s.flush().await.map_err(io)
}

pub async fn read_msg<S: AsyncRead + Unpin>(s: &mut S) -> Result<Msg, PairError> {
    let mut len = [0; 2];
    s.read_exact(&mut len).await.map_err(io)?;
    let len = usize::from(u16::from_be_bytes(len));
    if len > MAX_PAIR_FRAME {
        return Err(PairError::Protocol);
    }
    let mut body = vec![0; len];
    s.read_exact(&mut body).await.map_err(io)?;
    serde_json::from_slice(&body).map_err(|_| PairError::Protocol)
}

pub fn checked(name: String) -> Result<String, PairError> {
    if valid_name(&name) {
        Ok(name)
    } else {
        Err(PairError::Protocol)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pairing_frame_bytes_unchanged() {
        let mut out = Vec::new();
        write_msg(
            &mut out,
            &Msg::Ready {
                name: "บ้าน".to_owned(),
            },
        )
        .await
        .unwrap();
        write_msg(&mut out, &Msg::Confirm { accepted: true })
            .await
            .unwrap();
        let expected = [
            &[0, 38][..],
            r#"{"type":"ready","name":"บ้าน"}"#.as_bytes(),
            &[0, 34],
            br#"{"type":"confirm","accepted":true}"#,
        ]
        .concat();
        assert_eq!(out, expected);
    }
}
