//! `SecretStore` over the Windows Credential Manager: one generic
//! credential, readable only by this Windows user.

use std::ptr;

use windows_sys::Win32::Foundation::{ERROR_NOT_FOUND, GetLastError};
use windows_sys::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredFree, CredReadW, CredWriteW,
};

use super::{SecretStore, StoreError};

/// Credential target name for the device identity.
pub const IDENTITY_TARGET: &str = "pastevia/device-identity";

pub struct CredentialStore {
    target: Vec<u16>,
}

impl CredentialStore {
    pub fn new(target: &str) -> Self {
        Self {
            target: target.encode_utf16().chain([0]).collect(),
        }
    }

    #[cfg(test)]
    fn delete(&self) {
        use windows_sys::Win32::Security::Credentials::CredDeleteW;
        // SAFETY: `target` is a NUL-terminated UTF-16 string owned by self.
        unsafe { CredDeleteW(self.target.as_ptr(), CRED_TYPE_GENERIC, 0) };
    }
}

impl SecretStore for CredentialStore {
    fn load(&self) -> Result<Option<Vec<u8>>, StoreError> {
        let mut cred: *mut CREDENTIALW = ptr::null_mut();
        // SAFETY: `target` is NUL-terminated; on success `cred` points to a
        // buffer the OS allocated, which we free below.
        if unsafe { CredReadW(self.target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred) } == 0 {
            // SAFETY: plain thread-local read of the last error.
            return match unsafe { GetLastError() } {
                ERROR_NOT_FOUND => Ok(None),
                _ => Err(StoreError::Io),
            };
        }
        // SAFETY: CredReadW succeeded, so `cred` and its blob are valid for
        // `CredentialBlobSize` bytes until CredFree.
        let blob = unsafe {
            let c = &*cred;
            let blob = if c.CredentialBlob.is_null() {
                Vec::new()
            } else {
                std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec()
            };
            CredFree(cred.cast());
            blob
        };
        Ok(Some(blob))
    }

    fn save(&self, secret: &[u8]) -> Result<(), StoreError> {
        let mut target = self.target.clone();
        let cred = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: target.as_mut_ptr(),
            CredentialBlobSize: u32::try_from(secret.len()).map_err(|_| StoreError::Io)?,
            CredentialBlob: secret.as_ptr().cast_mut(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        // SAFETY: every pointer in `cred` outlives the call; CredWriteW
        // copies the blob and does not write through it.
        if unsafe { CredWriteW(&cred, 0) } == 0 {
            return Err(StoreError::Io);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keystore::load_or_create;

    #[test]
    #[ignore = "touches the real Windows Credential Manager"]
    fn credential_round_trip() {
        let store = CredentialStore::new("pastevia/test-identity");
        store.delete();
        assert_eq!(store.load(), Ok(None));
        let a = load_or_create(&store).unwrap();
        let b = load_or_create(&store).unwrap();
        assert_eq!(a.fingerprint(), b.fingerprint());
        store.delete();
        assert_eq!(store.load(), Ok(None));
    }
}
