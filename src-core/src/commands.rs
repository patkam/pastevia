//! Logic behind the Tauri commands, kept free of Tauri types so it is testable
//! without the OS clipboard or the network.

use crate::clipboard::Clipboard;
use crate::discovery::{Device, DeviceList, is_device_id, parse_manual};
use crate::keystore::{SecretStore, load_or_create};
use crate::transport::{Fingerprint, Identity, Peer, Peers};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// NFR-03 limit for plain text.
pub const MAX_TEXT_BYTES: usize = 64 * 1024;

pub fn read_from(cb: &mut impl Clipboard) -> Result<String, String> {
    cb.read_text().map_err(|e| e.to_string())
}

pub fn write_to(cb: &mut impl Clipboard, text: &str) -> Result<(), String> {
    if text.len() > MAX_TEXT_BYTES {
        return Err("text exceeds 64 KiB".to_owned());
    }
    cb.write_text(text).map_err(|e| e.to_string())
}

fn lock(list: &Mutex<DeviceList>) -> MutexGuard<'_, DeviceList> {
    list.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn list_from(list: &Mutex<DeviceList>) -> Vec<Device> {
    lock(list).snapshot()
}

pub fn add_to(list: &Mutex<DeviceList>, input: &str) -> Result<(), String> {
    let addr = parse_manual(input).map_err(|e| e.to_string())?;
    lock(list).add_manual(addr).map_err(|e| e.to_string())
}

/// The device identity and its paired devices, loaded once at start-up.
pub struct Trust {
    pub identity: Arc<Identity>,
    pub peers: Peers,
}

/// Loads both; any failure is its fixed label and nothing is regenerated.
pub fn load_trust(store: &dyn SecretStore, peers_path: PathBuf) -> Result<Trust, String> {
    let identity = load_or_create(store).map_err(|e| e.to_string())?;
    let peers = Peers::load(peers_path).map_err(|e| e.to_string())?;
    Ok(Trust {
        identity: Arc::new(identity),
        peers,
    })
}

/// The IPv4 address to pair with, from a device-list entry. The pairing
/// listener binds IPv4 only.
pub fn pairing_ip(input: &str) -> Result<Ipv4Addr, String> {
    match parse_manual(input) {
        Ok(SocketAddr::V4(a)) => Ok(*a.ip()),
        _ => Err("invalid address".to_owned()),
    }
}

/// A paired device as the UI sees it: the derived id, never the fingerprint.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct PairedDevice {
    pub id: String,
    pub name: String,
}

pub fn list_paired_from(peers: &Peers) -> Vec<PairedDevice> {
    peers
        .list()
        .into_iter()
        .map(|p| PairedDevice {
            id: p.fingerprint.device_id(),
            name: p.name,
        })
        .collect()
}

/// The paired device whose derived id is `id`.
fn find_paired(peers: &Peers, id: &str) -> Result<Peer, String> {
    if !is_device_id(id) {
        return Err("invalid device id".to_owned());
    }
    peers
        .list()
        .into_iter()
        .find(|p| p.fingerprint.device_id() == id)
        .ok_or_else(|| "device not paired".to_owned())
}

/// Checks that `id` names a paired device (for pausing it).
pub fn paired_id(peers: &Peers, id: &str) -> Result<(), String> {
    find_paired(peers, id).map(|_| ())
}

/// What the UI shows for auto sync.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct AutoSyncState {
    pub on: bool,
    pub paused: Vec<String>,
}

