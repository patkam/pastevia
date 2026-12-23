use std::fmt;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::{Arc, PoisonError, RwLock};

use serde::{Deserialize, Serialize};

use super::Fingerprint;

pub(crate) use pastevia_proto::valid_name;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Peer {
    pub fingerprint: Fingerprint,
    pub name: String,
    #[serde(default)]
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "Origin::is_lan")]
    pub origin: Origin,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    #[default]
    Lan,
    Account,
}

impl Origin {
    fn is_lan(&self) -> bool {
        *self == Self::Lan
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    App,
    Web,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeersError {
    Io,
    Invalid,
}

impl fmt::Display for PeersError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Io => "paired-device list unavailable",
            Self::Invalid => "paired-device list is invalid",
        })
    }
}

impl std::error::Error for PeersError {}

#[derive(Clone, Debug)]
pub struct Peers {
    list: Arc<RwLock<Vec<Peer>>>,
    pending: Arc<RwLock<Vec<Peer>>>,
    path: Option<PathBuf>,
}

impl Peers {
    pub fn load(path: PathBuf) -> Result<Self, PeersError> {
        let list = match std::fs::read(&path) {
            Ok(bytes) => {
                let list: Vec<Peer> =
                    serde_json::from_slice(&bytes).map_err(|_| PeersError::Invalid)?;
                if !list.iter().all(|p| valid_name(&p.name)) {
                    return Err(PeersError::Invalid);
                }
                list
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
            Err(_) => return Err(PeersError::Io),
        };
        Ok(Self {
            list: Arc::new(RwLock::new(list)),
            pending: Arc::default(),
            path: Some(path),
        })
    }

    pub fn check_writable(&self) -> Result<(), PeersError> {
        self.change(|_| ())
    }

    pub fn add(&self, peer: Peer) -> Result<(), PeersError> {
        if !valid_name(&peer.name) {
            return Err(PeersError::Invalid);
        }
        self.change(|list| {
            list.retain(|p| p.fingerprint != peer.fingerprint);
            list.push(peer);
        })
    }

    pub fn drop_where(&self, gone: impl Fn(&Peer) -> bool) -> Result<(), PeersError> {
        if self.read().iter().any(&gone) {
            self.change(|list| list.retain(|p| !gone(p)))?;
        }
        Ok(())
    }

    pub fn replace(&self, peer: Peer) -> Result<bool, PeersError> {
        self.change(|list| {
            let at = list.iter().position(|p| p.fingerprint == peer.fingerprint);
            if let Some(at) = at {
                list.remove(at);
                list.push(peer);
            }
            at.is_some()
        })
    }

    pub fn revoke(&self, fp: &Fingerprint) -> Result<bool, PeersError> {
        self.change(|list| {
            let before = list.len();
            list.retain(|p| p.fingerprint != *fp);
            list.len() != before
        })
    }

    pub fn add_pending(&self, peer: Peer) -> Result<(), PeersError> {
        if !valid_name(&peer.name) {
            return Err(PeersError::Invalid);
        }
        let mut pending = self.pending.write().unwrap_or_else(PoisonError::into_inner);
        pending.retain(|p| p.fingerprint != peer.fingerprint);
        pending.push(peer);
        Ok(())
    }

    pub fn promote(&self, fp: &Fingerprint) -> Result<(), PeersError> {
        let peer = {
            let mut pending = self.pending.write().unwrap_or_else(PoisonError::into_inner);
            let at = pending
                .iter()
                .position(|p| p.fingerprint == *fp)
                .ok_or(PeersError::Invalid)?;
            pending.remove(at)
        };
        if self.contains(fp) {
            return Ok(());
        }
        self.change(|list| list.push(peer))
    }

    pub fn drop_pending(&self, fp: &Fingerprint) {
        self.pending
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|p| p.fingerprint != *fp);
    }

    pub fn contains(&self, fp: &Fingerprint) -> bool {
        self.read().iter().any(|p| p.fingerprint == *fp)
    }

