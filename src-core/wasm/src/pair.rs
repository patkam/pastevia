use std::time::Duration;

use pastevia_proto::link::{PairingLink, tls_client};
use pastevia_proto::pairing::PairError;
use pastevia_proto::room::{
    ROOM_DEADLINE, RoomArming, RoomReason, confirm_room, initiate_room, parse_pairing_string,
};
use pastevia_proto::tls::{Fingerprint, Tls, Trust};
use ring::digest::{SHA256, digest};
use tokio_rustls::TlsStream;

use crate::runtime::{Runtime, within};
use crate::session::{WebSession, hex};

pub fn room_code_hash(pairing: &str) -> Option<String> {
    let (code, _) = parse_pairing_string(pairing)?;
    Some(hex(digest(&SHA256, code.as_bytes()).as_ref()))
}

fn label(e: PairError) -> &'static str {
    match e {
        PairError::Room(RoomReason::Unknown) => "pairing code not found",
        PairError::Room(RoomReason::Taken) => "pairing code already used",
        PairError::Room(RoomReason::Expired | RoomReason::Ended) => "pairing expired",
        PairError::Protocol | PairError::Mismatch => "wrong pairing code or device",
        PairError::Timeout => "pairing timed out",
        _ => "pairing failed",
    }
}

impl<R: Runtime> WebSession<R> {
    pub async fn pair(&self, pairing: &str, name: &str) -> Result<(String, String), &'static str> {
        self.pair_within(pairing, name, ROOM_DEADLINE).await
    }

    pub async fn pair_within(
        &self,
        pairing: &str,
        name: &str,
        limit: Duration,
    ) -> Result<(String, String), &'static str> {
        let (code, secret) = parse_pairing_string(pairing).ok_or("check the pairing code")?;
        let epoch = self.epoch();
        let mux = self.mux().ok_or("relay not connected")?;
        let mut room = mux.join_room(&code).map_err(|_| "pairing failed")?;
        let (identity, pins) = (self.identity(), self.pins());
        let mut pending: Option<Fingerprint> = None;
        let run = async {
            let peer = room.peer().await.map_err(PairError::Room)?;
            let stream = room.dial().await.map_err(PairError::Room)?;
            let tls = tls_client(stream, &Tls::new(identity, Trust::Pairing))
                .await
                .map_err(PairError::Transport)?;
            let mut link =
                PairingLink::new(TlsStream::Client(tls)).map_err(PairError::Transport)?;
            let arming = RoomArming {
                own: identity.fingerprint(),
                peer,
                code,
                secret,
            };
            let desk = initiate_room(&mut link, arming, name).await?;
            pins.add_pending(peer, desk.clone());
            pending = Some(peer);
            confirm_room(&mut link).await?;
            pins.promote(&peer);
            Ok((peer, desk))
        };
        let got = within(self.runtime(), limit, run)
            .await
            .unwrap_or(Err(PairError::Timeout));
        if let (Err(_), Some(fp)) = (&got, pending) {
            pins.drop_pending(&fp);
        }
        match got {
            Ok((peer, desk)) => Ok((hex(&peer.0), desk)),
            Err(_) if self.epoch() != epoch => Err("pairing cancelled"),
            Err(e) => Err(label(e)),
        }
    }
}
