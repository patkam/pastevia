use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use pastevia_proto::relay::MAX_HELLO;
use pastevia_proto::tls::{Fingerprint, PinSet};

#[derive(Debug, Default)]
struct Lists {
    trusted: Vec<(Fingerprint, String)>,
    pending: Vec<(Fingerprint, String)>,
}

#[derive(Clone, Debug, Default)]
pub struct WebPins(Arc<Mutex<Lists>>);

impl WebPins {
    pub fn new(trusted: Vec<(Fingerprint, String)>) -> Self {
        Self(Arc::new(Mutex::new(Lists {
            trusted,
            pending: Vec::new(),
        })))
    }

    fn lists(&self) -> MutexGuard<'_, Lists> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn trusted(&self) -> Vec<(Fingerprint, String)> {
        self.lists().trusted.clone()
    }

    pub fn add_pending(&self, fp: Fingerprint, name: String) {
        let mut l = self.lists();
        l.pending.retain(|(f, _)| *f != fp);
        l.pending.push((fp, name));
    }

    pub fn promote(&self, fp: &Fingerprint) -> bool {
        let mut l = self.lists();
        let Some(at) = l.pending.iter().position(|(f, _)| f == fp) else {
            return false;
        };
        let entry = l.pending.remove(at);
        l.trusted.retain(|(f, _)| f != fp);
        l.trusted.push(entry);
        true
    }

    pub fn drop_pending(&self, fp: &Fingerprint) {
        self.lists().pending.retain(|(f, _)| f != fp);
    }

    pub(crate) fn name(&self, fp: &Fingerprint) -> Option<String> {
        let l = self.lists();
        l.trusted
            .iter()
            .find(|(f, _)| f == fp)
            .map(|(_, n)| n.clone())
    }

    pub(crate) fn ids(&self) -> Vec<[u8; 32]> {
        let l = self.lists();
        l.trusted.iter().take(MAX_HELLO).map(|(f, _)| f.0).collect()
    }
}

impl PinSet for WebPins {
    fn contains(&self, fp: &Fingerprint) -> bool {
        self.lists().trusted.iter().any(|(f, _)| f == fp)
    }
}
