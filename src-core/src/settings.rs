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
}

fn history_off_default() -> bool {
    true
}

fn history_days_default() -> u8 {
    7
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
            })
            .unwrap();
        let a_id = a.device_id();
        assert_eq!(
            paired_only(vec![a_id.clone(), "b".repeat(32)], &peers),
            vec![a_id]
        );
    }
}
