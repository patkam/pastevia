//! Plain-text clipboard access behind a trait, so callers and tests do not
//! depend on a platform API.

use std::fmt;

pub trait Clipboard {
    fn read_text(&mut self) -> Result<String, ClipboardError>;
    fn write_text(&mut self, text: &str) -> Result<(), ClipboardError>;
}

/// Carries only fixed labels so clipboard content can never leak into
/// messages or logs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardError {
    Empty,
    Unavailable(&'static str),
}

impl fmt::Display for ClipboardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("clipboard has no text"),
            Self::Unavailable(reason) => write!(f, "clipboard unavailable: {reason}"),
        }
    }
}

impl std::error::Error for ClipboardError {}

// arboard's `Unknown` description is platform text we do not control, so drop it.
fn map_error(err: arboard::Error) -> ClipboardError {
    match err {
        arboard::Error::ContentNotAvailable => ClipboardError::Empty,
        arboard::Error::ClipboardOccupied => ClipboardError::Unavailable("occupied"),
        arboard::Error::ClipboardNotSupported => ClipboardError::Unavailable("not supported"),
        arboard::Error::ConversionFailure => ClipboardError::Unavailable("conversion failure"),
        _ => ClipboardError::Unavailable("unknown"),
    }
}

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
#[derive(Default)]
pub struct MemoryClipboard {
    text: Option<String>,
}

#[cfg(test)]
impl Clipboard for MemoryClipboard {
    fn read_text(&mut self) -> Result<String, ClipboardError> {
        self.text.clone().ok_or(ClipboardError::Empty)
    }

    fn write_text(&mut self, text: &str) -> Result<(), ClipboardError> {
        self.text = Some(text.to_owned());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLES: &[&str] = &[
        "สวัสดีครับ กำลังทดสอบ ที่นี่",
        "line 1\nline 2",
        "line 1\r\nline 2\r\n",
        "😀 emoji",
        "",
    ];

    #[test]
    fn memory_clipboard_round_trips_unicode_and_multiline() {
        let mut cb = MemoryClipboard::default();
        for s in SAMPLES {
            cb.write_text(s).unwrap();
            assert_eq!(cb.read_text().unwrap(), *s);
        }
    }

    #[test]
    fn memory_clipboard_empty_read_is_empty_error() {
        assert_eq!(
            MemoryClipboard::default().read_text(),
            Err(ClipboardError::Empty)
        );
    }

    #[test]
    fn maps_arboard_errors_without_leaking_description() {
        assert_eq!(
            map_error(arboard::Error::ContentNotAvailable),
            ClipboardError::Empty
        );
        assert_eq!(
            map_error(arboard::Error::ClipboardOccupied),
            ClipboardError::Unavailable("occupied")
        );
        let e = map_error(arboard::Error::Unknown {
            description: "secret-123".into(),
        });
        assert_eq!(e, ClipboardError::Unavailable("unknown"));
        assert!(!e.to_string().contains("secret-123"));
    }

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
