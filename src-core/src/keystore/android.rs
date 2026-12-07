use tauri::Wry;
use tauri::plugin::PluginHandle;
use tauri::plugin::mobile::PluginInvokeError;

use super::{SecretStore, StoreError, secret_reply, store_error};

pub struct AndroidStore(pub PluginHandle<Wry>);

fn rejected(err: PluginInvokeError) -> StoreError {
    match err {
        PluginInvokeError::InvokeRejected(r) => store_error(r.message.as_deref().unwrap_or("")),
        _ => StoreError::Io,
    }
}

impl SecretStore for AndroidStore {
    fn load(&self) -> Result<Option<Vec<u8>>, StoreError> {
        secret_reply(
            self.0
                .run_mobile_plugin::<serde_json::Value>("loadSecret", ())
                .map_err(rejected)?,
        )
    }

    fn save(&self, secret: &[u8]) -> Result<(), StoreError> {
        self.0
            .run_mobile_plugin::<serde_json::Value>(
                "saveSecret",
                serde_json::json!({ "secret": secret }),
            )
            .map(|_| ())
            .map_err(rejected)
    }
}
