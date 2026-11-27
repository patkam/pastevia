//! Paired devices. Verifiers and open links read this list at use time, so
//! adding or revoking a device takes effect without new listeners.

use std::fmt;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::{Arc, PoisonError, RwLock};

use serde::{Deserialize, Serialize};

use super::Fingerprint;

/// Longest display name we keep, in characters.
const MAX_NAME_CHARS: usize = 64;

pub(crate) fn valid_name(name: &str) -> bool {
    (1..=MAX_NAME_CHARS).contains(&name.chars().count())
}

/// A paired device. Its `originDeviceId` is `fingerprint.device_id()`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Peer {
    pub fingerprint: Fingerprint,
    pub name: String,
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

/// The shared list, saved as JSON at `path` after every change.
#[derive(Clone, Debug)]
pub struct Peers {
    list: Arc<RwLock<Vec<Peer>>>,
    path: Option<PathBuf>,
}

impl Peers {
    /// A missing file is an empty list; a file that does not parse, or holds
    /// an invalid entry, is an error rather than a silently empty list.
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
            path: Some(path),
        })
    }

    /// Adds the peer, or renames it when its fingerprint is already paired.
    pub fn add(&self, peer: Peer) -> Result<(), PeersError> {
        if !valid_name(&peer.name) {
            return Err(PeersError::Invalid);
        }
        self.change(|list| {
            list.retain(|p| p.fingerprint != peer.fingerprint);
            list.push(peer);
        })
    }

    /// Removes the peer; `false` when it was not paired.
    pub fn revoke(&self, fp: &Fingerprint) -> Result<bool, PeersError> {
        self.change(|list| {
            let before = list.len();
            list.retain(|p| p.fingerprint != *fp);
            list.len() != before
        })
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

    /// Applies `f` to a copy, writes the copy to disk, and only then makes it
    /// the live list, so a failed write changes nothing.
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

/// An unsaved list holding `fps`, for tests.
#[cfg(test)]
pub(crate) fn pins(fps: &[Fingerprint]) -> Peers {
    let list = fps
        .iter()
        .map(|&fingerprint| Peer {
            fingerprint,
            name: "test".to_owned(),
        })
        .collect();
    Peers {
        list: Arc::new(RwLock::new(list)),
        path: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::Identity;

    fn temp_dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("pastevia-peers-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn peer(name: &str) -> Peer {
        Peer {
            fingerprint: Identity::generate().fingerprint(),
            name: name.to_owned(),
        }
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
}
