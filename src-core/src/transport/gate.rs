use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::time::timeout;
use uuid::Uuid;

use super::TransportError;

pub(crate) const PENDING: usize = 8;
pub(crate) const PENDING_PER_KEY: usize = 2;

type Entries<K> = Arc<Mutex<Vec<(K, Arc<Notify>)>>>;

pub(crate) struct Gate<K>(Entries<K>);

impl<K> Default for Gate<K> {
    fn default() -> Self {
        Self(Arc::default())
    }
}

fn lock<K>(entries: &Entries<K>) -> MutexGuard<'_, Vec<(K, Arc<Notify>)>> {
    entries.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<K: PartialEq> Gate<K> {
    #[cfg(test)]
    fn entries(&self) -> MutexGuard<'_, Vec<(K, Arc<Notify>)>> {
        lock(&self.0)
    }

    pub(crate) fn enter(&self, key: K) -> Option<Pass<K>> {
        let mut entries = lock(&self.0);
        if entries.iter().filter(|(k, _)| *k == key).count() >= PENDING_PER_KEY {
            return None;
        }
        if entries.len() >= PENDING {
            let at = Uuid::new_v4().as_u128() % entries.len() as u128;
            entries.swap_remove(at as usize).1.notify_one();
        }
        let evicted = Arc::new(Notify::new());
        entries.push((key, Arc::clone(&evicted)));
        Some(Pass {
            entries: Arc::clone(&self.0),
            evicted,
        })
    }
}

pub(crate) struct Pass<K> {
    entries: Entries<K>,
    evicted: Arc<Notify>,
}

impl<K> Pass<K> {
    pub(crate) async fn run<T>(
        self,
        limit: Duration,
        work: impl Future<Output = Result<T, TransportError>>,
    ) -> Result<T, TransportError> {
        tokio::select! {
            done = timeout(limit, work) => done.map_err(|_| TransportError::Timeout)?,
            () = self.evicted.notified() => Err(TransportError::Closed),
        }
    }
}

impl<K> Drop for Pass<K> {
    fn drop(&mut self) {
        lock(&self.entries).retain(|(_, e)| !Arc::ptr_eq(e, &self.evicted));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::{pending, ready};
    use tokio::task::JoinSet;

    const LIMIT: Duration = Duration::from_secs(2);

    type Ended = (usize, Result<(), TransportError>);

    async fn full() -> (Gate<usize>, JoinSet<Ended>) {
        let gate = Gate::default();
        let mut runs = JoinSet::new();
        for key in 0..PENDING {
            let pass = gate.enter(key).unwrap();
            runs.spawn(async move { (key, pass.run(LIMIT, pending()).await) });
        }
        tokio::task::yield_now().await;
        (gate, runs)
    }

    #[test]
    fn third_pending_from_one_key_is_refused() {
        let gate = Gate::default();
        let one = gate.enter(1).unwrap();
        let _two = gate.enter(1).unwrap();
        assert!(gate.enter(1).is_none());
        assert!(gate.enter(2).is_some());
        drop(one);
        assert!(gate.enter(1).is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn full_gate_evicts_one_and_admits_the_new() {
        let (gate, mut runs) = full().await;
        let start = tokio::time::Instant::now();
        let _new = gate.enter(99).unwrap();
        let mut ends = Vec::new();
        while let Some(r) = runs.join_next().await {
            ends.push((r.unwrap().1.unwrap_err(), start.elapsed()));
        }
        assert_eq!(ends[0], (TransportError::Closed, Duration::ZERO));
        assert_eq!(ends.len(), PENDING);
        assert!(
            ends[1..]
                .iter()
                .all(|e| *e == (TransportError::Timeout, LIMIT))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn eviction_is_not_always_the_oldest() {
        for _ in 0..200 {
            let (gate, mut runs) = full().await;
            let _new = gate.enter(99).unwrap();
            if runs.join_next().await.unwrap().unwrap().0 != 0 {
                return;
            }
        }
        panic!("only the oldest was ever evicted");
    }

    #[tokio::test(start_paused = true)]
    async fn run_ends_at_its_limit() {
        let gate = Gate::default();
        let start = tokio::time::Instant::now();
        let r = gate.enter(1).unwrap().run::<()>(LIMIT, pending()).await;
        assert_eq!((r, start.elapsed()), (Err(TransportError::Timeout), LIMIT));
    }

    #[tokio::test]
    async fn finished_run_leaves_no_entry() {
        let gate = Gate::default();
        let r = gate.enter(1).unwrap().run(LIMIT, ready(Ok(7))).await;
        assert_eq!(r, Ok(7));
        assert!(gate.entries().is_empty());
    }
}
