use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use uuid::Uuid;

use crate::transport::Fingerprint;

pub const TOTAL_BYTES: u64 = 75 * 1024 * 1024;
pub const PEER_BYTES: u64 = TOTAL_BYTES / 3;
pub const RICH_CHARGE: u64 = 3 * 1024 * 1024;
pub const PEER_LINKS: usize = 2;
pub const TOTAL_LINKS: usize = 8;

#[derive(Clone, Copy, Default)]
struct Usage {
    bytes: u64,
    links: usize,
    file: bool,
}

type Peers = HashMap<[u8; 32], Usage>;

pub type Slot = Arc<Mutex<Option<(Vec<u8>, Charge)>>>;

type Arriving = HashMap<[u8; 32], (Uuid, Weak<Mutex<Option<(Vec<u8>, Charge)>>>)>;

#[derive(Default)]
pub struct Budget {
    peers: Mutex<Peers>,
    arriving: Mutex<Arriving>,
}

pub fn empty(slot: &Slot) -> Option<(Vec<u8>, Charge)> {
    slot.lock().unwrap_or_else(PoisonError::into_inner).take()
}

fn short(peers: &Peers, peer: Fingerprint, size: u64) -> u64 {
    let total: u64 = peers.values().map(|u| u.bytes).sum();
    let own = peers.get(&peer.0).map_or(0, |u| u.bytes);
    let over = |used: u64, cap| used.saturating_add(size).saturating_sub(cap);
    over(own, PEER_BYTES).max(over(total, TOTAL_BYTES))
}

impl Budget {
    fn peers(&self) -> MutexGuard<'_, Peers> {
        self.peers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn arriving(&self) -> MutexGuard<'_, Arriving> {
        self.arriving.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn drop_dead_transfer(&self, peer: Fingerprint, id: Uuid) {
        let found = self.arriving().get(&peer.0).cloned();
        if let Some((arriving, slot)) = found
            && arriving == id
            && let Some(slot) = slot.upgrade()
        {
            drop(empty(&slot));
        }
    }

    pub fn short(&self, peer: Fingerprint, size: u64) -> u64 {
        short(&self.peers(), peer, size)
    }

    pub fn has_file(&self, peer: Fingerprint) -> bool {
        self.peers().get(&peer.0).is_some_and(|u| u.file)
    }

    pub fn charge(self: &Arc<Self>, peer: Fingerprint, size: u64) -> Option<Charge> {
        self.take(peer, size, false)
    }

    pub fn charge_file(self: &Arc<Self>, peer: Fingerprint, size: u64) -> Option<Charge> {
        self.take(peer, size, true)
    }

    fn take(self: &Arc<Self>, peer: Fingerprint, size: u64, file: bool) -> Option<Charge> {
        let mut peers = self.peers();
        let has_file = peers.get(&peer.0).is_some_and(|u| u.file);
        if short(&peers, peer, size) > 0 || (file && has_file) {
            return None;
        }
        let usage = peers.entry(peer.0).or_default();
        usage.bytes += size;
        usage.file |= file;
        Some(Charge {
            budget: Arc::clone(self),
            peer,
            size,
            file,
        })
    }

    pub fn link(self: &Arc<Self>, peer: Fingerprint) -> Option<LinkSlot> {
        let mut peers = self.peers();
        let total: usize = peers.values().map(|u| u.links).sum();
        let own = peers.get(&peer.0).map_or(0, |u| u.links);
        if own >= PEER_LINKS || total >= TOTAL_LINKS {
            return None;
        }
        peers.entry(peer.0).or_default().links += 1;
        Some(LinkSlot {
            budget: Arc::clone(self),
            peer,
        })
    }

    fn release(&self, peer: Fingerprint, given: Usage) {
        let mut peers = self.peers();
        if let Some(u) = peers.get_mut(&peer.0) {
            u.bytes -= given.bytes;
            u.links -= given.links;
            u.file &= !given.file;
            if u.bytes == 0 && u.links == 0 && !u.file {
                peers.remove(&peer.0);
            }
        }
    }
}

pub struct Charge {
    budget: Arc<Budget>,
    peer: Fingerprint,
    size: u64,
    file: bool,
}

impl Charge {
    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn hold(self, id: Uuid, buf: Vec<u8>) -> Slot {
        let (budget, peer, file) = (Arc::clone(&self.budget), self.peer, self.file);
        let slot = Arc::new(Mutex::new(Some((buf, self))));
        if file {
            let entry = (id, Arc::downgrade(&slot));
            budget.arriving().insert(peer.0, entry);
        }
        slot
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        let given = Usage {
            bytes: self.size,
            links: 0,
            file: self.file,
        };
        self.budget.release(self.peer, given);
    }
}

