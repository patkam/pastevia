use crate::autosync::AutoSync;
use crate::clipboard::{Clipboard, ClipboardError};
use crate::discovery::{Device, DeviceList, is_device_id, parse_manual};
use crate::files;
use crate::keystore::{SecretStore, load_or_create};
use crate::picture::Picture;
use crate::settings::SettingsStore;
use crate::sync::{HISTORY_FAILED, Images, Inbox, NO_ITEM, NO_RICH_TEXT};
use crate::transport::{Config, Fingerprint, Identity, Kind, Peer, Peers};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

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

pub fn read_image_from(cb: &mut impl Clipboard) -> Result<Picture, String> {
    cb.read_image().map_err(|e| e.to_string())
}

pub fn write_image_to(cb: &mut impl Clipboard, images: &Images, id: u64) -> Result<(), String> {
    let picture = images.get(id).map_err(str::to_owned)?;
    cb.write_image(&picture).map_err(|e| e.to_string())
}

pub fn read_file_from(cb: &mut impl Clipboard) -> Result<Vec<u8>, String> {
    let files = cb.read_files().map_err(|e| match e {
        ClipboardError::Empty => files::NO_FILE.to_owned(),
        ClipboardError::NotSupported => files::NO_FILES_HERE.to_owned(),
        e => e.to_string(),
    })?;
    files::read_one(&files, pastevia_proto::MAX_FILE_BYTES).map_err(str::to_owned)
}

#[cfg(windows)]
pub fn save_with(
    images: &Arc<Images>,
    id: u64,
    ask: impl FnOnce(&str) -> Option<PathBuf>,
) -> Result<bool, String> {
    let saving = images.begin_save(id)?;
    let Some(path) = ask(&saving.name().replace('%', "_")) else {
        return Ok(false);
    };
    files::write_saved(&path, saving.content())?;
    saving.done();
    Ok(true)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outgoing {
    Rich(Vec<u8>),
    Plain(String),
}

pub const CONVERT_LIMIT: Duration = Duration::from_secs(5);

pub fn outgoing_with(
    cb: &mut impl Clipboard,
    limit: Duration,
    convert: impl FnOnce(&str) -> Option<Vec<u8>> + Send + 'static,
) -> Result<Outgoing, String> {
    let plain = read_from(cb);
    let rich = match cb.read_html() {
        Ok(html) => {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || tx.send(convert(&html)));
            rx.recv_timeout(limit).ok().flatten()
        }
        Err(ClipboardError::Empty) => None,
        Err(ClipboardError::NotSupported) => return Err(NO_RICH_TEXT.to_owned()),
        Err(e) => return Err(e.to_string()),
    };
    match rich {
        Some(bytes) => Ok(Outgoing::Rich(bytes)),
        None => plain.map(Outgoing::Plain),
    }
}

pub fn read_outgoing(cb: &mut impl Clipboard, limit: Duration) -> Result<Outgoing, String> {
    #[cfg(windows)]
    let convert = crate::html::convert;
    #[cfg(not(windows))]
    let convert = |_: &str| None;
    outgoing_with(cb, limit, convert)
}

pub fn copy_item(cb: &mut impl Clipboard, inbox: &Inbox, id: u64) -> Result<(), String> {
    let Some(rich) = inbox.rich(id).map_err(str::to_owned)? else {
        let item = inbox.list().into_iter().find(|i| i.id == id);
        return write_to(cb, &item.ok_or(NO_ITEM)?.text);
    };
    let html = rich.html.as_deref().ok_or(ClipboardError::NotSupported);
    match html.and_then(|html| cb.write_html(html, &rich.text)) {
        Err(ClipboardError::NotSupported) => cb.write_text(&rich.text),
        written => written,
    }
    .map_err(|e| e.to_string())
}

pub fn preview_of(images: &Images, id: u64) -> Result<String, String> {
    use base64::Engine;
    let p = images.get(id).map_err(str::to_owned)?;
    Ok(format!(
        "data:{};base64,{}",
        p.mime.as_str(),
        base64::engine::general_purpose::STANDARD.encode(&p.bytes)
    ))
}

