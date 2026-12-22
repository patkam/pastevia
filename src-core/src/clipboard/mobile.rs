use tauri::Wry;
use tauri::plugin::PluginHandle;
use tauri::plugin::mobile::PluginInvokeError;

use super::{Clipboard, ClipboardError, clipboard_error, text_reply};
#[cfg(target_os = "android")]
use super::{image_reply, image_request};
#[cfg(target_os = "android")]
use crate::picture::Picture;

pub struct MobileClipboard(pub PluginHandle<Wry>);

fn rejected(err: PluginInvokeError) -> ClipboardError {
    match err {
        PluginInvokeError::InvokeRejected(r) => clipboard_error(r.message.as_deref().unwrap_or("")),
        _ => ClipboardError::Unavailable("unknown"),
    }
}

#[cfg(target_os = "android")]
const READ_FOR_SYNC: &str = "readTextForSync";
#[cfg(target_os = "ios")]
const READ_FOR_SYNC: &str = "readText";

impl MobileClipboard {
    pub fn read_for_sync(&self) -> Result<String, ClipboardError> {
        self.read(READ_FOR_SYNC)
    }

    fn read(&self, command: &str) -> Result<String, ClipboardError> {
        text_reply(
            self.0
                .run_mobile_plugin::<serde_json::Value>(command, ())
                .map_err(rejected)?,
        )
    }
}

impl Clipboard for MobileClipboard {
    fn read_text(&mut self) -> Result<String, ClipboardError> {
        self.read("readText")
    }

    fn write_text(&mut self, text: &str) -> Result<(), ClipboardError> {
        self.0
            .run_mobile_plugin::<serde_json::Value>(
                "writeText",
                serde_json::json!({ "text": text }),
            )
            .map(|_| ())
            .map_err(rejected)
    }

    #[cfg(target_os = "android")]
    fn read_image(&mut self) -> Result<Picture, ClipboardError> {
        image_reply(
            self.0
                .run_mobile_plugin::<serde_json::Value>("readImage", ())
                .map_err(rejected)?,
        )
    }

    #[cfg(target_os = "android")]
    fn write_image(&mut self, picture: &Picture) -> Result<(), ClipboardError> {
        self.0
            .run_mobile_plugin::<serde_json::Value>("writeImage", image_request(picture))
            .map(|_| ())
            .map_err(rejected)
    }
}
