use std::time::Duration;

use pastevia_proto::link::{PairingLink, io_err};
use pastevia_proto::room::{
    ROOM_DEADLINE, RoomArming, confirm_room, draw, pairing_string, respond_room,
};
use tokio_rustls::{TlsAcceptor, TlsStream};

use super::pairing::PairError;
use super::relay::RelayLinks;
use super::tls::{Fingerprint, Identity, Tls, Trust};
use super::{Kind, Peer, Peers, PeersError};

pub async fn pair_web(
    links: &RelayLinks,
    identity: &Identity,
    name: &str,
    peers: &Peers,
    show: impl FnOnce(String),
) -> Result<Peer, PairError> {
    pair_web_within(links, identity, name, peers, show, ROOM_DEADLINE).await
}

fn store(_: PeersError) -> PairError {
    PairError::Store
}

struct PendingPin<'a> {
    peers: &'a Peers,
    fingerprint: Option<Fingerprint>,
}

impl Drop for PendingPin<'_> {
    fn drop(&mut self) {
        if let Some(fp) = self.fingerprint.take() {
            self.peers.drop_pending(&fp);
        }
    }
}

pub(crate) async fn pair_web_within(
    links: &RelayLinks,
    identity: &Identity,
    name: &str,
    peers: &Peers,
    show: impl FnOnce(String),
    limit: Duration,
) -> Result<Peer, PairError> {
    let (code, secret) = draw()?;
    let mut room = links.open_room(&code).map_err(|_| PairError::Offline)?;
    show(pairing_string(&code, &secret));
    let run = async {
        let peer = room.peer().await.map_err(PairError::Room)?;
        let stream = room.accept().await.map_err(PairError::Room)?;
        let acceptor = TlsAcceptor::from(Tls::new(identity, Trust::Pairing).server());
        let tls = acceptor
            .accept(stream)
            .await
            .map_err(|e| PairError::Transport(io_err(e)))?;
        let mut link = PairingLink::new(TlsStream::Server(tls)).map_err(PairError::Transport)?;
        let arming = RoomArming {
            own: identity.fingerprint(),
            peer,
            code,
            secret,
        };
        let browser = respond_room(&mut link, arming, name).await?;
        let paired = Peer {
            fingerprint: peer,
            name: browser,
            kind: Kind::Web,
            origin: crate::transport::Origin::Lan,
        };
        peers.add_pending(paired.clone()).map_err(store)?;
        let mut pending = PendingPin {
            peers,
            fingerprint: Some(peer),
        };
        confirm_room(&mut link).await?;
        peers.promote(&peer).map_err(store)?;
        pending.fingerprint = None;
        Ok(paired)
    };
    tokio::time::timeout(limit, run)
        .await
        .unwrap_or(Err(PairError::Timeout))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::transport::relay::Frame;
    use crate::transport::relay::Room;
    use crate::transport::relay::tests::{Node, room_pair};
    use crate::transport::tls::{Tls, Trust};
    use pastevia_proto::link::{PairingLink, tls_client};
    use pastevia_proto::pairing::{Msg, read_msg, write_msg};
    use pastevia_proto::room::RoomReason;
    use pastevia_proto::room::{RoomArming, confirm_room, initiate_room, parse_pairing_string};
    use std::time::Instant;
    use tokio::io::DuplexStream;
    use tokio::sync::oneshot;
    use tokio_rustls::TlsStream;

    pub(crate) struct Browser {
        pub(crate) link: PairingLink<DuplexStream>,
        _room: Room,
    }

    fn shown() -> (impl FnOnce(String), oneshot::Receiver<String>) {
        let (tx, rx) = oneshot::channel();
        (
            move |s| {
                let _ = tx.send(s);
            },
            rx,
        )
    }

    async fn reach(
        a: &Node,
        shown: oneshot::Receiver<String>,
        edit: fn(String) -> String,
    ) -> (Browser, RoomArming) {
        join_with(a, &edit(shown.await.unwrap())).await
    }

    pub(crate) async fn join_with(a: &Node, s: &str) -> (Browser, RoomArming) {
        let (code, secret) = parse_pairing_string(s).unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        let mut room = a.links.join_room(&code).unwrap();
        let peer = room.peer().await.unwrap();
        let stream = room.dial().await.unwrap();
        let tls = Tls::new(&a.id, Trust::Pairing);
        let c = tls_client(stream, &tls).await.unwrap();
        let link = Browser {
            link: PairingLink::new(TlsStream::Client(c)).unwrap(),
            _room: room,
        };
        let arming = RoomArming {
            own: a.id.fingerprint(),
            peer,
            code,
            secret,
        };
        (link, arming)
    }

    fn same(s: String) -> String {
        s
    }

    fn other_secret(mut s: String) -> String {
        let last = if s.ends_with('0') { '1' } else { '0' };
        s.pop();
        s.push(last);
        s
    }

    fn desk(
        b: &Node,
        show: impl FnOnce(String),
        limit: Duration,
    ) -> impl Future<Output = Result<Peer, PairError>> {
        pair_web_within(&b.links, &b.id, "desk", &b.peers, show, limit)
    }

    async fn hears_nothing(link: &mut Browser) -> bool {
        tokio::time::timeout(Duration::from_millis(300), read_msg(&mut link.link.stream))
            .await
            .is_err()
    }

    #[tokio::test]
    async fn room_pairing_pins_both_as_web() {
        let (a, b, _w) = room_pair(false).await;
        let (show, rx) = shown();
        let browser = async {
            let (mut end, arming) = reach(&a, rx, same).await;
            let name = initiate_room(&mut end.link, arming, "browser")
                .await
                .unwrap();
            confirm_room(&mut end.link).await.unwrap();
            name
        };
        let (got, name) = tokio::join!(desk(&b, show, ROOM_DEADLINE), browser);
        assert_eq!(name, "desk");
        assert_eq!(
            got.unwrap(),
            Peer {
                fingerprint: a.id.fingerprint(),
                name: "browser".into(),
                kind: Kind::Web,
                origin: crate::transport::Origin::Lan,
            }
        );
        assert!(b.peers.contains(&a.id.fingerprint()));
    }

    #[tokio::test]
    async fn dropped_exchange_forgets_the_pending_pin() {
        let (a, b, _w) = room_pair(false).await;
        let (show, rx) = shown();
        let mut run = Box::pin(desk(&b, show, ROOM_DEADLINE));
        let browser = async {
            let (mut end, arming) = reach(&a, rx, same).await;
            initiate_room(&mut end.link, arming, "browser")
                .await
                .unwrap();
            end
        };
        let _end = tokio::select! {
            _ = &mut run => panic!("desk ended before the browser confirmed"),
            end = browser => end,
        };
        let waited = tokio::time::timeout(Duration::from_millis(200), &mut run).await;
        assert!(waited.is_err());
        drop(run);
        assert_eq!(
            b.peers.promote(&a.id.fingerprint()),
            Err(PeersError::Invalid)
        );
        assert!(!b.peers.contains(&a.id.fingerprint()));
    }

    #[tokio::test]
    async fn room_responder_ends_on_hello_without_sending() {
        let (a, b, _w) = room_pair(false).await;
        let (show, rx) = shown();
        let browser = async {
            let (mut end, _) = reach(&a, rx, same).await;
            let hello = Msg::Hello {
                name: "browser".into(),
                commit: [1; 32],
            };
            write_msg(&mut end.link.stream, &hello).await.unwrap();
            end
        };
        let (got, mut link) = tokio::join!(desk(&b, show, ROOM_DEADLINE), browser);
        assert_eq!(got.unwrap_err(), PairError::Protocol);
        assert!(hears_nothing(&mut link).await);
        assert!(!b.peers.contains(&a.id.fingerprint()));
        assert_eq!(
            b.peers.promote(&a.id.fingerprint()),
            Err(PeersError::Invalid)
        );
    }

    #[tokio::test]
    async fn wrong_secret_pins_nothing() {
        let (a, b, _w) = room_pair(false).await;
        let (show, rx) = shown();
        let browser = async {
            let (mut end, arming) = reach(&a, rx, other_secret).await;
            tokio::time::timeout(
                Duration::from_secs(1),
                initiate_room(&mut end.link, arming, "browser"),
            )
            .await
        };
        let (got, theirs) = tokio::join!(desk(&b, show, ROOM_DEADLINE), browser);
        assert_eq!(got.unwrap_err(), PairError::Protocol);
        assert!(!matches!(theirs, Ok(Ok(_))));
        assert!(!b.peers.contains(&a.id.fingerprint()));
    }

    #[tokio::test]
    async fn room_responder_fails_at_deadline() {
        let (_a, b, _w) = room_pair(false).await;
        let start = Instant::now();
        let got = desk(&b, |_| {}, Duration::from_millis(300)).await;
        assert_eq!(got.unwrap_err(), PairError::Timeout);
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[tokio::test]
    async fn withheld_confirm_leaves_no_pin() {
        let (a, b, _w) = room_pair(false).await;
        let (show, rx) = shown();
        let browser = async {
            let (mut end, arming) = reach(&a, rx, same).await;
            initiate_room(&mut end.link, arming, "browser")
                .await
                .unwrap();
            end
        };
        let (got, _link) = tokio::join!(desk(&b, show, Duration::from_millis(800)), browser);
        assert_eq!(got.unwrap_err(), PairError::Timeout);
        assert!(!b.peers.contains(&a.id.fingerprint()));
        assert_eq!(
            b.peers.promote(&a.id.fingerprint()),
            Err(PeersError::Invalid)
        );
    }

    #[tokio::test]
    async fn room_error_is_reported() {
        let (_a, b, w) = room_pair(false).await;
        let inject = async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            w.inject_b(Frame::RoomError(3)).await;
        };
        let (got, ()) = tokio::join!(desk(&b, |_| {}, ROOM_DEADLINE), inject);
        assert_eq!(got.unwrap_err(), PairError::Room(RoomReason::Expired));
    }

    #[tokio::test]
    async fn no_session_is_offline() {
        let links = RelayLinks::default();
        let id = Identity::generate();
        let peers = crate::transport::relay::tests::peers_of(&[]);
        let mut called = false;
        let got = pair_web(&links, &id, "desk", &peers, |_| called = true).await;
        assert_eq!(got.unwrap_err(), PairError::Offline);
        assert!(!called);
    }
}