pub fn shared_from(reply: serde_json::Value) -> Result<String, String> {
    match crate::clipboard::text_reply(reply) {
        Ok(text) if text.len() > MAX_TEXT_BYTES => Err("text exceeds 64 KiB".to_owned()),
        Ok(text) => Ok(text),
        Err(ClipboardError::Empty) => Ok(String::new()),
        Err(e) => Err(e.to_string()),
    }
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

fn save_manual(list: &Mutex<DeviceList>, store: &SettingsStore) -> Result<(), String> {
    store.update(|s| {
        s.manual = list_from(list)
            .into_iter()
            .filter(|d| d.manual)
            .map(|d| d.addr)
            .collect();
    })
}

pub fn add_manual(
    list: &Mutex<DeviceList>,
    store: &SettingsStore,
    input: &str,
) -> Result<(), String> {
    add_to(list, input)?;
    save_manual(list, store)
}

pub fn remove_manual(
    list: &Mutex<DeviceList>,
    store: &SettingsStore,
    input: &str,
) -> Result<(), String> {
    let addr = parse_manual(input).map_err(|e| e.to_string())?;
    lock(list).remove_manual(addr);
    save_manual(list, store)
}

pub fn restore_manual(list: &Mutex<DeviceList>, saved: &[String]) {
    for addr in saved {
        let _ = add_to(list, addr);
    }
}

pub struct Trust {
    pub identity: Arc<Identity>,
    pub peers: Peers,
}

pub fn load_trust(store: &dyn SecretStore, peers_path: PathBuf) -> Result<Trust, String> {
    let identity = load_or_create(store).map_err(|e| e.to_string())?;
    let peers = Peers::load(peers_path).map_err(|e| e.to_string())?;
    Ok(Trust {
        identity: Arc::new(identity),
        peers,
    })
}

pub fn reset_identity(store: &dyn SecretStore, peers: &Peers, inbox: &Inbox) -> Result<(), String> {
    peers.drop_where(|_| true).map_err(|e| e.to_string())?;
    inbox.clear().map_err(|_| HISTORY_FAILED.to_owned())?;
    let fresh = Identity::generate();
    store.save(&fresh.to_bytes()).map_err(|e| e.to_string())
}

pub fn pairing_ip(input: &str) -> Result<Ipv4Addr, String> {
    match parse_manual(input) {
        Ok(SocketAddr::V4(a)) => Ok(*a.ip()),
        _ => Err("invalid address".to_owned()),
    }
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct PairedDevice {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub account: bool,
}

pub fn list_paired_from(peers: &Peers, member: impl Fn(&str) -> bool) -> Vec<PairedDevice> {
    peers
        .list()
        .into_iter()
        .map(|p| PairedDevice {
            account: member(&p.fingerprint.device_id()),
            id: p.fingerprint.device_id(),
            name: p.name,
            kind: p.kind,
        })
        .collect()
}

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

fn app_target(peers: &Peers, id: &str, refusal: &str) -> Result<(), String> {
    match find_paired(peers, id)?.kind {
        Kind::Web => Err(refusal.to_owned()),
        Kind::App => Ok(()),
    }
}

pub fn image_target(peers: &Peers, id: &str) -> Result<(), String> {
    app_target(peers, id, "images are not sent to a web browser")
}

pub fn rich_target(peers: &Peers, id: &str) -> Result<(), String> {
    app_target(peers, id, "formatted text is not sent to a web browser")
}

pub fn file_target(peers: &Peers, id: &str) -> Result<(), String> {
    app_target(peers, id, "files are not sent to a web browser")
}

pub fn paired_id(peers: &Peers, id: &str) -> Result<(), String> {
    find_paired(peers, id).map(|_| ())
}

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

pub const SEND_LIMIT: Duration = Duration::from_secs(10);
pub const IMAGE_SEND_LIMIT: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct LastGood(Mutex<std::collections::HashMap<String, SocketAddr>>);

impl LastGood {
    fn map(&self) -> MutexGuard<'_, std::collections::HashMap<String, SocketAddr>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn get(&self, id: &str) -> Option<SocketAddr> {
        self.map().get(id).copied()
    }

    pub fn set(&self, id: &str, addr: SocketAddr) {
        self.map().insert(id.to_owned(), addr);
    }

    pub fn forget(&self, id: &str) {
        self.map().remove(id);
    }
}

pub fn send_candidates(
    peers: &Peers,
    devices: &[Device],
    id: &str,
    last: Option<SocketAddr>,
    relay_on: bool,
) -> Result<(Fingerprint, Vec<SocketAddr>), String> {
    let peer = find_paired(peers, id)?;
    let mut addrs: Vec<SocketAddr> = devices
        .iter()
        .filter(|d| d.manual)
        .filter_map(|d| d.addr.parse().ok())
        .collect();
    if let Some(i) = last.and_then(|l| addrs.iter().position(|a| *a == l)) {
        let good = addrs.remove(i);
        addrs.insert(0, good);
    }
    if let Some(addr) = mdns_addr(devices, id) {
        addrs.insert(0, addr);
    }
    if addrs.is_empty() && !relay_on {
        return Err("device offline".to_owned());
    }
    Ok((peer.fingerprint, addrs))
}

pub const LAN_REACH: Duration = Duration::from_secs(2);
pub const RELAY_TRIES: usize = 3;

pub fn lan_config(relay_on: bool) -> Config {
    if relay_on {
        Config {
            connect_timeout: LAN_REACH,
            ..Config::default()
        }
    } else {
        Config::default()
    }
}
pub const FINAL: [&str; 10] = [
    "text exceeds 64 KiB",
    "device has no room for the image",
    "unsupported image",
    "device does not support images",
    "device has no room for the text",
    NO_RICH_TEXT,
    "formatted text refused",
    "device has no room for the file",
    "device does not support files",
    "file refused",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Lan(SocketAddr),
    Relay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelayTry {
    Retry,
    Final(&'static str),
}

fn limit_label(limit: Duration) -> &'static str {
    if limit == IMAGE_SEND_LIMIT {
        "sending took too long"
    } else {
        "device offline"
    }
}

pub async fn send_hybrid<L, LF, R, RF>(
    addrs: &[SocketAddr],
    limit: Duration,
    mut lan: L,
    relay: Option<R>,
) -> Result<Route, String>
where
    L: FnMut(SocketAddr) -> LF,
    LF: Future<Output = Result<(), &'static str>>,
    R: FnMut() -> RF,
    RF: Future<Output = Result<(), RelayTry>>,
{
    let attempts = async {
        let mut last = "device offline";
        for addr in addrs {
            match lan(*addr).await {
                Ok(()) => return Ok(Route::Lan(*addr)),
                Err("device offline") => {}
                Err(e @ "device not trusted") => last = e,
                Err(e) if FINAL.contains(&e) || relay.is_none() => return Err(e.to_owned()),
                Err(e) => last = e,
            }
        }
        let Some(mut relay) = relay else {
            return Err(last.to_owned());
        };
        for _ in 0..RELAY_TRIES {
            match relay().await {
                Ok(()) => return Ok(Route::Relay),
                Err(RelayTry::Final("device offline")) if last == "device not trusted" => break,
                Err(RelayTry::Final(e)) => return Err(e.to_owned()),
                Err(RelayTry::Retry) => {}
            }
        }
        Err(last.to_owned())
    };
    tokio::time::timeout(limit, attempts)
        .await
        .unwrap_or_else(|_| Err(limit_label(limit).to_owned()))
}

#[derive(PartialEq, Eq, serde::Serialize)]
pub struct QrImage {
    pub size: usize,
    pub cells: Vec<bool>,
}

impl std::fmt::Debug for QrImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "QrImage({}x{})", self.size, self.size)
    }
}

pub fn qr_image(text: &str) -> Option<QrImage> {
    let code = qrcode::QrCode::with_error_correction_level(text, qrcode::EcLevel::M).ok()?;
    Some(QrImage {
        size: code.width(),
        cells: code
            .to_colors()
            .into_iter()
            .map(|c| c == qrcode::Color::Dark)
            .collect(),
    })
}

pub fn queue_outgoing(
    autosync: &AutoSync,
    read: impl FnOnce() -> Result<String, String>,
) -> Result<Option<String>, String> {
    if !autosync.is_on() {
        return Ok(None);
    }
    let text = read()?;
    Ok(autosync.outgoing(&text).then_some(text))
}

pub fn mdns_addr(devices: &[Device], id: &str) -> Option<SocketAddr> {
    devices
        .iter()
        .find(|d| !d.manual && d.id == id)
        .and_then(|d| d.addr.parse().ok())
}

pub fn display_name(raw: Option<String>) -> String {
    let name: String = raw.unwrap_or_default().trim().chars().take(64).collect();
    if name.is_empty() {
        "Pastevia".to_owned()
    } else {
        name
    }
}

