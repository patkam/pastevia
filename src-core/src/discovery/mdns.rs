//! mDNS adapter: announces this device and feeds the shared `DeviceList`.
//! Touches the real network, so it is excluded from the coverage gate and
//! tested by an ignored test.

use super::{DEFAULT_PORT, DeviceList, DiscoveryError, SERVICE_TYPE, instance_id, pick_addr};
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const VERIFY_EVERY: Duration = Duration::from_secs(30);
const VERIFY_TIMEOUT: Duration = Duration::from_secs(10);

pub struct MdnsDiscovery {
    daemon: ServiceDaemon,
    fullname: String,
    stop: Option<Sender<()>>,
    verify_thread: Option<JoinHandle<()>>,
}

fn unavailable(_: mdns_sd::Error) -> DiscoveryError {
    DiscoveryError::Unavailable("mdns")
}

impl MdnsDiscovery {
    pub fn start(own_id: &str, list: Arc<Mutex<DeviceList>>) -> Result<Self, DiscoveryError> {
        let daemon = ServiceDaemon::new().map_err(unavailable)?;
        // The host name is the random id, so the computer name is never announced.
        let info = ServiceInfo::new(
            SERVICE_TYPE,
            own_id,
            &format!("{own_id}.local."),
            "",
            DEFAULT_PORT,
            &[("v", "1")][..],
        )
        .map_err(unavailable)?
        .enable_addr_auto();
        let fullname = info.get_fullname().to_owned();
        daemon.register(info).map_err(unavailable)?;
        let events = daemon.browse(SERVICE_TYPE).map_err(unavailable)?;

        let events_list = Arc::clone(&list);
        thread::spawn(move || {
            while let Ok(event) = events.recv() {
                let mut list = events_list.lock().unwrap_or_else(PoisonError::into_inner);
                match event {
                    ServiceEvent::ServiceResolved(r) => {
                        let ips = r.addresses.iter().map(|ip| ip.to_ip_addr());
                        if let (Some(id), Some(addr)) =
                            (instance_id(&r.fullname), pick_addr(ips, r.port))
                        {
                            list.found(id, addr);
                        }
                    }
                    ServiceEvent::ServiceRemoved(_, fullname) => {
                        if let Some(id) = instance_id(&fullname) {
                            list.lost(id);
                        }
                    }
                    _ => {}
                }
            }
        });

        // A peer that vanishes without a goodbye is flushed by verify, which
        // sends ServiceRemoved when no answer comes within the timeout.
        let (stop, stopped) = mpsc::channel::<()>();
        let verify_daemon = daemon.clone();
        let verify_thread = thread::spawn(move || {
            while let Err(RecvTimeoutError::Timeout) = stopped.recv_timeout(VERIFY_EVERY) {
                let ids = list
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .mdns_ids();
                for id in ids {
                    let _ = verify_daemon.verify(format!("{id}.{SERVICE_TYPE}"), VERIFY_TIMEOUT);
                }
            }
        });

        Ok(Self {
            daemon,
            fullname,
            stop: Some(stop),
            verify_thread: Some(verify_thread),
        })
    }
}

impl Drop for MdnsDiscovery {
    fn drop(&mut self) {
        drop(self.stop.take());
        // Goodbye packet first, so peers drop this device at once.
        if let Ok(done) = self.daemon.unregister(&self.fullname) {
            let _ = done.recv_timeout(Duration::from_secs(1));
        }
        let _ = self.daemon.stop_browse(SERVICE_TYPE);
        if let Ok(done) = self.daemon.shutdown() {
            let _ = done.recv_timeout(Duration::from_secs(1));
        }
        // Only the verify thread is joined: it ends as soon as `stop` drops.
        // The event thread ends when the daemon drops its sender, which a
        // failed shutdown may never do, so joining it could hang app exit.
        if let Some(verify) = self.verify_thread.take() {
            let _ = verify.join();
        }
    }
}

/// App-wide discovery state. Tauri never drops managed state (it exits the
/// process), so the app calls `stop` on exit to send the goodbye.
pub struct Discovery {
    pub list: Arc<Mutex<DeviceList>>,
    mdns: Mutex<Option<MdnsDiscovery>>,
}

impl Discovery {
    /// Starts announcing; without a network the list holds manual entries only.
    pub fn new(own_id: String) -> Self {
        let list = Arc::new(Mutex::new(DeviceList::new(own_id.clone())));
        let mdns = MdnsDiscovery::start(&own_id, Arc::clone(&list)).ok();
        Self {
            list,
            mdns: Mutex::new(mdns),
        }
    }

    pub fn stop(&self) {
        drop(
            self.mdns
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn wait_for(list: &Arc<Mutex<DeviceList>>, id: &str, present: bool, secs: u64) -> bool {
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            let found = list.lock().unwrap().snapshot().iter().any(|d| d.id == id);
            if found == present {
                return true;
            }
            thread::sleep(Duration::from_millis(100));
        }
        false
    }

    #[test]
    #[ignore = "uses the real network"]
    fn sees_another_instance_and_its_goodbye() {
        let (a, b) = ("a".repeat(32), "b".repeat(32));
        let list_a = Arc::new(Mutex::new(DeviceList::new(a.clone())));
        let list_b = Arc::new(Mutex::new(DeviceList::new(b.clone())));
        let mdns_a = MdnsDiscovery::start(&a, Arc::clone(&list_a)).unwrap();
        let mdns_b = MdnsDiscovery::start(&b, Arc::clone(&list_b)).unwrap();
        assert!(wait_for(&list_a, &b, true, 10), "a never saw b");
        assert!(wait_for(&list_b, &a, true, 10), "b never saw a");
        let started = Instant::now();
        drop(mdns_b);
        assert!(wait_for(&list_a, &b, false, 10), "a never saw b leave");
        eprintln!("goodbye removal took {:?}", started.elapsed());
        drop(mdns_a);
    }

    #[test]
    #[ignore = "uses the real network"]
    fn stop_sends_goodbye_from_shared_state() {
        let (a, b) = ("c".repeat(32), "d".repeat(32));
        let disc_a = Discovery::new(a.clone());
        let disc_b = Discovery::new(b.clone());
        assert!(wait_for(&disc_a.list, &b, true, 10), "a never saw b");
        disc_b.stop();
        disc_b.stop();
        assert!(wait_for(&disc_a.list, &b, false, 10), "a never saw b leave");
        disc_a.stop();
    }
}