    pub fn list(&self) -> Vec<Peer> {
        self.read().clone()
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Vec<Peer>> {
        self.list.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn change<R>(&self, f: impl FnOnce(&mut Vec<Peer>) -> R) -> Result<R, PeersError> {
        let mut live = self.list.write().unwrap_or_else(PoisonError::into_inner);
        let mut next = live.clone();
        let r = f(&mut next);
        if let Some(path) = &self.path {
            let tmp = path.with_extension("json.tmp");
            let json = serde_json::to_vec(&next).expect("peers serialize");
            std::fs::write(&tmp, json)
                .and_then(|()| std::fs::rename(&tmp, path))
                .map_err(|_| PeersError::Io)?;
        }
        *live = next;
        Ok(r)
    }
}

impl super::PinSet for Peers {
    fn contains(&self, fp: &Fingerprint) -> bool {
        Peers::contains(self, fp)
    }
}

#[cfg(test)]
pub(crate) fn pins(fps: &[Fingerprint]) -> Peers {
    let list = fps
        .iter()
        .map(|&fingerprint| Peer {
            fingerprint,
            name: "test".to_owned(),
            kind: Kind::App,
            origin: crate::transport::Origin::Lan,
        })
        .collect();
    Peers {
        list: Arc::new(RwLock::new(list)),
        pending: Arc::default(),
        path: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::Identity;
    use crate::transport::Pins;

    #[test]
    fn peers_are_a_shared_pin_set() {
        let a = Identity::generate().fingerprint();
        let peers = pins(&[a]);
        let set: Pins = Arc::new(peers.clone());
        assert!(set.contains(&a));
        peers.revoke(&a).unwrap();
        assert!(!set.contains(&a));
    }

    fn temp_dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("pastevia-peers-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn peer(name: &str) -> Peer {
        Peer {
            fingerprint: Identity::generate().fingerprint(),
            name: name.to_owned(),
            kind: Kind::App,
            origin: crate::transport::Origin::Lan,
        }
    }

    fn web(fp: Fingerprint, name: &str) -> Peer {
        Peer {
            fingerprint: fp,
            name: name.to_owned(),
            kind: Kind::Web,
            origin: crate::transport::Origin::Lan,
        }
    }

    #[test]
    fn peer_without_kind_reads_as_app() {
        let path = temp_dir().join("peers.json");
        let (a, b) = (Identity::generate(), Identity::generate());
        let json = format!(
            r#"[{{"fingerprint":{},"name":"a"}},{{"fingerprint":{},"name":"b","kind":"web"}}]"#,
            serde_json::to_string(&a.fingerprint()).unwrap(),
            serde_json::to_string(&b.fingerprint()).unwrap(),
        );
        std::fs::write(&path, json).unwrap();
        let kinds: Vec<Kind> = Peers::load(path)
            .unwrap()
            .list()
            .iter()
            .map(|p| p.kind)
            .collect();
        assert_eq!(kinds, vec![Kind::App, Kind::Web]);
    }

    #[test]
    fn pending_pin_is_invisible() {
        use rustls::server::danger::ClientCertVerifier;
        let peers = Peers::load(temp_dir().join("peers.json")).unwrap();
        let id = Identity::generate();
        peers.add_pending(web(id.fingerprint(), "tab")).unwrap();
        assert!(!peers.contains(&id.fingerprint()));
        assert!(peers.list().is_empty());
        let v = crate::transport::tls::Verifier::new(crate::transport::tls::Trust::Pinned(
            Arc::new(peers),
        ));
        let now = rustls::pki_types::UnixTime::now();
        assert!(v.verify_client_cert(&id.cert, &[], now).is_err());
    }

    #[test]
    fn promote_makes_pending_trusted_and_persists() {
        let path = temp_dir().join("peers.json");
        let peers = Peers::load(path.clone()).unwrap();
        let fp = Identity::generate().fingerprint();
        peers.add_pending(web(fp, "tab")).unwrap();
        peers.promote(&fp).unwrap();
        assert!(peers.contains(&fp));
        assert_eq!(Peers::load(path).unwrap().list(), vec![web(fp, "tab")]);
    }

    #[test]
    fn promote_keeps_existing_trusted_pin() {
        let peers = Peers::load(temp_dir().join("peers.json")).unwrap();
        let old = peer("old");
        peers.add(old.clone()).unwrap();
        peers.add_pending(web(old.fingerprint, "new")).unwrap();
        peers.promote(&old.fingerprint).unwrap();
        assert_eq!(peers.list(), vec![old.clone()]);
        assert_eq!(peers.promote(&old.fingerprint), Err(PeersError::Invalid));
    }

    #[test]
    fn fresh_load_has_no_pending() {
        let path = temp_dir().join("peers.json");
        let fp = Identity::generate().fingerprint();
        Peers::load(path.clone())
            .unwrap()
            .add_pending(web(fp, "tab"))
            .unwrap();
        let again = Peers::load(path).unwrap();
        assert_eq!(again.promote(&fp), Err(PeersError::Invalid));
    }

    #[test]
    fn drop_pending_forgets_it() {
        let peers = Peers::load(temp_dir().join("peers.json")).unwrap();
        let fp = Identity::generate().fingerprint();
        peers.add_pending(web(fp, "tab")).unwrap();
        peers.drop_pending(&fp);
        assert_eq!(peers.promote(&fp), Err(PeersError::Invalid));
    }

    #[test]
    fn pending_with_bad_name_is_invalid() {
        let peers = Peers::load(temp_dir().join("peers.json")).unwrap();
        let fp = Identity::generate().fingerprint();
        assert_eq!(peers.add_pending(web(fp, "")), Err(PeersError::Invalid));
    }

    #[test]
    fn missing_file_is_empty() {
        let peers = Peers::load(temp_dir().join("peers.json")).unwrap();
        assert!(peers.list().is_empty());
    }

    #[test]
    fn add_save_reload() {
        let path = temp_dir().join("peers.json");
        let peers = Peers::load(path.clone()).unwrap();
        let p = peer("laptop");
        peers.add(p.clone()).unwrap();
        assert!(peers.contains(&p.fingerprint));
        assert_eq!(Peers::load(path).unwrap().list(), vec![p]);
    }

    #[test]
    fn repair_same_fingerprint_replaces_name() {
        let peers = Peers::load(temp_dir().join("peers.json")).unwrap();
        let mut p = peer("old");
        peers.add(p.clone()).unwrap();
        p.name = "new".to_owned();
        peers.add(p.clone()).unwrap();
        assert_eq!(peers.list(), vec![p]);
    }

    #[test]
    fn revoke_removes_and_persists() {
        let path = temp_dir().join("peers.json");
        let peers = Peers::load(path.clone()).unwrap();
        let (p, q) = (peer("a"), peer("b"));
        peers.add(p.clone()).unwrap();
        peers.add(q.clone()).unwrap();
        assert_eq!(peers.revoke(&p.fingerprint), Ok(true));
        assert_eq!(peers.revoke(&p.fingerprint), Ok(false));
        assert!(!peers.contains(&p.fingerprint));
        assert_eq!(Peers::load(path).unwrap().list(), vec![q]);
    }

    #[test]
    fn load_refuses_invalid_entries() {
        let fp = format!("{:?}", [7u8; 32].to_vec());
        let short = format!("{:?}", [7u8; 31].to_vec());
        let long_name = "x".repeat(65);
        for body in [
            "not json".to_owned(),
            format!(r#"[{{"fingerprint":{short},"name":"a"}}]"#),
            format!(r#"[{{"fingerprint":{fp},"name":""}}]"#),
            format!(r#"[{{"fingerprint":{fp},"name":"{long_name}"}}]"#),
            format!(r#"[{{"fingerprint":{fp},"name":"a","extra":1}}]"#),
        ] {
            let path = temp_dir().join("peers.json");
            std::fs::write(&path, body).unwrap();
            assert_eq!(Peers::load(path).err(), Some(PeersError::Invalid));
        }
        let path = temp_dir().join("peers.json");
        std::fs::write(&path, format!(r#"[{{"fingerprint":{fp},"name":"ก"}}]"#)).unwrap();
        assert_eq!(Peers::load(path).unwrap().list().len(), 1);
    }

    #[test]
    fn failed_write_leaves_memory_unchanged() {
        let peers = Peers::load(temp_dir().join("missing").join("peers.json")).unwrap();
        let p = peer("a");
        assert_eq!(peers.add(p.clone()), Err(PeersError::Io));
        assert!(!peers.contains(&p.fingerprint));
    }

    #[test]
    fn name_length_counts_chars() {
        assert!(valid_name(&"ก".repeat(64)));
        assert!(!valid_name(&"ก".repeat(65)));
        assert!(!valid_name(""));
    }

    #[test]
    fn origin_is_saved_only_for_account_peers() {
        let path = temp_dir().join("peers.json");
        let peers = Peers::load(path.clone()).unwrap();
        let (old, new) = (peer("old"), peer("new"));
        let new = Peer {
            origin: Origin::Account,
            ..new
        };
        peers.add(old.clone()).unwrap();
        peers.add(new.clone()).unwrap();
        let json = std::fs::read_to_string(&path).unwrap();
        assert_eq!(json.matches("origin").count(), 1);
        assert_eq!(
            Peers::load(path.clone()).unwrap().list(),
            [old.clone(), new]
        );
        peers.drop_where(|p| p.origin == Origin::Account).unwrap();
        assert_eq!(Peers::load(path.clone()).unwrap().list(), [old]);
        std::fs::remove_file(&path).unwrap();
        peers.drop_where(|p| p.origin == Origin::Account).unwrap();
        assert!(!path.exists());
    }
}
