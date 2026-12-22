use super::{Clipboard, ClipboardError, map_error};

pub struct SystemClipboard {
    inner: arboard::Clipboard,
}

impl SystemClipboard {
    pub fn new() -> Result<Self, ClipboardError> {
        arboard::Clipboard::new()
            .map(|inner| Self { inner })
            .map_err(map_error)
    }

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
        #[cfg(target_os = "macos")]
        {
            use objc2_app_kit::{
                NSPasteboard, NSPasteboardContentsOptions, NSPasteboardTypeString,
            };
            let pasteboard = NSPasteboard::generalPasteboard();
            pasteboard
                .prepareForNewContentsWithOptions(NSPasteboardContentsOptions::CurrentHostOnly);
            let text_type = unsafe { NSPasteboardTypeString };
            if pasteboard.setString_forType(&objc2_foundation::NSString::from_str(text), text_type)
            {
                Ok(())
            } else {
                Err(ClipboardError::Unavailable("clipboard write failed"))
            }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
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

    #[cfg(windows)]
    fn read_html(&mut self) -> Result<String, ClipboardError> {
        self.inner.get().html().map_err(|e| match map_error(e) {
            e @ ClipboardError::Unavailable("occupied") => e,
            _ => ClipboardError::Empty,
        })
    }

    #[cfg(windows)]
    fn write_html(&mut self, html: &str, text: &str) -> Result<(), ClipboardError> {
        use arboard::SetExtWindows;
        self.inner
            .set()
            .exclude_from_cloud()
            .html(html, Some(text))
            .map_err(map_error)
    }

    #[cfg(windows)]
    fn read_files(&mut self) -> Result<Vec<std::path::PathBuf>, ClipboardError> {
        self.inner.get().file_list().map_err(map_error)
    }

    #[cfg(windows)]
    fn read_image(&mut self) -> Result<crate::picture::Picture, ClipboardError> {
        let img = self.inner.get_image().map_err(|e| match map_error(e) {
            ClipboardError::Empty => ClipboardError::NoImage,
            other => other,
        })?;
        crate::picture::Picture::from_rgba(img.width as u32, img.height as u32, &img.bytes)
            .map_err(ClipboardError::BadImage)
    }

    #[cfg(windows)]
    fn write_image(&mut self, picture: &crate::picture::Picture) -> Result<(), ClipboardError> {
        use arboard::SetExtWindows;
        let (width, height, rgba) = picture.rgba().map_err(ClipboardError::BadImage)?;
        self.inner
            .set()
            .exclude_from_cloud()
            .image(arboard::ImageData {
                width: width as usize,
                height: height as usize,
                bytes: rgba.into(),
            })
            .map_err(map_error)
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
        for s in SAMPLES.iter().filter(|s| !s.is_empty()) {
            cb.write_text(s).unwrap();
            assert_eq!(cb.read_text().unwrap(), *s);
        }
        if let Some(prev) = saved {
            let _ = cb.write_text(&prev);
        }
    }

    #[test]
    #[ignore = "overwrites the real system clipboard; run with cargo test -- --ignored"]
    fn no_cloud_write_reads_back() {
        let mut cb = SystemClipboard::new().unwrap();
        let saved = cb.read_text().ok();
        cb.write_text_no_cloud("pv16-no-cloud ไทย").unwrap();
        assert_eq!(cb.read_text().unwrap(), "pv16-no-cloud ไทย");
        if let Some(prev) = saved {
            let _ = cb.write_text(&prev);
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "overwrites the real system clipboard; run with cargo test -- --ignored"]
    fn system_clipboard_html_round_trip() {
        let mut cb = SystemClipboard::new().unwrap();
        let saved = cb.read_text().ok();
        cb.write_html("<p><b>ไทย</b></p>", "ไทย").unwrap();
        assert!(cb.read_html().unwrap().contains("<p><b>ไทย</b></p>"));
        assert_eq!(cb.read_text().unwrap(), "ไทย");
        cb.write_text("plain").unwrap();
        assert_eq!(cb.read_html(), Err(ClipboardError::Empty));
        if let Some(prev) = saved {
            let _ = cb.write_text(&prev);
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "overwrites the real system clipboard; run with cargo test -- --ignored"]
    fn system_clipboard_image_round_trip() {
        let mut cb = SystemClipboard::new().unwrap();
        let saved = cb.read_text().ok();
        let px: Vec<u8> = (0..4 * 3 * 4).map(|i| i as u8 | 0x80).collect();
        let pic = crate::picture::Picture::from_rgba(4, 3, &px).unwrap();
        cb.write_image(&pic).unwrap();
        let back = cb.read_image().unwrap();
        assert_eq!((back.width, back.height), (4, 3));
        assert_eq!(back.rgba().unwrap().2, px);
        cb.write_text("pv25 text").unwrap();
        assert_eq!(cb.read_image(), Err(ClipboardError::NoImage));
        if let Some(prev) = saved {
            let _ = cb.write_text(&prev);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "overwrites the real system clipboard; run with cargo test -- --ignored"]
    fn received_text_outlives_writer() {
        let owner = SystemClipboard::new().unwrap();
        SystemClipboard::new()
            .unwrap()
            .write_text_no_cloud("pv17-owner")
            .unwrap();
        let wayland = std::env::var("WAYLAND_DISPLAY").is_ok_and(|v| !v.is_empty());
        let out = if wayland {
            std::process::Command::new("wl-paste").arg("-n").output()
        } else {
            std::process::Command::new("xclip")
                .args(["-o", "-selection", "clipboard"])
                .output()
        }
        .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "pv17-owner");
        drop(owner);
    }
}