pub const NO_UPDATE_PAGE: &str = "update page unavailable";

pub fn release_page(version: &str) -> Result<String, String> {
    let ok = (5..=40).contains(&version.len())
        && version.starts_with(|c: char| c.is_ascii_digit())
        && !version.contains("..")
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    if !ok {
        return Err(NO_UPDATE_PAGE.to_owned());
    }
    Ok(format!(
        "https://github.com/patkam/pastevia/releases/tag/v{version}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::{MemoryClipboard, SAMPLES};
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

    fn empty_list() -> Mutex<DeviceList> {
        Mutex::new(DeviceList::new("a".repeat(32)))
    }

    fn settings_file() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("manual-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("settings.json")
    }

    fn after_restart(path: &std::path::Path) -> Vec<String> {
        let list = empty_list();
        restore_manual(&list, &crate::settings::load(path).manual);
        list_from(&list).into_iter().map(|d| d.addr).collect()
    }

    #[test]
    fn typed_addresses_survive_a_restart_until_removed() {
        let path = settings_file();
        let store = SettingsStore::new(Some(path.clone()), Default::default());
        let list = empty_list();
        list.lock()
            .unwrap()
            .found(&"b".repeat(32), "10.0.0.9:47321".parse().unwrap());
        add_manual(&list, &store, "192.168.1.5").unwrap();
        add_manual(&list, &store, "[fe80::1]:5000").unwrap();
        assert_eq!(
            after_restart(&path),
            ["192.168.1.5:47321", "[fe80::1]:5000"]
        );

        remove_manual(&list, &store, "192.168.1.5:47321").unwrap();
        assert_eq!(after_restart(&path), ["[fe80::1]:5000"]);
        remove_manual(&list, &store, "10.0.0.9:47321").unwrap();
        assert_eq!(list_from(&list).len(), 2);
    }

    #[test]
    fn refused_address_is_not_saved() {
        let path = settings_file();
        let store = SettingsStore::new(Some(path.clone()), Default::default());
        let bad = Err("invalid address".to_owned());
        assert_eq!(add_manual(&empty_list(), &store, "nope"), bad);
        assert_eq!(remove_manual(&empty_list(), &store, "nope"), bad);
        assert!(!path.exists());
    }

    #[test]
    fn unsaved_address_works_until_exit_and_says_so() {
        let list = empty_list();
        let store = SettingsStore::new(None, Default::default());
        assert_eq!(
            add_manual(&list, &store, "192.168.1.5"),
            Err(crate::settings::NOT_SAVED.to_owned())
        );
        assert_eq!(list_from(&list).len(), 1);
    }

    #[test]
    fn restore_skips_bad_and_surplus_addresses() {
        let list = empty_list();
        let mut saved = vec!["nope".to_owned(), "0.0.0.0:1".to_owned()];
        saved.extend((1..=20).map(|n| format!("10.0.0.{n}:47321")));
        restore_manual(&list, &saved);
        assert_eq!(list_from(&list).len(), crate::discovery::MAX_MANUAL);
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
    fn shared_reply_is_parsed_and_bounded() {
        use serde_json::json;
        assert_eq!(shared_from(json!({})), Ok(String::new()));
        assert_eq!(shared_from(json!({ "text": null })), Ok(String::new()));
        assert_eq!(
            shared_from(json!({ "text": "ก\r\n😀" })),
            Ok("ก\r\n😀".to_owned())
        );
        assert!(shared_from(json!({ "text": 5 })).is_err());
        let max = "a".repeat(MAX_TEXT_BYTES);
        assert_eq!(shared_from(json!({ "text": max })), Ok(max));
        assert_eq!(
            shared_from(json!({ "text": "a".repeat(MAX_TEXT_BYTES + 1) })),
            Err("text exceeds 64 KiB".to_owned())
        );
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
            kind: crate::transport::Kind::App,
            origin: crate::transport::Origin::Lan,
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
        let list = list_paired_from(&peers, |_| true);
        assert_eq!(
            list,
            vec![PairedDevice {
                id: p.fingerprint.device_id(),
                name: "PC-2".to_owned(),
                kind: Kind::App,
                account: true,
            }]
        );
        let json = serde_json::to_value(&list[0]).unwrap();
        assert_eq!(json.as_object().unwrap().len(), 4);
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
    fn qr_image_is_a_square_with_finder_corners() {
        let link = format!(
            "pastevia://pair?v=1&h=192.168.1.5&p=47322&f={}&s={}",
            "ab".repeat(32),
            "0f".repeat(32)
        );
        let img = qr_image(&link).unwrap();
        assert!(img.size >= 21);
        assert_eq!(img.cells.len(), img.size * img.size);
        let at = |x: usize, y: usize| img.cells[y * img.size + x];
        let n = img.size;
        for (x, y) in [(0, 0), (6, 0), (0, 6), (n - 1, 0), (0, n - 1)] {
            assert!(at(x, y), "({x},{y})");
        }
        assert!(!at(7, 7));
        assert_eq!(
            format!("{img:?}"),
            format!("QrImage({}x{})", img.size, img.size)
        );
        assert_eq!(qr_image(&link), Some(img));
    }

    #[test]
    fn queue_outgoing_off_does_not_read() {
        let read = || -> Result<String, String> { panic!("read while off") };
        assert_eq!(queue_outgoing(&AutoSync::new(), read), Ok(None));
    }

    #[test]
    fn queue_outgoing_on_queues_new_text_once() {
        let a = AutoSync::new();
        a.set_on(true);
        assert_eq!(
            queue_outgoing(&a, || Ok("ก
b"
            .to_owned())),
            Ok(Some(
                "ก
b"
                .to_owned()
            ))
        );
        assert_eq!(
            queue_outgoing(&a, || Ok("ก
b"
            .to_owned())),
            Ok(None)
        );
    }

    #[test]
    fn queue_outgoing_skips_received_text() {
        let a = AutoSync::new();
        a.set_on(true);
        assert!(a.incoming("b", "t"));
        assert_eq!(queue_outgoing(&a, || Ok("t".to_owned())), Ok(None));
    }

    #[test]
    fn queue_outgoing_passes_read_error() {
        let a = AutoSync::new();
        a.set_on(true);
        assert_eq!(
            queue_outgoing(&a, || Err("clipboard unavailable: denied".to_owned())),
            Err("clipboard unavailable: denied".to_owned())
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

    fn dev(id: &str, addr: &str, manual: bool) -> Device {
        Device {
            id: id.to_owned(),
            addr: addr.to_owned(),
            manual,
        }
    }

    fn sa(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    #[test]
    fn send_candidates_unpaired_is_refused() {
        let peers = Peers::load(temp_peers()).unwrap();
        paired(&peers);
        let err = |r: Result<_, String>| r.err().unwrap();
        assert_eq!(
            err(send_candidates(&peers, &[], "xyz", None, false)),
            "invalid device id"
        );
        assert_eq!(
            err(send_candidates(&peers, &[], &"a".repeat(32), None, false)),
            "device not paired"
        );
    }

    #[test]
    fn send_candidates_without_any_address_is_offline() {
        let peers = Peers::load(temp_peers()).unwrap();
        let id = paired(&peers).fingerprint.device_id();
        assert_eq!(
            send_candidates(&peers, &[], &id, None, false),
            Err("device offline".to_owned())
        );
    }

    #[test]
    fn send_candidates_tries_mdns_then_manual() {
        let peers = Peers::load(temp_peers()).unwrap();
        let p = paired(&peers);
        let id = p.fingerprint.device_id();
        let devices = [
            dev("manual-10.0.0.9:47321", "10.0.0.9:47321", true),
            dev(&id, "10.0.0.2:47321", false),
        ];
        assert_eq!(
            send_candidates(&peers, &devices, &id, Some(sa("10.0.0.9:47321")), false),
            Ok((
                p.fingerprint,
                vec![sa("10.0.0.2:47321"), sa("10.0.0.9:47321")]
            ))
        );
    }

    #[test]
    fn send_candidates_falls_back_to_manual_in_order() {
        let peers = Peers::load(temp_peers()).unwrap();
        let p = paired(&peers);
        let id = p.fingerprint.device_id();
        let devices = [
            dev("manual-10.0.2.2:47321", "10.0.2.2:47321", true),
            dev(&"b".repeat(32), "10.0.0.5:47321", false),
            dev("manual-127.0.0.1:47331", "127.0.0.1:47331", true),
        ];
        assert_eq!(
            send_candidates(&peers, &devices, &id, None, false),
            Ok((
                p.fingerprint,
                vec![sa("10.0.2.2:47321"), sa("127.0.0.1:47331")]
            ))
        );
    }

    #[test]
    fn send_candidates_puts_last_good_first() {
        let peers = Peers::load(temp_peers()).unwrap();
        let id = paired(&peers).fingerprint.device_id();
        let devices = [
            dev("manual-10.0.2.2:47321", "10.0.2.2:47321", true),
            dev("manual-127.0.0.1:47331", "127.0.0.1:47331", true),
        ];
        let (_, addrs) =
            send_candidates(&peers, &devices, &id, Some(sa("127.0.0.1:47331")), false).unwrap();
        assert_eq!(addrs, vec![sa("127.0.0.1:47331"), sa("10.0.2.2:47321")]);
    }

    #[test]
    fn send_candidates_ignores_last_good_not_in_list() {
        let peers = Peers::load(temp_peers()).unwrap();
        let id = paired(&peers).fingerprint.device_id();
        let devices = [dev("manual-10.0.2.2:47321", "10.0.2.2:47321", true)];
        let (_, addrs) =
            send_candidates(&peers, &devices, &id, Some(sa("10.9.9.9:47321")), false).unwrap();
        assert_eq!(addrs, vec![sa("10.0.2.2:47321")]);
    }

    type Tried = Arc<Mutex<Vec<SocketAddr>>>;

    fn scripted(
        results: Vec<Result<(), &'static str>>,
    ) -> (
        Tried,
        impl FnMut(SocketAddr) -> std::future::Ready<Result<(), &'static str>>,
    ) {
        let tried: Tried = Arc::default();
        let log = Arc::clone(&tried);
        let mut results = results.into_iter();
        (tried, move |a| {
            log.lock().unwrap().push(a);
            std::future::ready(results.next().unwrap())
        })
    }

    type RelayFut = std::future::Ready<Result<(), RelayTry>>;
    const NO_RELAY: Option<fn() -> RelayFut> = None;

    fn relay_script(
        results: Vec<Result<(), RelayTry>>,
    ) -> (Arc<Mutex<usize>>, impl FnMut() -> RelayFut) {
        let calls = Arc::new(Mutex::new(0));
        let c = Arc::clone(&calls);
        let mut results = results.into_iter();
        (calls, move || {
            *c.lock().unwrap() += 1;
            std::future::ready(results.next().unwrap())
        })
    }

    #[tokio::test]
    async fn lan_success_skips_relay() {
        let addrs = [sa("10.0.0.1:1")];
        let (_, lan) = scripted(vec![Ok(())]);
        let (calls, relay) = relay_script(vec![]);
        assert_eq!(
            send_hybrid(&addrs, SEND_LIMIT, lan, Some(relay)).await,
            Ok(Route::Lan(addrs[0]))
        );
        assert_eq!(*calls.lock().unwrap(), 0);
    }

    #[tokio::test]
    async fn lan_offline_falls_to_relay() {
        let addrs = [sa("10.0.0.1:1"), sa("10.0.0.2:2")];
        let (tried, lan) = scripted(vec![Err("device offline"), Err("device not trusted")]);
        let (calls, relay) = relay_script(vec![Ok(())]);
        assert_eq!(
            send_hybrid(&addrs, SEND_LIMIT, lan, Some(relay)).await,
            Ok(Route::Relay)
        );
        assert_eq!(tried.lock().unwrap().len(), 2);
        assert_eq!(*calls.lock().unwrap(), 1);
    }

    #[tokio::test]
    async fn lan_no_reply_tries_next_address_then_relay() {
        let addrs = [sa("10.0.0.1:1"), sa("10.0.0.2:2")];
        let (tried, lan) = scripted(vec![Err("no reply from device"), Err("device offline")]);
        let (_, relay) = relay_script(vec![Ok(())]);
        assert_eq!(
            send_hybrid(&addrs, SEND_LIMIT, lan, Some(relay)).await,
            Ok(Route::Relay)
        );
        assert_eq!(tried.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn rejected_on_lan_is_final() {
        let addrs = [sa("10.0.0.1:1")];
        for e in FINAL {
            let (_, lan) = scripted(vec![Err(e)]);
            let (calls, relay) = relay_script(vec![]);
            assert_eq!(
                send_hybrid(&addrs, SEND_LIMIT, lan, Some(relay)).await,
                Err(e.to_owned())
            );
            assert_eq!(*calls.lock().unwrap(), 0);
        }
    }

    #[tokio::test]
    async fn relay_retries_up_to_three() {
        let (_, lan) = scripted(vec![]);
        let (calls, relay) = relay_script(vec![Err(RelayTry::Retry); 4]);
        assert_eq!(
            send_hybrid(&[], SEND_LIMIT, lan, Some(relay)).await,
            Err("device offline".to_owned())
        );
        assert_eq!(*calls.lock().unwrap(), RELAY_TRIES);
    }

    #[tokio::test]
    async fn relay_retry_then_success() {
        let (_, lan) = scripted(vec![]);
        let (calls, relay) = relay_script(vec![Err(RelayTry::Retry), Ok(())]);
        assert_eq!(
            send_hybrid(&[], SEND_LIMIT, lan, Some(relay)).await,
            Ok(Route::Relay)
        );
        assert_eq!(*calls.lock().unwrap(), 2);
    }

    #[tokio::test]
    async fn relay_final_stops_at_once() {
        let (_, lan) = scripted(vec![]);
        let (calls, relay) = relay_script(vec![Err(RelayTry::Final("device offline"))]);
        assert_eq!(
            send_hybrid(&[], SEND_LIMIT, lan, Some(relay)).await,
            Err("device offline".to_owned())
        );
        assert_eq!(*calls.lock().unwrap(), 1);
    }

    #[tokio::test]
    async fn exhausted_relay_keeps_the_lan_no_reply_error() {
        let addrs = [sa("10.0.0.1:1")];
        let (_, lan) = scripted(vec![Err("no reply from device")]);
        let (_, relay) = relay_script(vec![Err(RelayTry::Retry); 3]);
        assert_eq!(
            send_hybrid(&addrs, SEND_LIMIT, lan, Some(relay)).await,
            Err("no reply from device".to_owned())
        );
    }

    #[tokio::test(start_paused = true)]
    async fn unreachable_relay_is_bounded_by_limit() {
        let started = tokio::time::Instant::now();
        let result = send_hybrid(
            &[sa("10.0.0.1:1")],
            SEND_LIMIT,
            |_| std::future::ready(Err("device offline")),
            Some(std::future::pending::<Result<(), RelayTry>>),
        )
        .await;
        assert_eq!(result, Err("device offline".to_owned()));
        assert_eq!(started.elapsed(), SEND_LIMIT);
    }

    #[test]
    fn lan_reach_applies_only_with_relay() {
        assert_eq!(lan_config(true).connect_timeout, LAN_REACH);
        assert_eq!(lan_config(false), Config::default());
    }

    #[test]
    fn empty_addrs_with_relay_is_ok() {
        let peers = Peers::load(temp_peers()).unwrap();
        let fp = paired(&peers).fingerprint;
        let r = send_candidates(&peers, &[], &fp.device_id(), None, true);
        assert_eq!(r, Ok((fp, vec![])));
    }

    #[tokio::test]
    async fn send_hybrid_returns_first_success() {
        let addrs = [sa("10.0.0.1:1"), sa("10.0.0.2:2")];
        let (tried, send) = scripted(vec![Ok(()), Ok(())]);
        assert_eq!(
            send_hybrid(&addrs, SEND_LIMIT, send, NO_RELAY).await,
            Ok(Route::Lan(addrs[0]))
        );
        assert_eq!(*tried.lock().unwrap(), vec![addrs[0]]);
    }

    #[tokio::test]
    async fn send_hybrid_skips_a_wrong_peer() {
        let addrs = [sa("10.0.0.1:1"), sa("10.0.0.2:2")];
        let (tried, send) = scripted(vec![Err("device not trusted"), Ok(())]);
        assert_eq!(
            send_hybrid(&addrs, SEND_LIMIT, send, NO_RELAY).await,
            Ok(Route::Lan(addrs[1]))
        );
        assert_eq!(*tried.lock().unwrap(), addrs.to_vec());
    }

    #[tokio::test]
    async fn send_hybrid_reports_a_refusal_over_offline() {
        let addrs = [sa("10.0.0.1:1"), sa("10.0.0.2:2")];
        let refused = || scripted(vec![Err("device not trusted"), Err("device offline")]).1;
        let expected = Err("device not trusted".to_owned());
        assert_eq!(
            send_hybrid(&addrs, SEND_LIMIT, refused(), NO_RELAY).await,
            expected
        );
        let (_, relay) = relay_script(vec![Err(RelayTry::Final("device offline"))]);
        assert_eq!(
            send_hybrid(&addrs, SEND_LIMIT, refused(), Some(relay)).await,
            expected
        );
    }

    #[tokio::test]
    async fn send_hybrid_is_offline_when_no_address_reaches_the_device() {
        let addrs = [sa("10.0.0.1:1"), sa("10.0.0.2:2")];
        let (_, send) = scripted(vec![Err("device offline"), Err("device offline")]);
        assert_eq!(
            send_hybrid(&addrs, SEND_LIMIT, send, NO_RELAY).await,
            Err("device offline".to_owned())
        );
    }

    #[tokio::test]
    async fn send_hybrid_stops_after_the_text_went_out() {
        let addrs = [sa("10.0.0.1:1"), sa("10.0.0.2:2")];
        let (tried, send) = scripted(vec![Err("no reply from device"), Ok(())]);
        assert_eq!(
            send_hybrid(&addrs, SEND_LIMIT, send, NO_RELAY).await,
            Err("no reply from device".to_owned())
        );
        assert_eq!(*tried.lock().unwrap(), vec![addrs[0]]);
    }

    #[tokio::test]
    async fn send_hybrid_stops_on_text_too_large() {
        let addrs = [sa("10.0.0.1:1"), sa("10.0.0.2:2")];
        let (tried, send) = scripted(vec![Err("text exceeds 64 KiB"), Ok(())]);
        assert_eq!(
            send_hybrid(&addrs, SEND_LIMIT, send, NO_RELAY).await,
            Err("text exceeds 64 KiB".to_owned())
        );
        assert_eq!(*tried.lock().unwrap(), vec![addrs[0]]);
    }

    #[tokio::test(start_paused = true)]
    async fn send_hybrid_gives_up_after_the_limit() {
        let addrs = [sa("10.0.0.1:1")];
        let started = tokio::time::Instant::now();
        let result = send_hybrid(
            &addrs,
            SEND_LIMIT,
            |_| std::future::pending::<Result<(), &'static str>>(),
            NO_RELAY,
        )
        .await;
        assert_eq!(result, Err("device offline".to_owned()));
        assert_eq!(started.elapsed(), Duration::from_secs(10));
    }

    #[test]
    fn last_good_remembers_and_forgets_per_device() {
        let good = LastGood::default();
        assert_eq!(good.get("a"), None);
        good.set("a", sa("10.0.0.1:1"));
        good.set("b", sa("10.0.0.2:2"));
        assert_eq!(good.get("a"), Some(sa("10.0.0.1:1")));
        good.forget("a");
        assert_eq!(good.get("a"), None);
        assert_eq!(good.get("b"), Some(sa("10.0.0.2:2")));
    }

    #[tokio::test]
    async fn send_hybrid_empty_is_offline() {
        let (_, send) = scripted(vec![]);
        assert_eq!(
            send_hybrid(&[], SEND_LIMIT, send, NO_RELAY).await,
            Err("device offline".to_owned())
        );
    }

    fn web_paired(peers: &Peers) -> Peer {
        let p = Peer {
            fingerprint: Identity::generate().fingerprint(),
            name: "browser".to_owned(),
            kind: crate::transport::Kind::Web,
            origin: crate::transport::Origin::Lan,
        };
        peers.add(p.clone()).unwrap();
        p
    }

    #[test]
    fn list_paired_reports_kind() {
        let peers = Peers::load(temp_peers()).unwrap();
        let app = paired(&peers);
        let web = web_paired(&peers);
        let json = serde_json::to_value(list_paired_from(&peers, |_| true)).unwrap();
        let kind_of = |fp: Fingerprint| {
            json.as_array()
                .unwrap()
                .iter()
                .find(|d| d["id"] == fp.device_id())
                .unwrap()["kind"]
                .clone()
        };
        assert_eq!(kind_of(app.fingerprint), "app");
        assert_eq!(kind_of(web.fingerprint), "web");
    }

    #[test]
    fn image_to_web_peer_is_refused() {
        let peers = Peers::load(temp_peers()).unwrap();
        let app = paired(&peers);
        let web = web_paired(&peers);
        assert_eq!(image_target(&peers, &app.fingerprint.device_id()), Ok(()));
        assert_eq!(
            image_target(&peers, &web.fingerprint.device_id()),
            Err("images are not sent to a web browser".to_owned())
        );
        assert_eq!(
            image_target(&peers, "xyz"),
            Err("invalid device id".to_owned())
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
            "pairing-qr",
            "pairing-web",
            "list-paired",
            "revoke-device",
            "send-text",
            "list-incoming",
            "history-enabled",
            "set-history",
            "history-days",
            "set-history-days",
            "clear-incoming",
            "remove-incoming",
            "favorite-incoming",
            "set-auto-sync",
            "sync-clipboard-now",
            "set-paused",
            "auto-sync-state",
            "device-name",
            "set-device-name",
            "send-image",
            "list-images",
            "image-preview",
            "copy-image",
            "remove-image",
            "send-rich",
            "copy-incoming",
            "send-file",
            "list-files",
            "save-file",
            "remove-file",
        ] {
            assert!(cap.contains(&format!("\"allow-{cmd}\"")), "{cmd}");
        }
        assert!(
            !cap.contains("core:"),
            "capability must not grant core plugins"
        );
    }

    fn build_permissions() -> std::collections::BTreeSet<String> {
        let build = include_str!("../build.rs");
        let list = build
            .split("commands(&[")
            .nth(1)
            .unwrap()
            .split("])")
            .next()
            .unwrap();
        list.split('"')
            .skip(1)
            .step_by(2)
            .map(|c| format!("allow-{}", c.replace('_', "-")))
            .collect()
    }

    fn capability_permissions(json: &str) -> std::collections::BTreeSet<String> {
        let v: serde_json::Value = serde_json::from_str(json).unwrap();
        v["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p.as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn capability_is_exactly_the_built_commands() {
        let cap = capability_permissions(include_str!("../capabilities/default.json"));
        assert_eq!(cap, build_permissions());
        assert!(cap.contains("allow-relay-config"));
        assert!(cap.contains("allow-set-relay"));
    }

    #[test]
    fn widened_capability_is_caught() {
        let json = include_str!("../capabilities/default.json").replacen(
            "\"allow-set-relay\"",
            "\"allow-set-relay\", \"allow-set-relay-extra\"",
            1,
        );
        assert_ne!(capability_permissions(&json), build_permissions());
    }

    use crate::picture::Picture;
    use crate::sync::IMAGE_CAP;

    fn pic() -> Picture {
        Picture::from_rgba(1, 1, &[1, 2, 3, 255]).unwrap()
    }

    #[test]
    fn read_image_from_maps_errors() {
        let mut cb = MemoryClipboard::default();
        assert_eq!(
            read_image_from(&mut cb),
            Err("clipboard has no image".to_owned())
        );
        cb.write_image(&pic()).unwrap();
        assert_eq!(read_image_from(&mut cb), Ok(pic()));
    }

    #[test]
    fn write_image_to_writes_stored_picture() {
        let images = Images::new(IMAGE_CAP);
        let charge = crate::budget::fresh(1).unwrap();
        images.push(Fingerprint([1; 32]), "PC".into(), pic(), charge);
        let mut cb = MemoryClipboard::default();
        assert_eq!(
            write_image_to(&mut cb, &images, 9),
            Err("item not found".to_owned())
        );
        assert_eq!(write_image_to(&mut cb, &images, 1), Ok(()));
        assert_eq!(cb.read_image(), Ok(pic()));
    }

    #[test]
    fn preview_is_a_data_url() {
        use base64::Engine;
        let images = Images::new(IMAGE_CAP);
        let charge = crate::budget::fresh(1).unwrap();
        images.push(Fingerprint([1; 32]), "PC".into(), pic(), charge);
        let url = preview_of(&images, 1).unwrap();
        let data = url.strip_prefix("data:image/png;base64,").unwrap();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data)
            .unwrap();
        assert_eq!(bytes, pic().bytes);
        assert_eq!(preview_of(&images, 2), Err("item not found".to_owned()));
    }

    #[test]
    fn web_peers_get_no_rich_text_or_files() {
        let peers = Peers::load(temp_peers()).unwrap();
        let app = paired(&peers);
        let web = web_paired(&peers);
        assert_eq!(rich_target(&peers, &app.fingerprint.device_id()), Ok(()));
        assert_eq!(
            rich_target(&peers, &web.fingerprint.device_id()),
            Err("formatted text is not sent to a web browser".to_owned())
        );
        assert_eq!(file_target(&peers, &app.fingerprint.device_id()), Ok(()));
        assert_eq!(
            file_target(&peers, &web.fingerprint.device_id()),
            Err("files are not sent to a web browser".to_owned())
        );
    }

    const SECOND: Duration = Duration::from_secs(1);

    fn copied(html: &str) -> MemoryClipboard {
        let mut cb = MemoryClipboard::default();
        cb.write_html(html, "plain").unwrap();
        cb
    }

    #[test]
    fn outgoing_falls_back_to_plain_text() {
        let plain = Ok(Outgoing::Plain("plain".into()));
        let mut cb = MemoryClipboard::default();
        cb.write_text("plain").unwrap();
        let never = |_: &str| panic!("converted without html");
        assert_eq!(outgoing_with(&mut cb, SECOND, never), plain);
        let mut cb = copied("<b>a</b>");
        assert_eq!(outgoing_with(&mut cb, SECOND, |_| None), plain);
        let (_open, wait) = std::sync::mpsc::channel::<()>();
        let slow = move |_: &str| {
            let _ = wait.recv();
            Some(vec![1])
        };
        let short = Duration::from_millis(50);
        assert_eq!(outgoing_with(&mut cb, short, slow), plain);
        let mut empty = MemoryClipboard::default();
        assert!(outgoing_with(&mut empty, SECOND, |_| None).is_err());
    }

    #[test]
    fn outgoing_carries_the_converted_html() {
        let mut cb = copied("<b>a</b>");
        let echo = |html: &str| Some(html.as_bytes().to_vec());
        let sent = outgoing_with(&mut cb, SECOND, echo);
        assert_eq!(sent, Ok(Outgoing::Rich(b"<b>a</b>".to_vec())));
    }

    #[cfg(windows)]
    #[test]
    fn clipboard_html_becomes_the_wire_form() {
        let mut cb = copied("<p><b>a</b></p>");
        let Ok(Outgoing::Rich(bytes)) = read_outgoing(&mut cb, CONVERT_LIMIT) else {
            panic!("not converted");
        };
        let doc = pastevia_rich::parse(&bytes).unwrap();
        assert_eq!(doc.html().as_deref(), Some("<p><b>a</b></p>"));
        let mut cb = copied(&"a".repeat(1024 * 1024 + 1));
        let plain = Ok(Outgoing::Plain("plain".into()));
        assert_eq!(read_outgoing(&mut cb, CONVERT_LIMIT), plain);
    }

    #[derive(Default)]
    struct TextOnly(String);

    impl Clipboard for TextOnly {
        fn read_text(&mut self) -> Result<String, ClipboardError> {
            Ok(self.0.clone())
        }

        fn write_text(&mut self, text: &str) -> Result<(), ClipboardError> {
            self.0 = text.to_owned();
            Ok(())
        }
    }

    #[test]
    fn sending_needs_html_support() {
        let none = |_: &str| None;
        assert_eq!(
            outgoing_with(&mut TextOnly("a".into()), SECOND, none),
            Err("device does not support formatted text".to_owned())
        );
    }

    fn inbox_with(text: &str) -> crate::sync::Inbox {
        let run = pastevia_rich::Run {
            text: text.to_owned(),
            b: true,
            ..Default::default()
        };
        let kind = pastevia_rich::Kind::P;
        let block = pastevia_rich::Block {
            kind,
            runs: vec![run],
        };
        let doc = pastevia_rich::parse(&pastevia_rich::encode(vec![block]).unwrap()).unwrap();
        let inbox = crate::sync::Inbox::new(5);
        inbox.push_doc("pc", "PC", &doc, crate::budget::fresh(1).unwrap());
        inbox.push("pc", "PC".into(), "plain".into());
        inbox
    }

    #[test]
    fn copy_writes_html_and_text() {
        let long = "a".repeat(100_000);
        let mut cb = MemoryClipboard::default();
        assert_eq!(copy_item(&mut cb, &inbox_with(&long), 1), Ok(()));
        assert_eq!(cb.read_html(), Ok(format!("<p><b>{long}</b></p>")));
        assert_eq!(cb.read_text(), Ok(long));
    }

    #[test]
    fn copy_without_html_support_writes_text() {
        let mut cb = TextOnly::default();
        assert_eq!(copy_item(&mut cb, &inbox_with("a"), 1), Ok(()));
        assert_eq!(cb.0, "a");
        let past_html_limit = "'".repeat(250_000);
        let mut cb = MemoryClipboard::default();
        assert_eq!(copy_item(&mut cb, &inbox_with(&past_html_limit), 1), Ok(()));
        assert_eq!(cb.read_text(), Ok(past_html_limit));
    }

    #[test]
    fn copy_of_a_plain_item_writes_text() {
        let mut cb = MemoryClipboard::default();
        assert_eq!(copy_item(&mut cb, &inbox_with("a"), 2), Ok(()));
        assert_eq!(cb.read_text(), Ok("plain".to_owned()));
        assert_eq!(cb.read_html(), Err(ClipboardError::Empty));
    }

    #[test]
    fn copy_of_a_missing_item_is_an_error() {
        let mut cb = MemoryClipboard::default();
        let missing = copy_item(&mut cb, &inbox_with("a"), 9);
        assert_eq!(missing, Err("item not found".to_owned()));
        assert_eq!(cb.read_text(), Err(ClipboardError::Empty));
    }

    struct CopiedAgain(MemoryClipboard);

    impl Clipboard for CopiedAgain {
        fn read_text(&mut self) -> Result<String, ClipboardError> {
            self.0.read_text()
        }
        fn write_text(&mut self, text: &str) -> Result<(), ClipboardError> {
            self.0.write_text(text)
        }
        fn read_html(&mut self) -> Result<String, ClipboardError> {
            let html = self.0.read_html();
            self.0.write_text("copied later")?;
            html
        }
    }

    #[test]
    fn fallback_sends_the_text_from_the_press() {
        let mut cb = CopiedAgain(copied("<b>a</b>"));
        let sent = outgoing_with(&mut cb, SECOND, |_| None);
        assert_eq!(sent, Ok(Outgoing::Plain("plain".into())));
    }

    fn folder() -> PathBuf {
        let d = std::env::temp_dir().join(format!("pastevia-file-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn with_files(files: Vec<PathBuf>) -> MemoryClipboard {
        let mut cb = MemoryClipboard::default();
        cb.files = files;
        cb
    }

    #[test]
    fn reads_one_file() {
        let d = folder();
        for content in ["hello", ""] {
            let path = d.join("รายงาน.txt");
            std::fs::write(&path, content).unwrap();
            let bytes = read_file_from(&mut with_files(vec![path])).unwrap();
            let file = crate::files::ReceivedFile::unpack(bytes).unwrap();
            assert_eq!(file.name, "รายงาน.txt");
            assert_eq!(file.content(), content.as_bytes());
        }
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn refuses_other_selections() {
        let d = folder();
        let path = d.join("a.txt");
        std::fs::write(&path, "hello").unwrap();
        let read = |files: Vec<PathBuf>| read_file_from(&mut with_files(files)).unwrap_err();
        assert_eq!(read(vec![]), "clipboard has no file");
        assert_eq!(
            read(vec![path.clone(), path.clone()]),
            "only one file can be sent"
        );
        assert_eq!(read(vec![d.clone()]), "only one file can be sent");
        assert_eq!(read(vec![d.join("missing")]), "file cannot be read");
        assert_eq!(
            read_file_from(&mut TextOnly(String::new())),
            Err("files not supported on this device".to_owned())
        );
        let packed = 1 + "a.txt".len() + "hello".len();
        let one = [path];
        assert_eq!(
            crate::files::read_one(&one, packed).map(|b| b.len()),
            Ok(packed)
        );
        assert_eq!(
            crate::files::read_one(&one, packed - 1),
            Err("file exceeds 25 MiB")
        );
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn only_a_clipboard_error_is_passed_on() {
        struct Busy;
        impl Clipboard for Busy {
            fn read_text(&mut self) -> Result<String, ClipboardError> {
                Err(ClipboardError::Empty)
            }
            fn write_text(&mut self, _: &str) -> Result<(), ClipboardError> {
                Ok(())
            }
            fn read_files(&mut self) -> Result<Vec<PathBuf>, ClipboardError> {
                Err(ClipboardError::Unavailable("occupied"))
            }
        }
        assert_eq!(
            read_file_from(&mut Busy),
            Err("clipboard unavailable: occupied".to_owned())
        );
    }

    #[cfg(windows)]
    fn held_file(name: &str) -> Arc<Images> {
        let images = Arc::new(Images::new(crate::sync::IMAGE_CAP));
        let budget = Arc::new(crate::budget::Budget::default());
        let from = Fingerprint([1; 32]);
        let charge = budget.charge_file(from, 1).unwrap();
        let packed = files::pack(name, b"hello");
        let file = files::ReceivedFile::unpack(packed).unwrap();
        images.push_file(from, "PC".into(), file, charge);
        images
    }

    #[cfg(windows)]
    #[test]
    fn save_writes_once_and_drops() {
        let (d, images) = (folder(), held_file("a.url"));
        let saved = save_with(&images, 1, |name| {
            assert_eq!(name, "a.url.txt");
            Some(d.join(name))
        });
        assert_eq!(saved, Ok(true));
        assert_eq!(std::fs::read(d.join("a.url.txt")).unwrap(), b"hello");
        assert!(images.files().is_empty());
        let again = save_with(&images, 1, |_| panic!("asked again"));
        assert_eq!(again, Err(crate::sync::NO_ITEM.to_owned()));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn suggested_name_has_no_environment_variable() {
        let images = held_file("%APPDATA%.txt");
        let ask = |name: &str| {
            assert_eq!(name, "_APPDATA_.txt");
            None
        };
        assert_eq!(save_with(&images, 1, ask), Ok(false));
        assert_eq!(images.files()[0].name, "%APPDATA%.txt");
    }

    #[tokio::test(start_paused = true)]
    async fn slow_content_send_does_not_claim_the_device_is_offline() {
        let addrs = [sa("10.0.0.1:1")];
        let slow = |_| std::future::pending();
        let sent = send_hybrid(&addrs, IMAGE_SEND_LIMIT, slow, NO_RELAY).await;
        assert_eq!(sent, Err("sending took too long".to_owned()));
    }

    #[cfg(windows)]
    #[test]
    fn cancelled_save_writes_nothing() {
        let images = held_file("a.txt");
        assert_eq!(save_with(&images, 1, |_| None), Ok(false));
        assert_eq!(images.files().len(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn failed_save_keeps_the_file() {
        let (d, images) = (folder(), held_file("a.txt"));
        let missing = |name: &str| Some(d.join("missing").join(name));
        assert_eq!(
            save_with(&images, 1, missing),
            Err(files::NOT_SAVED.to_owned())
        );
        assert_eq!(images.files().len(), 1);
        assert_eq!(save_with(&images, 1, |name| Some(d.join(name))), Ok(true));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn save_while_open_is_busy() {
        let images = held_file("a.txt");
        let first = save_with(&images, 1, |_| {
            let second = save_with(&images, 1, |_| panic!("two dialogs"));
            assert_eq!(second, Err(crate::sync::SAVE_BUSY.to_owned()));
            None
        });
        assert_eq!(first, Ok(false));
    }

    #[test]
    fn reset_makes_a_new_identity_and_drops_every_pin() {
        let path = temp_peers();
        let store = MemoryStore::default();
        let old = load_trust(&store, path.clone()).unwrap();
        paired(&old.peers);
        let inbox = Inbox::new(5);
        inbox.push("pc2", "PC-2".into(), "secret".into());
        reset_identity(&store, &old.peers, &inbox).unwrap();
        assert!(inbox.list().is_empty());
        let new = load_trust(&store, path).unwrap();
        assert_ne!(new.identity.fingerprint(), old.identity.fingerprint());
        assert!(new.peers.list().is_empty());
    }

    #[test]
    fn a_reset_that_cannot_save_reports_it() {
        let store = MemoryStore {
            fail_save: true,
            ..MemoryStore::default()
        };
        let peers = Peers::load(temp_peers()).unwrap();
        assert!(reset_identity(&store, &peers, &Inbox::new(5)).is_err());
    }

    #[test]
    fn the_update_page_stays_inside_this_repository() {
        assert_eq!(
            release_page("1.0.0-beta.2").unwrap(),
            "https://github.com/patkam/pastevia/releases/tag/v1.0.0-beta.2"
        );
        let long = format!("1.0.0-{}", "a".repeat(40));
        for bad in [
            "",
            "beta",
            "1.0.0/../../x",
            "1..0.0",
            "1.0.0?x",
            "1.0.0#x",
            "1.0.0 x",
            "1.0.0%2f",
            &long,
        ] {
            assert_eq!(release_page(bad), Err(NO_UPDATE_PAGE.to_owned()), "{bad}");
        }
    }
}
