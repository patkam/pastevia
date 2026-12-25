use super::joins::JoinWatch;
use super::{DEFAULT_PORT, DeviceList, DiscoveryError, SERVICE_TYPE, instance_id};
use mdns_sd::{DaemonStatus, ServiceDaemon, ServiceEvent, ServiceInfo};
use std::collections::BTreeSet;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const CHECK_EVERY: Duration = Duration::from_secs(5);
const VERIFY_EVERY_CHECKS: u32 = 6;
const STATUS_TIMEOUT: Duration = Duration::from_secs(1);
const VERIFY_TIMEOUT: Duration = Duration::from_secs(10);

fn unavailable(_: mdns_sd::Error) -> DiscoveryError {
    DiscoveryError::Unavailable("mdns")
}

fn lock(list: &Mutex<DeviceList>) -> MutexGuard<'_, DeviceList> {
    list.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Session {
    daemon: ServiceDaemon,
    fullname: String,
    live: Arc<AtomicBool>,
}

impl Session {
    fn start(own_id: &str, list: &Arc<Mutex<DeviceList>>) -> Result<Self, DiscoveryError> {
        let daemon = ServiceDaemon::new().map_err(unavailable)?;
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
        let session = Self {
            daemon,
            fullname: info.get_fullname().to_owned(),
            live: Arc::new(AtomicBool::new(true)),
        };
        session.daemon.register(info).map_err(unavailable)?;
        let events = session.daemon.browse(SERVICE_TYPE).map_err(unavailable)?;

        let list = Arc::clone(list);
        let live = Arc::clone(&session.live);
        thread::spawn(move || {
            while let Ok(event) = events.recv() {
                let mut list = lock(&list);
                if !live.load(Ordering::Acquire) {
                    break;
                }
                match event {
                    ServiceEvent::ServiceResolved(r) => {
                        if let Some(id) = instance_id(&r.fullname) {
                            let ips = r.addresses.iter().map(|ip| ip.to_ip_addr());
                            list.resolved(id, ips, r.port);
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
        Ok(session)
    }

    fn failing_ipv4(&self) -> BTreeSet<IpAddr> {
        let status = self
            .daemon
            .status()
            .ok()
            .and_then(|s| s.recv_timeout(STATUS_TIMEOUT).ok());
        let Some(DaemonStatus::Running(state)) = status else {
            return BTreeSet::new();
        };
        state
            .enabled_intfs()
            .iter()
            .filter_map(|intf| intf.ipv4())
            .filter(|ipv4| ipv4.join_error().is_some())
            .flat_map(|ipv4| ipv4.addrs().iter().copied())
            .collect()
    }

    fn verify(&self, ids: Vec<String>) {
        for id in ids {
            let _ = self
                .daemon
                .verify(format!("{id}.{SERVICE_TYPE}"), VERIFY_TIMEOUT);
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
        if let Ok(done) = self.daemon.unregister(&self.fullname) {
            let _ = done.recv_timeout(Duration::from_secs(1));
        }
        let _ = self.daemon.stop_browse(SERVICE_TYPE);
        if let Ok(done) = self.daemon.shutdown() {
            let _ = done.recv_timeout(Duration::from_secs(1));
        }
    }
}

fn supervise(own_id: &str, list: &Arc<Mutex<DeviceList>>, first: Session, stopped: &Receiver<()>) {
    let mut session = Some(first);
    let mut joins = JoinWatch::default();
    let mut checks = 0;
    while let Err(RecvTimeoutError::Timeout) = stopped.recv_timeout(CHECK_EVERY) {
        if session
            .as_ref()
            .is_some_and(|s| joins.needs_restart(s.failing_ipv4()))
        {
            drop(session.take());
            lock(list).clear_mdns();
        }
        if session.is_none() {
            session = Session::start(own_id, list).ok();
        }
        checks = (checks + 1) % VERIFY_EVERY_CHECKS;
        if let (0, Some(session)) = (checks, &session) {
            let ids = lock(list).mdns_ids();
            session.verify(ids);
        }
    }
}

pub struct MdnsDiscovery {
    stop: Option<Sender<()>>,
    supervisor: Option<JoinHandle<()>>,
}

impl MdnsDiscovery {
    pub fn start(own_id: &str, list: Arc<Mutex<DeviceList>>) -> Result<Self, DiscoveryError> {
        let session = Session::start(own_id, &list)?;
        let own_id = own_id.to_owned();
        let (stop, stopped) = mpsc::channel::<()>();
        let supervisor = thread::spawn(move || supervise(&own_id, &list, session, &stopped));
        Ok(Self {
            stop: Some(stop),
            supervisor: Some(supervisor),
        })
    }
}

impl Drop for MdnsDiscovery {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(supervisor) = self.supervisor.take() {
            let _ = supervisor.join();
        }
    }
}

pub struct Discovery {
    pub list: Arc<Mutex<DeviceList>>,
    mdns: Mutex<Option<MdnsDiscovery>>,
}

impl Discovery {
    pub fn new(own_id: String) -> Self {
        let list = Arc::new(Mutex::new(DeviceList::new(own_id.clone())));
        #[cfg(not(target_os = "ios"))]
        let mdns = MdnsDiscovery::start(&own_id, Arc::clone(&list)).ok();
        #[cfg(target_os = "ios")]
        let mdns = None;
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
