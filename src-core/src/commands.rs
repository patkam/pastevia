//! Logic behind the Tauri commands, kept free of Tauri types so it is testable
//! without the OS clipboard or the network.

use crate::clipboard::Clipboard;
use crate::discovery::{Device, DeviceList, parse_manual};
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::{ClipboardError, MemoryClipboard, SAMPLES};
    use crate::discovery::DeviceList;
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

    #[test]
    fn capability_grants_only_app_commands() {
        let cap = include_str!("../capabilities/default.json");
        assert!(cap.contains("\"allow-read-clipboard\""));
        assert!(cap.contains("\"allow-write-clipboard\""));
        assert!(cap.contains("\"allow-list-devices\""));
        assert!(cap.contains("\"allow-add-device\""));
        assert!(
            !cap.contains("core:"),
            "capability must not grant core plugins"
        );
    }
}
