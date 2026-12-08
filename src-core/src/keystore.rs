use std::fmt;

use crate::transport::Identity;

#[cfg(target_os = "android")]
pub mod android;
#[cfg(windows)]
pub mod credential;
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub mod keychain;
#[cfg(target_os = "linux")]
pub mod secret_service;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreError {
    Io,
    Corrupt,
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Io => "key store unavailable",
            Self::Corrupt => "stored identity is corrupt",
        })
    }
}

impl std::error::Error for StoreError {}

pub fn store_error(label: &str) -> StoreError {
    match label {
        "corrupt" => StoreError::Corrupt,
        _ => StoreError::Io,
    }
}

pub fn secret_reply(reply: serde_json::Value) -> Result<Option<Vec<u8>>, StoreError> {
    #[derive(serde::Deserialize)]
    struct SecretReply {
        secret: Option<Vec<u8>>,
    }
    serde_json::from_value::<SecretReply>(reply)
        .map(|r| r.secret)
        .map_err(|_| StoreError::Io)
}

pub trait SecretStore {
    fn load(&self) -> Result<Option<Vec<u8>>, StoreError>;
    fn save(&self, secret: &[u8]) -> Result<(), StoreError>;
}

pub fn load_or_create(store: &dyn SecretStore) -> Result<Identity, StoreError> {
    if let Some(bytes) = store.load()? {
        return Identity::from_bytes(&bytes);
    }
    let identity = Identity::generate();
    store.save(&identity.to_bytes())?;
    Ok(identity)
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct MemoryStore {
    pub(crate) blob: std::sync::Mutex<Option<Vec<u8>>>,
    pub(crate) fail_save: bool,
}

#[cfg(test)]
impl MemoryStore {
    pub(crate) fn holding(blob: Vec<u8>) -> Self {
        Self {
            blob: std::sync::Mutex::new(Some(blob)),
            fail_save: false,
        }
    }
}

#[cfg(test)]
impl SecretStore for MemoryStore {
    fn load(&self) -> Result<Option<Vec<u8>>, StoreError> {
        Ok(self.blob.lock().unwrap().clone())
    }

    fn save(&self, secret: &[u8]) -> Result<(), StoreError> {
        if self.fail_save {
            return Err(StoreError::Io);
        }
        *self.blob.lock().unwrap() = Some(secret.to_vec());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::Identity;

    #[test]
    fn creates_then_reloads_same_identity() {
        let store = MemoryStore::default();
        let a = load_or_create(&store).unwrap();
        let b = load_or_create(&store).unwrap();
        assert_eq!(a.fingerprint(), b.fingerprint());
        assert_eq!(store.load().unwrap(), Some(a.to_bytes()));
    }

    #[test]
    fn corrupt_bytes_are_refused() {
        let store = MemoryStore::holding(vec![0, 5, 1, 2]);
        assert_eq!(load_or_create(&store).err(), Some(StoreError::Corrupt));
        assert_eq!(store.load().unwrap(), Some(vec![0, 5, 1, 2]));
    }

    #[test]
    fn mismatched_key_is_refused() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (ab, bb) = (a.to_bytes(), b.to_bytes());
        let cert_len = usize::from(u16::from_be_bytes([ab[0], ab[1]]));
        let b_cert_len = usize::from(u16::from_be_bytes([bb[0], bb[1]]));
        let mut mixed = ab[..2 + cert_len].to_vec();
        mixed.extend_from_slice(&bb[2 + b_cert_len..]);
        assert_eq!(
            Identity::from_bytes(&mixed).err(),
            Some(StoreError::Corrupt)
        );
    }

    #[test]
    fn trailing_bytes_are_refused() {
        let mut bytes = Identity::generate().to_bytes();
        bytes.push(0);
        assert_eq!(
            Identity::from_bytes(&bytes).err(),
            Some(StoreError::Corrupt)
        );
    }

    #[test]
    fn save_failure_is_an_error() {
        let store = MemoryStore {
            fail_save: true,
            ..MemoryStore::default()
        };
        assert_eq!(load_or_create(&store).err(), Some(StoreError::Io));
        assert_eq!(store.load().unwrap(), None);
    }

    #[test]
    fn parses_plugin_secret_reply() {
        use serde_json::json;
        assert_eq!(secret_reply(json!({})), Ok(None));
        assert_eq!(secret_reply(json!({ "secret": null })), Ok(None));
        assert_eq!(
            secret_reply(json!({ "secret": [0, 255] })),
            Ok(Some(vec![0, 255]))
        );
        assert_eq!(
            secret_reply(json!({ "secret": [256] })),
            Err(StoreError::Io)
        );
        assert_eq!(secret_reply(json!({ "secret": [-1] })), Err(StoreError::Io));
        assert_eq!(
            secret_reply(json!({ "secret": "AA==" })),
            Err(StoreError::Io)
        );
    }

    #[test]
    fn maps_plugin_labels_to_store_errors() {
        assert_eq!(store_error("corrupt"), StoreError::Corrupt);
        assert_eq!(store_error("io"), StoreError::Io);
        assert_eq!(store_error("x"), StoreError::Io);
    }

    #[test]
    fn errors_have_fixed_labels() {
        assert_eq!(StoreError::Io.to_string(), "key store unavailable");
        assert_eq!(
            StoreError::Corrupt.to_string(),
            "stored identity is corrupt"
        );
    }
}
