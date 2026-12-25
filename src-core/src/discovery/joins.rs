use std::collections::BTreeSet;
use std::net::IpAddr;

#[derive(Default)]
pub struct JoinWatch {
    last: BTreeSet<IpAddr>,
    tried: BTreeSet<IpAddr>,
}

impl JoinWatch {
    pub fn needs_restart(&mut self, failing: BTreeSet<IpAddr>) -> bool {
        self.tried.retain(|ip| failing.contains(ip));
        let stuck: Vec<IpAddr> = failing
            .intersection(&self.last)
            .filter(|ip| !self.tried.contains(ip))
            .copied()
            .collect();
        self.last = failing;
        self.tried.extend(&stuck);
        !stuck.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(ips: &[&str]) -> BTreeSet<IpAddr> {
        ips.iter().map(|s| s.parse().unwrap()).collect()
    }

    #[test]
    fn restarts_when_an_address_keeps_failing() {
        let mut watch = JoinWatch::default();
        assert!(!watch.needs_restart(set(&[])));
        assert!(!watch.needs_restart(set(&["192.168.1.105"])));
        assert!(watch.needs_restart(set(&["192.168.1.105"])));
        assert!(!watch.needs_restart(set(&[])));
    }

    #[test]
    fn a_failure_that_heals_by_itself_is_left_alone() {
        let mut watch = JoinWatch::default();
        assert!(!watch.needs_restart(set(&["192.168.1.105"])));
        assert!(!watch.needs_restart(set(&[])));
        assert!(!watch.needs_restart(set(&["192.168.1.105"])));
    }

    #[test]
    fn an_address_that_never_works_restarts_once() {
        let mut watch = JoinWatch::default();
        assert!(!watch.needs_restart(set(&["10.0.0.1"])));
        assert!(watch.needs_restart(set(&["10.0.0.1"])));
        assert!(!watch.needs_restart(set(&["10.0.0.1"])));
        assert!(!watch.needs_restart(set(&["10.0.0.1", "192.168.1.105"])));
        assert!(watch.needs_restart(set(&["10.0.0.1", "192.168.1.105"])));
        assert!(!watch.needs_restart(set(&["10.0.0.1"])));
    }

    #[test]
    fn the_same_address_can_fail_again_later() {
        let mut watch = JoinWatch::default();
        for _ in 0..2 {
            assert!(!watch.needs_restart(set(&["192.168.1.105"])));
            assert!(watch.needs_restart(set(&["192.168.1.105"])));
            assert!(!watch.needs_restart(set(&[])));
        }
    }
}
