use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::picture::Picture;
use crate::protocol::Reason;

pub trait Clipboard {
    fn read_text(&mut self) -> Result<String, ClipboardError>;
    fn write_text(&mut self, text: &str) -> Result<(), ClipboardError>;

    fn read_image(&mut self) -> Result<Picture, ClipboardError> {
        Err(ClipboardError::NotSupported)
    }

    fn write_image(&mut self, _picture: &Picture) -> Result<(), ClipboardError> {
        Err(ClipboardError::NotSupported)
    }

    fn read_html(&mut self) -> Result<String, ClipboardError> {
        Err(ClipboardError::NotSupported)
    }

    fn read_files(&mut self) -> Result<Vec<std::path::PathBuf>, ClipboardError> {
        Err(ClipboardError::NotSupported)
    }

    fn write_html(&mut self, _html: &str, _text: &str) -> Result<(), ClipboardError> {
        Err(ClipboardError::NotSupported)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardError {
    Empty,
    Unavailable(&'static str),
    NoImage,
    NotSupported,
    BadImage(Reason),
}

impl fmt::Display for ClipboardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("clipboard has no text"),
            Self::Unavailable(reason) => write!(f, "clipboard unavailable: {reason}"),
            Self::NoImage => f.write_str("clipboard has no image"),
            Self::NotSupported => f.write_str("images not supported on this device"),
            Self::BadImage(Reason::TooLarge) => f.write_str("image exceeds 10 MiB"),
            Self::BadImage(_) => f.write_str("unsupported image"),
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

pub fn image_reply(reply: serde_json::Value) -> Result<Picture, ClipboardError> {
    #[derive(serde::Deserialize)]
    struct ImageReply {
        mime: Option<String>,
        data: Option<String>,
    }
    let r = serde_json::from_value::<ImageReply>(reply)
        .map_err(|_| ClipboardError::Unavailable("unknown"))?;
    let data = r.data.ok_or(ClipboardError::NoImage)?;
    let bytes = STANDARD
        .decode(data)
        .map_err(|_| ClipboardError::BadImage(Reason::Malformed))?;
    Picture::check(r.mime.as_deref().unwrap_or(""), bytes).map_err(ClipboardError::BadImage)
}

pub fn image_request(picture: &Picture) -> serde_json::Value {
    serde_json::json!({
        "mime": picture.mime.as_str(),
        "data": STANDARD.encode(&picture.bytes),
    })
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
    image: Option<Picture>,
    html: Option<String>,
    pub files: Vec<std::path::PathBuf>,
}

#[cfg(test)]
impl Clipboard for MemoryClipboard {
    fn read_files(&mut self) -> Result<Vec<std::path::PathBuf>, ClipboardError> {
        Ok(self.files.clone())
    }

    fn read_text(&mut self) -> Result<String, ClipboardError> {
        self.text.clone().ok_or(ClipboardError::Empty)
    }

    fn write_text(&mut self, text: &str) -> Result<(), ClipboardError> {
        self.text = Some(text.to_owned());
        self.html = None;
        Ok(())
    }

    fn read_html(&mut self) -> Result<String, ClipboardError> {
        self.html.clone().ok_or(ClipboardError::Empty)
    }

    fn write_html(&mut self, html: &str, text: &str) -> Result<(), ClipboardError> {
        self.write_text(text)?;
        self.html = Some(html.to_owned());
        Ok(())
    }

    fn read_image(&mut self) -> Result<Picture, ClipboardError> {
        self.image.clone().ok_or(ClipboardError::NoImage)
    }

    fn write_image(&mut self, picture: &Picture) -> Result<(), ClipboardError> {
        self.image = Some(picture.clone());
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
    fn memory_clipboard_round_trips_html() {
        let mut cb = MemoryClipboard::default();
        assert_eq!(cb.read_html(), Err(ClipboardError::Empty));
        cb.write_html("<b>a</b>", "a").unwrap();
        assert_eq!(cb.read_html().unwrap(), "<b>a</b>");
        assert_eq!(cb.read_text().unwrap(), "a");
        cb.write_text("b").unwrap();
        assert_eq!(cb.read_html(), Err(ClipboardError::Empty));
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

    use crate::picture::{Mime, Picture};
    use crate::protocol::Reason;
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;

    fn png() -> Picture {
        Picture::from_rgba(1, 1, &[9, 8, 7, 255]).unwrap()
    }

    #[test]
    fn memory_clipboard_image_round_trip() {
        let mut cb = MemoryClipboard::default();
        assert_eq!(cb.read_image(), Err(ClipboardError::NoImage));
        cb.write_image(&png()).unwrap();
        assert_eq!(cb.read_image().unwrap(), png());
    }

    struct TextOnly;

    impl Clipboard for TextOnly {
        fn read_text(&mut self) -> Result<String, ClipboardError> {
            Err(ClipboardError::Empty)
        }
        fn write_text(&mut self, _: &str) -> Result<(), ClipboardError> {
            Ok(())
        }
    }

    #[test]
    fn images_default_to_not_supported() {
        assert_eq!(TextOnly.read_image(), Err(ClipboardError::NotSupported));
        assert_eq!(
            TextOnly.write_image(&png()),
            Err(ClipboardError::NotSupported)
        );
        assert_eq!(TextOnly.read_text(), Err(ClipboardError::Empty));
        assert_eq!(TextOnly.write_text("x"), Ok(()));
    }

    #[test]
    fn image_reply_parses_and_checks() {
        use serde_json::json;
        let p = png();
        let ok = json!({ "mime": "image/png", "data": STANDARD.encode(&p.bytes) });
        assert_eq!(image_reply(ok), Ok(p.clone()));
        assert_eq!(
            image_reply(json!({ "data": null })),
            Err(ClipboardError::NoImage)
        );
        assert_eq!(image_reply(json!({})), Err(ClipboardError::NoImage));
        assert_eq!(
            image_reply(json!({ "mime": "image/png", "data": "@@" })),
            Err(ClipboardError::BadImage(Reason::Malformed))
        );
        let webp = json!({ "mime": "image/webp", "data": STANDARD.encode(&p.bytes) });
        assert_eq!(
            image_reply(webp),
            Err(ClipboardError::BadImage(Reason::UnsupportedMime))
        );
        assert_eq!(
            image_reply(json!({ "mime": 5, "data": "AA==" })),
            Err(ClipboardError::Unavailable("unknown"))
        );
    }

    #[test]
    fn image_request_encodes_mime_and_data() {
        let p = png();
        let v = image_request(&p);
        assert_eq!(v["mime"], Mime::Png.as_str());
        assert_eq!(v["data"], STANDARD.encode(&p.bytes));
    }

    #[test]
    fn image_errors_display_fixed_text() {
        assert_eq!(
            ClipboardError::NoImage.to_string(),
            "clipboard has no image"
        );
        assert_eq!(
            ClipboardError::NotSupported.to_string(),
            "images not supported on this device"
        );
        assert_eq!(
            ClipboardError::BadImage(Reason::TooLarge).to_string(),
            "image exceeds 10 MiB"
        );
        assert_eq!(
            ClipboardError::BadImage(Reason::Malformed).to_string(),
            "unsupported image"
        );
    }
}
