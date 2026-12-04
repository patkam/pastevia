use std::collections::HashMap;

use secret_service::EncryptionType;
use secret_service::blocking::SecretService;

use super::{SecretStore, StoreError};

pub const IDENTITY_SERVICE: &str = "pastevia";
pub const IDENTITY_ACCOUNT: &str = "device-identity";

pub struct SecretServiceStore {
    service: &'static str,
    account: &'static str,
}

impl SecretServiceStore {
    pub fn new(service: &'static str, account: &'static str) -> Self {
        Self { service, account }
    }

    fn attributes(&self) -> HashMap<&str, &str> {
        HashMap::from([("service", self.service), ("account", self.account)])
    }

    #[cfg(test)]
    fn delete(&self) {
        if let Ok(ss) = SecretService::connect(EncryptionType::Dh)
            && let Ok(c) = ss.get_default_collection()
            && let Ok(items) = c.search_items(self.attributes())
        {
            for item in items {
                let _ = item.delete();
            }
        }
    }
}

impl SecretStore for SecretServiceStore {
    fn load(&self) -> Result<Option<Vec<u8>>, StoreError> {
        let ss = SecretService::connect(EncryptionType::Dh).map_err(|_| StoreError::Io)?;
        let collection = ss.get_default_collection().map_err(|_| StoreError::Io)?;
        collection.ensure_unlocked().map_err(|_| StoreError::Io)?;
        let items = collection
            .search_items(self.attributes())
            .map_err(|_| StoreError::Io)?;
        match items.first() {
            Some(item) => item.get_secret().map(Some).map_err(|_| StoreError::Io),
            None => Ok(None),
        }
    }

    fn save(&self, secret: &[u8]) -> Result<(), StoreError> {
        let ss = SecretService::connect(EncryptionType::Dh).map_err(|_| StoreError::Io)?;
        let collection = ss.get_default_collection().map_err(|_| StoreError::Io)?;
        collection.ensure_unlocked().map_err(|_| StoreError::Io)?;
        collection
            .create_item(
                "Pastevia device identity",
                self.attributes(),
                secret,
                true,
                "application/octet-stream",
            )
            .map(|_| ())
            .map_err(|_| StoreError::Io)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keystore::load_or_create;

    #[test]
    #[ignore = "touches the real Secret Service"]
    fn secret_service_round_trip() {
        let store = SecretServiceStore::new("pastevia-test", "round-trip");
        store.delete();
        assert_eq!(store.load(), Ok(None));
        let a = load_or_create(&store).unwrap();
        let b = load_or_create(&store).unwrap();
        assert_eq!(a.fingerprint(), b.fingerprint());
        store.delete();
        assert_eq!(store.load(), Ok(None));
    }
}