pub struct LinkSlot {
    budget: Arc<Budget>,
    peer: Fingerprint,
}

impl Drop for LinkSlot {
    fn drop(&mut self) {
        let given = Usage {
            links: 1,
            ..Usage::default()
        };
        self.budget.release(self.peer, given);
    }
}

pub enum Space {
    Charged(Charge),
    Duplicate,
    Full,
    Unsupported,
}

impl From<Option<Charge>> for Space {
    fn from(charge: Option<Charge>) -> Self {
        charge.map_or(Self::Full, Self::Charged)
    }
}

#[cfg(test)]
pub(crate) fn space(_: Uuid, _: pastevia_proto::Mime, size: u64) -> Space {
    fresh(size).into()
}

#[cfg(test)]
pub(crate) fn fresh(size: u64) -> Option<Charge> {
    Arc::new(Budget::default()).charge(Fingerprint([0; 32]), size)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1024 * 1024;

    fn fp(n: u8) -> Fingerprint {
        Fingerprint([n; 32])
    }

    #[test]
    fn peer_share_caps_parallel_transfers() {
        let b = Arc::new(Budget::default());
        let _one = b.charge(fp(1), 10 * MIB).unwrap();
        let _two = b.charge(fp(1), 10 * MIB).unwrap();
        assert!(b.charge(fp(1), 10 * MIB).is_none());
        assert_eq!(b.short(fp(1), 10 * MIB), 5 * MIB);
        assert_eq!(b.short(fp(1), 5 * MIB), 0);
    }

    #[test]
    fn total_budget_caps_all_peers() {
        let b = Arc::new(Budget::default());
        let held: Vec<_> = (1..=3)
            .map(|n| b.charge(fp(n), PEER_BYTES).unwrap())
            .collect();
        assert!(b.charge(fp(4), 1).is_none());
        assert_eq!(b.short(fp(4), 1), 1);
        drop(held);
        assert!(b.charge(fp(4), 1).is_some());
    }

    #[test]
    fn dropped_charge_returns_to_peer_and_total() {
        let b = Arc::new(Budget::default());
        let c = b.charge(fp(1), PEER_BYTES).unwrap();
        assert_eq!(c.size(), PEER_BYTES);
        drop(c);
        assert!(b.charge(fp(1), PEER_BYTES).is_some());
    }

    #[test]
    fn huge_size_is_refused_without_overflow() {
        let b = Arc::new(Budget::default());
        let _one = b.charge(fp(1), 1).unwrap();
        assert!(b.charge(fp(1), u64::MAX).is_none());
    }

    #[test]
    fn third_link_from_one_peer_is_refused() {
        let b = Arc::new(Budget::default());
        let one = b.link(fp(1)).unwrap();
        let _two = b.link(fp(1)).unwrap();
        assert!(b.link(fp(1)).is_none());
        drop(one);
        assert!(b.link(fp(1)).is_some());
    }

    #[test]
    fn ninth_link_in_total_is_refused() {
        let b = Arc::new(Budget::default());
        let held: Vec<_> = (0..8).map(|n| b.link(fp(n / 2)).unwrap()).collect();
        assert!(b.link(fp(9)).is_none());
        drop(held);
        assert!(b.link(fp(9)).is_some());
    }

    #[test]
    fn released_peers_leave_no_entry() {
        let b = Arc::new(Budget::default());
        let (c, l) = (b.charge(fp(1), 5).unwrap(), b.link(fp(1)).unwrap());
        drop(c);
        assert_eq!(b.peers().len(), 1);
        drop(l);
        assert!(b.peers().is_empty());
        assert!(b.charge(fp(2), u64::MAX).is_none());
        assert!(b.peers().is_empty());
    }

    #[test]
    fn one_file_per_peer() {
        let b = Arc::new(Budget::default());
        let first = b.charge_file(fp(1), 1).unwrap();
        assert!(b.charge_file(fp(1), 1).is_none());
        let _image = b.charge(fp(1), 1).unwrap();
        assert!(b.charge_file(fp(2), 1).is_some());
        drop(first);
        assert!(b.charge_file(fp(1), PEER_BYTES).is_none());
        assert!(b.charge_file(fp(1), 1).is_some());
    }
}