pub fn revoke_from(peers: &Peers, id: &str) -> Result<(), String> {
    let peer = find_paired(peers, id)?;
    peers
        .revoke(&peer.fingerprint)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// The pinned fingerprint and mDNS address of the paired device `id`.
/// Manually entered addresses are never targets.
pub fn send_target(
    peers: &Peers,
    devices: &[Device],
    id: &str,
) -> Result<(Fingerprint, SocketAddr), String> {
    let peer = find_paired(peers, id)?;
    mdns_addr(devices, id)
        .map(|addr| (peer.fingerprint, addr))
        .ok_or_else(|| "device offline".to_owned())
}

/// The address mDNS lists for device `id`; manual entries never count.
pub fn mdns_addr(devices: &[Device], id: &str) -> Option<SocketAddr> {
    devices
        .iter()
        .find(|d| !d.manual && d.id == id)
        .and_then(|d| d.addr.parse().ok())
}

/// The name other devices see while pairing: the computer name, trimmed and
/// cut to 64 characters, or "Pastevia".
pub fn display_name(raw: Option<String>) -> String {
    let name: String = raw.unwrap_or_default().trim().chars().take(64).collect();
    if name.is_empty() {
        "Pastevia".to_owned()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::{ClipboardError, MemoryClipboard, SAMPLES};
    use crate::discovery::DeviceList;
    use crate::keystore::MemoryStore;
    use crate::transport::{Identity, Peer};
    use std::sync::Mutex;

    #[test]
    fn add_device_works_without_discovery() {
        let list = Mutex::new(DeviceList::new("a".repeat(32)));
        assert_eq!(add_to(&list, "192.168.1.5"), Ok(()));
        let devices = list_from(&list);
        assert_eq!(devices[0].addr, "192.168.1.5:47321");
        assert!(devices[0].manual);
    }

    #[test]
    fn add_device_rejects_bad_input() {
        let list = Mutex::new(DeviceList::new("a".repeat(32)));
        assert_eq!(add_to(&list, "nope"), Err("invalid address".to_owned()));
        assert!(list_from(&list).is_empty());
    }

    #[test]
    fn poisoned_list_still_works() {
        let list = std::sync::Arc::new(Mutex::new(DeviceList::new("a".repeat(32))));
        let l = std::sync::Arc::clone(&list);
        let _ = std::thread::spawn(move || {
            let _guard = l.lock().unwrap();
            panic!("poison");
        })
        .join();
        assert_eq!(add_to(&list, "10.0.0.1"), Ok(()));
        assert_eq!(list_from(&list).len(), 1);
    }

    #[test]
    fn read_returns_clipboard_text() {
        let mut cb = MemoryClipboard::default();
        cb.write_text("สวัสดี\nบรรทัด 2").unwrap();
        assert_eq!(read_from(&mut cb), Ok("สวัสดี\nบรรทัด 2".to_owned()));
    }

    #[test]
    fn read_empty_is_fixed_message() {
        assert_eq!(
            read_from(&mut MemoryClipboard::default()),
            Err("clipboard has no text".to_owned())
        );
    }

    #[test]
    fn write_round_trips_samples() {
        let mut cb = MemoryClipboard::default();
        for s in SAMPLES {
            write_to(&mut cb, s).unwrap();
            assert_eq!(cb.read_text().unwrap(), *s);
        }
    }

    #[test]
    fn write_accepts_exactly_64_kib() {
        let mut cb = MemoryClipboard::default();
        assert_eq!(write_to(&mut cb, &"a".repeat(MAX_TEXT_BYTES)), Ok(()));
    }

    #[test]
    fn write_rejects_over_64_kib_unchanged() {
        let mut cb = MemoryClipboard::default();
        assert_eq!(
            write_to(&mut cb, &"a".repeat(65537)),
            Err("text exceeds 64 KiB".to_owned())
        );
        assert_eq!(cb.read_text(), Err(ClipboardError::Empty));
    }

    fn temp_peers() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("pastevia-cmd-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d.join("peers.json")
    }

    fn paired(peers: &Peers) -> Peer {
        let p = Peer {
            fingerprint: Identity::generate().fingerprint(),
            name: "PC-2".to_owned(),
        };
        peers.add(p.clone()).unwrap();
        p
    }

    #[test]
    fn load_trust_creates_then_reuses() {
        let store = MemoryStore::default();
        let path = temp_peers();
        let a = load_trust(&store, path.clone()).unwrap();
        let b = load_trust(&store, path).unwrap();
        assert_eq!(a.identity.fingerprint(), b.identity.fingerprint());
    }

    #[test]
    fn load_trust_reports_corrupt_store() {
        let store = MemoryStore::holding(vec![1]);
        assert_eq!(
            load_trust(&store, temp_peers()).err(),
            Some("stored identity is corrupt".to_owned())
        );
    }

    #[test]
    fn load_trust_reports_bad_peers_file() {
        let path = temp_peers();
        std::fs::write(&path, "x").unwrap();
        assert_eq!(
            load_trust(&MemoryStore::default(), path).err(),
            Some("paired-device list is invalid".to_owned())
        );
    }

    #[test]
    fn pairing_ip_accepts_ipv4_forms() {
        let ip = Ipv4Addr::new(192, 168, 1, 5);
        assert_eq!(pairing_ip("192.168.1.5"), Ok(ip));
        assert_eq!(pairing_ip("192.168.1.5:47321"), Ok(ip));
    }

    #[test]
    fn pairing_ip_refuses_ipv6_and_junk() {
        for bad in ["fe80::1", "[fe80::1]:5", "nope"] {
            assert_eq!(pairing_ip(bad), Err("invalid address".to_owned()));
        }
    }

    #[test]
    fn list_paired_hides_fingerprints() {
        let peers = Peers::load(temp_peers()).unwrap();
        let p = paired(&peers);
        let list = list_paired_from(&peers);
        assert_eq!(
            list,
            vec![PairedDevice {
                id: p.fingerprint.device_id(),
                name: "PC-2".to_owned()
            }]
        );
        let json = serde_json::to_value(&list[0]).unwrap();
        assert_eq!(json.as_object().unwrap().len(), 2);
    }

    #[test]
    fn paired_id_validates() {
        let peers = Peers::load(temp_peers()).unwrap();
        let p = paired(&peers);
        assert_eq!(paired_id(&peers, "x"), Err("invalid device id".to_owned()));
        assert_eq!(
            paired_id(&peers, &"a".repeat(32)),
            Err("device not paired".to_owned())
        );
        assert_eq!(paired_id(&peers, &p.fingerprint.device_id()), Ok(()));
    }

    #[test]
    fn auto_sync_state_json() {
        let s = AutoSyncState {
            on: true,
            paused: vec!["b".into()],
        };
        assert_eq!(
            serde_json::to_string(&s).unwrap(),
            r#"{"on":true,"paused":["b"]}"#
        );
    }

    #[test]
    fn revoke_by_device_id() {
        let peers = Peers::load(temp_peers()).unwrap();
        let p = paired(&peers);
        assert_eq!(revoke_from(&peers, &p.fingerprint.device_id()), Ok(()));
        assert!(!peers.contains(&p.fingerprint));
    }

    #[test]
    fn revoke_unknown_is_not_paired() {
        let peers = Peers::load(temp_peers()).unwrap();
        assert_eq!(
            revoke_from(&peers, &"a".repeat(32)),
            Err("device not paired".to_owned())
        );
    }

    #[test]
    fn revoke_bad_id_is_refused() {
        let peers = Peers::load(temp_peers()).unwrap();
        assert_eq!(
            revoke_from(&peers, "xyz"),
            Err("invalid device id".to_owned())
        );
    }

    #[test]
    fn send_target_rules() {
        let peers = Peers::load(temp_peers()).unwrap();
        let p = paired(&peers);
        let id = p.fingerprint.device_id();
        let dev = |id: &str, addr: &str, manual| Device {
            id: id.to_owned(),
            addr: addr.to_owned(),
            manual,
        };
        let err = |r: Result<_, String>| r.err().unwrap();
        assert_eq!(err(send_target(&peers, &[], "xyz")), "invalid device id");
        assert_eq!(
            err(send_target(&peers, &[], &"a".repeat(32))),
            "device not paired"
        );
        assert_eq!(err(send_target(&peers, &[], &id)), "device offline");
        let manual = [dev(&id, "10.0.0.2:47321", true)];
        assert_eq!(err(send_target(&peers, &manual, &id)), "device offline");
        let found = [dev(&id, "10.0.0.2:47321", false)];
        assert_eq!(
            send_target(&peers, &found, &id),
            Ok((p.fingerprint, "10.0.0.2:47321".parse().unwrap()))
        );
    }

    #[test]
    fn display_name_rules() {
        assert_eq!(display_name(None), "Pastevia");
        assert_eq!(display_name(Some("  ".to_owned())), "Pastevia");
        assert_eq!(display_name(Some("ก".repeat(70))).chars().count(), 64);
        assert_eq!(display_name(Some(" PC-1 ".to_owned())), "PC-1");
    }

    #[test]
    fn capability_grants_only_app_commands() {
        let cap = include_str!("../capabilities/default.json");
        for cmd in [
            "read-clipboard",
            "write-clipboard",
            "list-devices",
            "add-device",
            "pairing-wait",
            "pairing-connect",
            "pairing-status",
            "pairing-answer",
            "pairing-cancel",
            "list-paired",
            "revoke-device",
            "send-text",
            "list-incoming",
            "set-auto-sync",
            "set-paused",
            "auto-sync-state",
            "device-name",
            "set-device-name",
        ] {
            assert!(cap.contains(&format!("\"allow-{cmd}\"")), "{cmd}");
        }
        assert!(
            !cap.contains("core:"),
            "capability must not grant core plugins"
        );
    }
}
