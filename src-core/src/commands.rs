//! Clipboard logic behind the Tauri commands, generic over `Clipboard` so it
//! is testable without the OS clipboard.

use crate::clipboard::Clipboard;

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::{ClipboardError, MemoryClipboard, SAMPLES};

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
    fn capability_grants_only_the_clipboard_commands() {
        let cap = include_str!("../capabilities/default.json");
        assert!(cap.contains("\"allow-read-clipboard\""));
        assert!(cap.contains("\"allow-write-clipboard\""));
        assert!(
            !cap.contains("core:"),
            "capability must not grant core plugins"
        );
    }
}
