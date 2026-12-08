use std::fmt;

pub trait Clipboard {
    fn read_text(&mut self) -> Result<String, ClipboardError>;
    fn write_text(&mut self, text: &str) -> Result<(), ClipboardError>;
}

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

#[cfg(desktop)]
fn map_error(err: arboard::Error) -> ClipboardError {
    match err {
        arboard::Error::ContentNotAvailable => ClipboardError::Empty,
        arboard::Error::ClipboardOccupied => ClipboardError::Unavailable("occupied"),
        arboard::Error::ClipboardNotSupported => ClipboardError::Unavailable("not supported"),
        arboard::Error::ConversionFailure => ClipboardError::Unavailable("conversion failure"),
        _ => ClipboardError::Unavailable("unknown"),
    }
}

pub fn clipboard_error(label: &str) -> ClipboardError {
    match label {
        "empty" => ClipboardError::Empty,
        "unavailable" => ClipboardError::Unavailable("unavailable"),
        "denied" => ClipboardError::Unavailable("denied"),
        _ => ClipboardError::Unavailable("unknown"),
    }
}

pub fn text_reply(reply: serde_json::Value) -> Result<String, ClipboardError> {
    #[derive(serde::Deserialize)]
    struct TextReply {
        text: Option<String>,
    }
    serde_json::from_value::<TextReply>(reply)
        .map_err(|_| ClipboardError::Unavailable("unknown"))?
        .text
        .ok_or(ClipboardError::Empty)
}

#[cfg(mobile)]
mod mobile;
#[cfg(mobile)]
pub use mobile::MobileClipboard;
#[cfg(desktop)]
mod system;
#[cfg(desktop)]
pub use system::SystemClipboard;

#[cfg(test)]
pub(crate) const SAMPLES: &[&str] = &[
    "สวัสดีครับ กำลังทดสอบ ที่นี่",
    "line 1\nline 2",
    "line 1\r\nline 2\r\n",
    "😀 emoji",
    "",
];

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
    fn maps_unsupported_and_conversion_errors() {
        assert_eq!(
            map_error(arboard::Error::ClipboardNotSupported),
            ClipboardError::Unavailable("not supported")
        );
        assert_eq!(
            map_error(arboard::Error::ConversionFailure),
            ClipboardError::Unavailable("conversion failure")
        );
    }

    #[test]
    fn parses_plugin_text_reply() {
        use serde_json::json;
        assert_eq!(text_reply(json!({})), Err(ClipboardError::Empty));
        assert_eq!(
            text_reply(json!({ "text": null })),
            Err(ClipboardError::Empty)
        );
        assert_eq!(
            text_reply(json!({ "text": "ก\r\n😀" })),
            Ok("ก\r\n😀".to_owned())
        );
        assert_eq!(
            text_reply(json!({ "text": 5 })),
            Err(ClipboardError::Unavailable("unknown"))
        );
    }

    #[test]
    fn maps_plugin_labels_to_fixed_errors() {
        assert_eq!(clipboard_error("empty"), ClipboardError::Empty);
        assert_eq!(
            clipboard_error("unavailable"),
            ClipboardError::Unavailable("unavailable")
        );
        let e = clipboard_error("anything secret-123");
        assert_eq!(e, ClipboardError::Unavailable("unknown"));
        assert!(!e.to_string().contains("secret-123"));
    }

    #[test]
    fn denied_label_maps_to_denied() {
        assert_eq!(
            clipboard_error("denied"),
            ClipboardError::Unavailable("denied")
        );
        assert_eq!(
            clipboard_error("denied").to_string(),
            "clipboard unavailable: denied"
        );
    }

    #[test]
    fn displays_fixed_messages() {
        assert_eq!(ClipboardError::Empty.to_string(), "clipboard has no text");
        assert_eq!(
            ClipboardError::Unavailable("occupied").to_string(),
            "clipboard unavailable: occupied"
        );
    }
}
