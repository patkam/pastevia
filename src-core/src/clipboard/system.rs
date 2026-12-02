//! The real OS clipboard. Kept in its own file so coverage can exclude it:
//! its only test overwrites the user's clipboard and is `#[ignore]`d.

use super::{Clipboard, ClipboardError, map_error};

/// The operating system clipboard, via arboard.
pub struct SystemClipboard {
    inner: arboard::Clipboard,
}

impl SystemClipboard {
    pub fn new() -> Result<Self, ClipboardError> {
        arboard::Clipboard::new()
            .map(|inner| Self { inner })
            .map_err(map_error)
    }

    /// Writes `text` marked so Windows does not upload it to Cloud Clipboard
    /// (it still shows in Win+V history). Used for texts received by sync.
    pub fn write_text_no_cloud(&mut self, text: &str) -> Result<(), ClipboardError> {
        #[cfg(windows)]
        {
            use arboard::SetExtWindows;
            self.inner
                .set()
                .exclude_from_cloud()
                .text(text)
                .map_err(map_error)
        }
        #[cfg(not(windows))]
        self.write_text(text)
    }
}

impl Clipboard for SystemClipboard {
    fn read_text(&mut self) -> Result<String, ClipboardError> {
        self.inner.get_text().map_err(map_error)
    }

    fn write_text(&mut self, text: &str) -> Result<(), ClipboardError> {
        self.inner.set_text(text).map_err(map_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::SAMPLES;

    #[test]
    #[ignore = "overwrites the real system clipboard; run with cargo test -- --ignored"]
    fn system_clipboard_round_trips_unicode_and_multiline() {
        let mut cb = SystemClipboard::new().unwrap();
        let saved = cb.read_text().ok();
        // Empty text is skipped: how Windows stores an empty CF_UNICODETEXT is outside FR-01.
        for s in SAMPLES.iter().filter(|s| !s.is_empty()) {
            cb.write_text(s).unwrap();
            assert_eq!(cb.read_text().unwrap(), *s);
        }
        if let Some(prev) = saved {
            let _ = cb.write_text(&prev);
        }
    }
}
