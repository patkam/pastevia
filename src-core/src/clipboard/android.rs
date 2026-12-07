use tauri::Wry;
use tauri::plugin::PluginHandle;
use tauri::plugin::mobile::PluginInvokeError;

use super::{Clipboard, ClipboardError, clipboard_error, text_reply};

pub struct AndroidClipboard(pub PluginHandle<Wry>);

fn rejected(err: PluginInvokeError) -> ClipboardError {
    match err {
        PluginInvokeError::InvokeRejected(r) => clipboard_error(r.message.as_deref().unwrap_or("")),
        _ => ClipboardError::Unavailable("unknown"),
    }
}

impl Clipboard for AndroidClipboard {
    fn read_text(&mut self) -> Result<String, ClipboardError> {
        text_reply(
            self.0
                .run_mobile_plugin::<serde_json::Value>("readText", ())
                .map_err(rejected)?,
        )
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
}
