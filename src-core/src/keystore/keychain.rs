use security_framework::passwords::{get_generic_password, set_generic_password};

use super::{SecretStore, StoreError};

pub const IDENTITY_SERVICE: &str = "pastevia";
pub const IDENTITY_ACCOUNT: &str = "device-identity";

const ITEM_NOT_FOUND: i32 = -25300;

pub struct KeychainStore {
    service: &'static str,
    account: &'static str,
}

impl KeychainStore {
    pub fn new(service: &'static str, account: &'static str) -> Self {
        Self { service, account }
    }

    #[cfg(test)]
    fn delete(&self) {
        let _ = security_framework::passwords::delete_generic_password(self.service, self.account);
    }
}

impl SecretStore for KeychainStore {
    fn load(&self) -> Result<Option<Vec<u8>>, StoreError> {
        match get_generic_password(self.service, self.account) {
            Ok(secret) => Ok(Some(secret)),
            Err(e) if e.code() == ITEM_NOT_FOUND => Ok(None),
            Err(_) => Err(StoreError::Io),
        }
    }

    fn save(&self, secret: &[u8]) -> Result<(), StoreError> {
        set_generic_password(self.service, self.account, secret).map_err(|_| StoreError::Io)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keystore::load_or_create;

    #[test]
    #[ignore = "touches the real macOS Keychain"]
    fn keychain_round_trip() {
        let store = KeychainStore::new("pastevia-test", IDENTITY_ACCOUNT);
        store.delete();
        assert_eq!(store.load(), Ok(None));
        let a = load_or_create(&store).unwrap();
        let b = load_or_create(&store).unwrap();
        assert_eq!(a.fingerprint(), b.fingerprint());
        store.delete();
        assert_eq!(store.load(), Ok(None));
    }
}
