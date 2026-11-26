//! LAN device discovery. The device list, input parsing and device id are
//! portable and unit-tested; the mDNS adapter lives in `mdns.rs`.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;

mod mdns;
pub use mdns::{Discovery, MdnsDiscovery};

pub const SERVICE_TYPE: &str = "_pastevia._tcp.local.";
/// Reserved for the PV-06 transport; nothing listens on it yet.
pub const DEFAULT_PORT: u16 = 47321;
/// Bounds the list so a noisy LAN cannot grow it without limit.
pub const MAX_DEVICES: usize = 64;
/// Manual entries get their own budget so a flooded LAN cannot block them.
pub const MAX_MANUAL: usize = 16;

/// Carries only fixed labels so addresses and network text never leak into
/// messages or logs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscoveryError {
    InvalidAddress,
    ListFull,
    Unavailable(&'static str),
}

impl fmt::Display for DiscoveryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidAddress => f.write_str("invalid address"),
            Self::ListFull => f.write_str("device list full"),
            Self::Unavailable(reason) => write!(f, "discovery unavailable: {reason}"),
        }
    }
}

impl std::error::Error for DiscoveryError {}

/// A device id is 32 lowercase hex chars: random, so it reveals nothing.
pub fn is_device_id(s: &str) -> bool {
    s.len() == 32
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Parses `IP` or `IP:port` (IPv6 as `[addr]:port`); the port defaults to
/// `DEFAULT_PORT`. Addresses no device can have are rejected.
pub fn parse_manual(input: &str) -> Result<SocketAddr, DiscoveryError> {
    let input = input.trim();
    let addr = input
        .parse::<SocketAddr>()
        .or_else(|_| {
            input
                .parse::<IpAddr>()
                .map(|ip| SocketAddr::new(ip, DEFAULT_PORT))
        })
        .map_err(|_| DiscoveryError::InvalidAddress)?;
    let ip = addr.ip();
    let broadcast = matches!(ip, IpAddr::V4(v4) if v4.is_broadcast());
    if addr.port() == 0 || ip.is_unspecified() || ip.is_multicast() || broadcast {
        return Err(DiscoveryError::InvalidAddress);
    }
    Ok(addr)
}

/// The device id of a Pastevia instance full name, if it is well formed.
pub fn instance_id(fullname: &str) -> Option<&str> {
    let id = fullname.strip_suffix(SERVICE_TYPE)?.strip_suffix('.')?;
    is_device_id(id).then_some(id)
}

/// One stable address per device: the lowest IPv4, else the lowest IPv6.
pub fn pick_addr(ips: impl IntoIterator<Item = IpAddr>, port: u16) -> Option<SocketAddr> {
    let ips: Vec<IpAddr> = ips.into_iter().collect();
    let v4 = ips.iter().filter(|ip| ip.is_ipv4()).min();
    v4.or_else(|| ips.iter().min())
        .map(|ip| SocketAddr::new(*ip, port))
}

/// Returns the stored device id, replacing a missing or malformed one.
pub fn load_or_create_id(path: &Path) -> io::Result<String> {
    if let Ok(text) = std::fs::read_to_string(path) {
        let text = text.trim();
        if is_device_id(text) {
            return Ok(text.to_owned());
        }
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, &id)?;
    Ok(id)
}

/// The stored id, or a fresh one for this session when it cannot be stored,
/// so a bad app data folder never stops the app.
pub fn id_or_ephemeral(path: Option<&Path>) -> String {
    path.and_then(|p| load_or_create_id(p).ok())
        .unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string())
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Device {
    pub id: String,
    pub addr: String,
    pub manual: bool,
}

pub struct DeviceList {
    own_id: String,
    devices: BTreeMap<String, Device>,
}

impl DeviceList {
    pub fn new(own_id: String) -> Self {
        Self {
            own_id,
            devices: BTreeMap::new(),
        }
    }

    pub fn found(&mut self, id: &str, addr: SocketAddr) {
        if id != self.own_id {
            self.insert(id.to_owned(), addr, false, MAX_DEVICES);
        }
    }

    pub fn lost(&mut self, id: &str) {
        self.devices.remove(id);
    }

    pub fn add_manual(&mut self, addr: SocketAddr) -> Result<(), DiscoveryError> {
        if self.insert(format!("manual-{addr}"), addr, true, MAX_MANUAL) {
            Ok(())
        } else {
            Err(DiscoveryError::ListFull)
        }
    }

    pub fn snapshot(&self) -> Vec<Device> {
        self.devices.values().cloned().collect()
    }

    pub fn mdns_ids(&self) -> Vec<String> {
        self.devices
            .values()
            .filter(|d| !d.manual)
            .map(|d| d.id.clone())
            .collect()
    }

    /// Inserts or updates; a new entry needs room in its own kind's budget.
    fn insert(&mut self, id: String, addr: SocketAddr, manual: bool, cap: usize) -> bool {
        let used = self.devices.values().filter(|d| d.manual == manual).count();
        if used >= cap && !self.devices.contains_key(&id) {
            return false;
        }
        let addr = addr.to_string();
        self.devices.insert(id.clone(), Device { id, addr, manual });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;

    fn id(n: usize) -> String {
        format!("{n:032x}")
    }

    fn addr(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    fn temp_path() -> std::path::PathBuf {
        std::env::temp_dir()
            .join(format!("pv05-{}", uuid::Uuid::new_v4().simple()))
            .join("device-id")
    }

    #[test]
    fn device_id_rule() {
        assert!(is_device_id(&"a".repeat(32)));
        assert!(!is_device_id(&"A".repeat(32)));
        assert!(!is_device_id(&"a".repeat(31)));
        assert!(!is_device_id("manual-1.2.3.4:1"));
    }

    #[test]
    fn parses_manual_inputs() {
        assert_eq!(
            parse_manual(" 192.168.1.5 ").unwrap().to_string(),
            "192.168.1.5:47321"
        );
        assert_eq!(parse_manual("192.168.1.5:5000").unwrap().port(), 5000);
        assert_eq!(parse_manual("[fe80::1]:5000").unwrap().port(), 5000);
        assert_eq!(parse_manual("fe80::1").unwrap().port(), 47321);
    }

    #[test]
    fn rejects_bad_manual_inputs() {
        for s in [
            "",
            "host.local",
            "0.0.0.0",
            "224.0.0.251",
            "255.255.255.255",
            "1.2.3.4:0",
            "::",
            "1.2.3.4:99999",
        ] {
            assert_eq!(parse_manual(s), Err(DiscoveryError::InvalidAddress), "{s}");
        }
    }

    #[test]
    fn found_lost_and_snapshot() {
        let mut list = DeviceList::new(id(0));
        list.found(&id(2), addr("10.0.0.2:47321"));
        list.found(&id(1), addr("10.0.0.1:47321"));
        let snap = list.snapshot();
        assert_eq!(snap.len(), 2);
        assert_eq!(snap[0].id, id(1));
        assert_eq!(snap[0].addr, "10.0.0.1:47321");
        assert!(!snap[0].manual);
        list.lost(&id(1));
        assert_eq!(list.snapshot().len(), 1);
        assert_eq!(list.snapshot()[0].id, id(2));
    }

    #[test]
    fn found_updates_address() {
        let mut list = DeviceList::new(id(0));
        list.found(&id(1), addr("10.0.0.1:47321"));
        list.found(&id(1), addr("10.0.0.9:47321"));
        let snap = list.snapshot();
        assert_eq!(snap.len(), 1);
        assert_eq!(snap[0].addr, "10.0.0.9:47321");
    }

    #[test]
    fn ignores_own_id() {
        let mut list = DeviceList::new(id(0));
        list.found(&id(0), addr("10.0.0.1:47321"));
        assert!(list.snapshot().is_empty());
    }

    #[test]
    fn caps_at_64() {
        let mut list = DeviceList::new(id(0));
        for n in 1..=70 {
            list.found(&id(n), addr("10.0.0.1:47321"));
        }
        assert_eq!(list.snapshot().len(), MAX_DEVICES);
        list.found(&id(1), addr("10.0.0.5:47321"));
        assert_eq!(list.snapshot()[0].addr, "10.0.0.5:47321");
    }

    #[test]
    fn manual_has_its_own_budget() {
        let mut list = DeviceList::new(id(0));
        for n in 1..=70 {
            list.found(&id(n), addr("10.0.0.1:47321"));
        }
        assert_eq!(list.add_manual(addr("10.0.0.7:47321")), Ok(()));
        assert_eq!(list.snapshot().len(), MAX_DEVICES + 1);
    }

    #[test]
    fn manual_full_is_an_error() {
        let mut list = DeviceList::new(id(0));
        for n in 1..=MAX_MANUAL {
            let a = SocketAddr::new([10, 0, 1, n as u8].into(), 47321);
            assert_eq!(list.add_manual(a), Ok(()));
        }
        assert_eq!(
            list.add_manual(addr("10.0.2.1:47321")),
            Err(DiscoveryError::ListFull)
        );
        assert_eq!(list.add_manual(addr("10.0.1.1:47321")), Ok(()));
        assert_eq!(DiscoveryError::ListFull.to_string(), "device list full");
    }

    #[test]
    fn unwritable_id_path_falls_back_to_a_session_id() {
        let dir = std::env::temp_dir().join(format!("pv05-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(dir.join("device-id")).unwrap();
        assert!(is_device_id(&id_or_ephemeral(Some(&dir.join("device-id")))));
        assert!(is_device_id(&id_or_ephemeral(None)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn manual_entries() {
        let mut list = DeviceList::new(id(0));
        list.add_manual(addr("10.0.0.7:5000")).unwrap();
        list.add_manual(addr("10.0.0.7:5000")).unwrap();
        list.found(&id(1), addr("10.0.0.1:47321"));
        let snap = list.snapshot();
        assert_eq!(snap.len(), 2);
        let manual = snap.iter().find(|d| d.manual).unwrap();
        assert_eq!(manual.id, "manual-10.0.0.7:5000");
        assert_eq!(manual.addr, "10.0.0.7:5000");
        assert_eq!(list.mdns_ids(), vec![id(1)]);
    }

    #[test]
    fn creates_and_reuses_id() {
        let path = temp_path();
        let first = load_or_create_id(&path).unwrap();
        assert!(is_device_id(&first));
        assert_eq!(load_or_create_id(&path).unwrap(), first);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn bad_id_file_is_replaced() {
        let path = temp_path();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "hello").unwrap();
        let new = load_or_create_id(&path).unwrap();
        assert!(is_device_id(&new));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), new);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn error_labels_are_fixed() {
        assert_eq!(
            DiscoveryError::InvalidAddress.to_string(),
            "invalid address"
        );
        assert_eq!(
            DiscoveryError::Unavailable("x").to_string(),
            "discovery unavailable: x"
        );
    }

    #[test]
    fn instance_id_from_fullname() {
        let full = format!("{}._pastevia._tcp.local.", id(1));
        assert_eq!(instance_id(&full), Some(id(1).as_str()));
        assert_eq!(instance_id("printer._pastevia._tcp.local."), None);
        assert_eq!(instance_id(&format!("{}._http._tcp.local.", id(1))), None);
    }

    #[test]
    fn pick_addr_prefers_lowest_ipv4() {
        let ips: Vec<std::net::IpAddr> = ["fe80::1", "10.0.0.9", "10.0.0.2"]
            .iter()
            .map(|s| s.parse().unwrap())
            .collect();
        assert_eq!(pick_addr(ips, 47321), Some(addr("10.0.0.2:47321")));
        let v6: Vec<std::net::IpAddr> =
            vec!["fe80::2".parse().unwrap(), "fe80::1".parse().unwrap()];
        assert_eq!(pick_addr(v6, 5), Some(addr("[fe80::1]:5")));
        assert_eq!(pick_addr(Vec::new(), 5), None);
    }

    #[test]
    fn constants() {
        assert_eq!(SERVICE_TYPE, "_pastevia._tcp.local.");
        assert_eq!(DEFAULT_PORT, 47321);
        assert_eq!(MAX_DEVICES, 64);
    }
}
