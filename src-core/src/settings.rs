use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::discovery::is_device_id;
use crate::history::HISTORY_DAYS;
use crate::i18n::Lang;
use crate::transport::{Peers, valid_name};

pub const NOT_SAVED: &str = "settings not saved";
pub const BAD_NAME: &str = "invalid device name";
pub const BAD_RELAY: &str = "invalid relay";

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Relay {
    pub addr: String,
    pub pin: String,
}

impl Relay {
    fn split(&self) -> Option<(&str, u16)> {
        let (host, port) = match self.addr.strip_prefix('[') {
            Some(rest) => {
                let (host, port) = rest.split_once("]:")?;
                host.parse::<std::net::Ipv6Addr>().ok()?;
                (host, port)
            }
            None => {
                let (host, port) = self.addr.rsplit_once(':')?;
                let ok = (1..=253).contains(&host.len())
                    && host
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
                ok.then_some((host, port))?
            }
        };
        let port = port.parse::<u16>().ok().filter(|p| *p != 0)?;
        Some((host, port))
    }

    fn is_valid(&self) -> bool {
        self.split().is_some()
            && self.pin.len() == 64
            && self
                .pin
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }

    pub fn host(&self) -> &str {
        self.split().map_or("", |(h, _)| h)
    }

    pub fn port(&self) -> u16 {
        self.split().map_or(0, |(_, p)| p)
    }

    pub fn pin_bytes(&self) -> [u8; 32] {
        let mut out = [0u8; 32];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&self.pin[i * 2..i * 2 + 2], 16).unwrap_or(0);
        }
        out
    }
}

pub fn relay_input(addr: &str, pin: &str) -> Result<Relay, String> {
    let relay = Relay {
        addr: addr.trim().to_owned(),
        pin: pin.trim().to_ascii_lowercase(),
    };
    if relay.is_valid() {
        Ok(relay)
    } else {
        Err(BAD_RELAY.to_owned())
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub name: Option<String>,
    pub auto_sync: bool,
    pub paused: Vec<String>,
    #[serde(default)]
    pub language: Option<Lang>,
    #[serde(default = "history_off_default")]
    pub history_off: bool,
    #[serde(default = "history_days_default")]
    pub history_days: u8,
    #[serde(default = "check_updates_default")]
    pub check_updates: bool,
    #[serde(default, deserialize_with = "lenient_relay")]
    pub relay: Option<Relay>,
    #[serde(default, deserialize_with = "lenient_manual")]
    pub manual: Vec<String>,
}

fn lenient_manual<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let value = <serde_json::Value as serde::Deserialize>::deserialize(d)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

fn lenient_relay<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Relay>, D::Error> {
    let value = <serde_json::Value as serde::Deserialize>::deserialize(d)?;
    Ok(serde_json::from_value::<Relay>(value)
        .ok()
        .filter(Relay::is_valid))
}

fn history_off_default() -> bool {
    true
}

fn history_days_default() -> u8 {
    7
}

fn check_updates_default() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            name: None,
            auto_sync: false,
            paused: Vec::new(),
            language: None,
            history_off: history_off_default(),
            history_days: history_days_default(),
            check_updates: check_updates_default(),
            relay: None,
            manual: Vec::new(),
        }
    }
}

impl Settings {
    fn is_valid(&self) -> bool {
        self.name.as_deref().is_none_or(valid_name) && self.paused.iter().all(|id| is_device_id(id))
    }
}

pub fn load(path: &Path) -> Settings {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Settings>(&b).ok())
        .filter(Settings::is_valid)
        .map(|mut s| {
            if !HISTORY_DAYS.contains(&s.history_days) {
                s.history_days = history_days_default();
            }
            s
        })
        .unwrap_or_default()
}

pub fn name_input(raw: &str) -> Result<Option<String>, String> {
    let name = raw.trim();
    if name.is_empty() {
        Ok(None)
    } else if valid_name(name) {
        Ok(Some(name.to_owned()))
    } else {
        Err(BAD_NAME.to_owned())
    }
}

pub fn paired_only(paused: Vec<String>, peers: &Peers) -> Vec<String> {
    let ids: Vec<String> = peers
        .list()
        .iter()
        .map(|p| p.fingerprint.device_id())
        .collect();
    paused.into_iter().filter(|id| ids.contains(id)).collect()
}

pub struct SettingsStore {
    path: Option<PathBuf>,
    live: Mutex<Settings>,
    save_failed: AtomicBool,
}

impl SettingsStore {
    pub fn new(path: Option<PathBuf>, s: Settings) -> Self {
        Self {
            path,
            live: Mutex::new(s),
            save_failed: AtomicBool::new(false),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Settings> {
        self.live.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn get(&self) -> Settings {
        self.lock().clone()
    }

    pub fn save_failed(&self) -> bool {
        self.save_failed.load(Ordering::Relaxed)
    }

    pub fn update(&self, f: impl FnOnce(&mut Settings)) -> Result<(), String> {
        let mut live = self.lock();
        let mut next = live.clone();
        f(&mut next);
        let saved = self.path.as_ref().is_some_and(|path| {
            let tmp = path.with_extension("json.tmp");
            let json = serde_json::to_vec(&next).expect("settings serialize");
            std::fs::write(&tmp, json)
                .and_then(|()| std::fs::rename(&tmp, path))
                .is_ok()
        });
        self.save_failed.store(!saved, Ordering::Relaxed);
        if !saved {
            return Err(NOT_SAVED.to_owned());
        }
        *live = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{Identity, Peer};

    const ID: &str = "0123456789abcdef0123456789abcdef";

    fn dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("pastevia-set-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn file_with(bytes: &[u8]) -> PathBuf {
        let p = dir().join("settings.json");
        std::fs::write(&p, bytes).unwrap();
        p
    }

    const PIN: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    #[test]
    fn relay_accepts_name_ipv4_and_bracketed_ipv6() {
        for addr in ["relay.example.com:47400", "192.0.2.1:1", "[::1]:65535"] {
            let r = relay_input(addr, PIN).unwrap();
            assert_eq!(r.addr, addr);
        }
        let r = relay_input("relay.example.com:47400", PIN).unwrap();
        assert_eq!((r.host(), r.port()), ("relay.example.com", 47400));
        let r = relay_input("[::1]:65535", PIN).unwrap();
        assert_eq!((r.host(), r.port()), ("::1", 65535));
    }

    #[test]
    fn relay_rejects_bad_addr() {
        let long = format!("{}:1", "a".repeat(254));
        for addr in [
            "",
            ":47400",
            "host",
            "host:0",
            "host:65536",
            "host:x",
            "ho st:1",
            "a/b:1",
            "::1:47400",
            "[nothost]:1",
            long.as_str(),
        ] {
            assert_eq!(relay_input(addr, PIN), Err(BAD_RELAY.to_owned()), "{addr}");
        }
    }

    #[test]
    fn relay_rejects_bad_pin() {
        for pin in [&PIN[..63], &format!("{PIN}0"), &format!("g{}", &PIN[1..])] {
            assert_eq!(relay_input("h:1", pin), Err(BAD_RELAY.to_owned()));
        }
    }

    #[test]
    fn pin_is_trimmed_and_lowercased() {
        let r = relay_input(" h:1 ", &format!("  {}\n", PIN.to_uppercase())).unwrap();
        assert_eq!(r.addr, "h:1");
        assert_eq!(r.pin, PIN);
        assert_eq!(r.pin_bytes()[..3], [0x00, 0x11, 0x22]);
        assert_eq!(r.pin_bytes()[31], 0xff);
    }

    #[test]
    fn old_settings_file_without_relay_loads() {
        let p = file_with(br#"{"name":"Desk","auto_sync":false,"paused":[]}"#);
        let s = load(&p);
        assert_eq!(s.relay, None);
        assert_eq!(s.name.as_deref(), Some("Desk"));
    }

    #[test]
    fn old_settings_file_without_manual_addresses_loads() {
        let p = file_with(br#"{"name":"Desk","auto_sync":true,"paused":[]}"#);
        let s = load(&p);
        assert!(s.manual.is_empty());
        assert!(s.auto_sync);
    }

    #[test]
    fn damaged_manual_addresses_are_dropped_keeping_the_rest() {
        for manual in [
            r#""10.0.0.9:47321""#,
            "7",
            "null",
            r#"["10.0.0.9:47321",7]"#,
        ] {
            let json =
                format!(r#"{{"name":"Desk","auto_sync":true,"paused":[],"manual":{manual}}}"#);
            let s = load(&file_with(json.as_bytes()));
            assert!(s.manual.is_empty(), "{manual}");
            assert_eq!(s.name.as_deref(), Some("Desk"), "{manual}");
            assert!(s.auto_sync, "{manual}");
        }
    }

    #[test]
    fn invalid_relay_in_file_is_dropped_keeping_the_rest() {
        let p = file_with(
            br#"{"name":"Desk","auto_sync":false,"paused":[],"relay":{"addr":"h:1","pin":"xyz"}}"#,
        );
        let s = load(&p);
        assert_eq!(s.relay, None);
        assert_eq!(s.name.as_deref(), Some("Desk"));
    }

    #[test]
    fn misshapen_relay_in_file_keeps_the_rest() {
        for relay in [
            r#"{"addr":"h:1","pin":"x","extra":1}"#,
            r#"{"addr":7,"pin":"x"}"#,
            r#""h:1""#,
        ] {
            let json =
                format!(r#"{{"name":"Desk","auto_sync":false,"paused":[],"relay":{relay}}}"#);
            let s = load(&file_with(json.as_bytes()));
            assert_eq!(s.relay, None, "{relay}");
            assert_eq!(s.name.as_deref(), Some("Desk"), "{relay}");
        }
    }

    #[test]
    fn valid_relay_round_trips_through_file() {
        let path = dir().join("settings.json");
        let store = SettingsStore::new(Some(path.clone()), Settings::default());
        let relay = relay_input("h:1", PIN).unwrap();
        store.update(|s| s.relay = Some(relay.clone())).unwrap();
        assert_eq!(load(&path).relay, Some(relay));
    }

    #[test]
    fn update_checks_are_on_until_turned_off() {
        let path = file_with(br#"{"name":null,"auto_sync":false,"paused":[]}"#);
        let store = SettingsStore::new(Some(path.clone()), load(&path));
        assert!(store.get().check_updates);
        store.update(|s| s.check_updates = false).unwrap();
        assert!(!load(&path).check_updates);
    }

    #[test]
    fn missing_file_is_default() {
        assert_eq!(load(&dir().join("settings.json")), Settings::default());
    }

    #[test]
    fn round_trip() {
        let path = dir().join("settings.json");
        let store = SettingsStore::new(Some(path.clone()), Settings::default());
        store
            .update(|s| {
                s.name = Some("PC-1".into());
                s.auto_sync = true;
                s.paused = vec![ID.into()];
                s.language = Some(Lang::En);
            })
            .unwrap();
        assert_eq!(load(&path), store.get());
        assert!(store.get().auto_sync);
    }

    #[test]
    fn file_without_language_keeps_its_values() {
        let p = file_with(br#"{"name":"PC-1","auto_sync":true,"paused":[]}"#);
        let s = load(&p);
        assert_eq!(s.name.as_deref(), Some("PC-1"));
        assert!(s.auto_sync);
        assert_eq!(s.language, None);
    }

    #[test]
    fn history_is_off_unless_turned_on() {
        assert!(load(&dir().join("settings.json")).history_off);
        assert!(Settings::default().history_off);
        let p = file_with(br#"{"name":null,"auto_sync":false,"paused":[]}"#);
        assert!(load(&p).history_off);
        let p = file_with(br#"{"name":null,"auto_sync":false,"paused":[],"history_off":false}"#);
        assert!(!load(&p).history_off);
        assert_eq!(load(&p).history_days, 7);
    }

    #[test]
    fn history_days_outside_the_list_read_as_seven() {
        let p = file_with(br#"{"name":null,"auto_sync":false,"paused":[],"history_days":30}"#);
        assert_eq!(load(&p).history_days, 30);
        let p = file_with(br#"{"name":"PC-1","auto_sync":false,"paused":[],"history_days":2}"#);
        assert_eq!(load(&p).history_days, 7);
        assert_eq!(load(&p).name.as_deref(), Some("PC-1"));
        assert_eq!(Settings::default().history_days, 7);
    }

    #[test]
    fn unknown_language_is_default() {
        let p = file_with(br#"{"name":null,"auto_sync":true,"paused":[],"language":"fr"}"#);
        assert_eq!(load(&p), Settings::default());
    }

    #[test]
    fn invalid_json_is_default() {
        assert_eq!(load(&file_with(b"{")), Settings::default());
    }

    #[test]
    fn unknown_field_is_default() {
        let p = file_with(br#"{"name":null,"auto_sync":true,"paused":[],"x":1}"#);
        assert_eq!(load(&p), Settings::default());
    }

    #[test]
    fn bad_paused_id_is_default() {
        let p = file_with(br#"{"name":null,"auto_sync":true,"paused":["xyz"]}"#);
        assert_eq!(load(&p), Settings::default());
    }

    #[test]
    fn bad_name_is_default() {
        let json = format!(
            r#"{{"name":"{}","auto_sync":true,"paused":[]}}"#,
            "ก".repeat(65)
        );
        assert_eq!(load(&file_with(json.as_bytes())), Settings::default());
    }

    #[test]
    fn name_input_rules() {
        assert_eq!(name_input("  "), Ok(None));
        assert_eq!(name_input(" PC-1 "), Ok(Some("PC-1".to_owned())));
        assert_eq!(name_input(&"ก".repeat(64)), Ok(Some("ก".repeat(64))));
        assert_eq!(name_input(&"ก".repeat(65)), Err(BAD_NAME.to_owned()));
        assert_eq!(BAD_NAME, "invalid device name");
    }

    #[test]
    fn failed_save_changes_nothing() {
        let path = dir().join("no").join("settings.json");
        let store = SettingsStore::new(Some(path), Settings::default());
        assert_eq!(
            store.update(|s| s.auto_sync = true),
            Err(NOT_SAVED.to_owned())
        );
        assert!(!store.get().auto_sync);
        assert_eq!(NOT_SAVED, "settings not saved");
    }

    #[test]
    fn save_failure_is_remembered_until_a_save_works() {
        let d = dir().join("later");
        let store = SettingsStore::new(Some(d.join("settings.json")), Settings::default());
        assert!(!store.save_failed());
        assert!(store.update(|s| s.auto_sync = false).is_err());
        assert!(store.save_failed());
        std::fs::create_dir_all(&d).unwrap();
        store.update(|s| s.auto_sync = false).unwrap();
        assert!(!store.save_failed());
    }

    #[test]
    fn no_path_cannot_save() {
        let store = SettingsStore::new(None, Settings::default());
        assert_eq!(
            store.update(|s| s.auto_sync = true),
            Err(NOT_SAVED.to_owned())
        );
    }

    #[test]
    fn paired_only_drops_unpaired() {
        let a = Identity::generate();
        let peers = Peers::load(dir().join("peers.json")).unwrap();
        peers
            .add(Peer {
                fingerprint: a.fingerprint(),
                name: "PC-A".into(),
                kind: crate::transport::Kind::App,
                origin: crate::transport::Origin::Lan,
            })
            .unwrap();
        let a_id = a.device_id();
        assert_eq!(
            paired_only(vec![a_id.clone(), "b".repeat(32)], &peers),
            vec![a_id]
        );
    }
}
