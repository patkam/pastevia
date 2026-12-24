use serde::{Deserialize, Serialize};

use crate::protocol::{Known, MAX_MEMBERS, Members};
use crate::transport::Fingerprint;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Member {
    pub fingerprint: Fingerprint,
    pub name: String,
    pub by: Option<Fingerprint>,
    pub gone: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tombstone {
    pub fingerprint: Fingerprint,
    pub by: Option<Fingerprint>,
    pub at: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub members: Vec<Member>,
    pub tombstones: Vec<Tombstone>,
    pub settled: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub added: Vec<(Fingerprint, String)>,
    pub buried: Vec<Fingerprint>,
    pub left: Option<Fingerprint>,
    pub expelled: bool,
}

fn entry(fingerprint: Fingerprint, name: &str, by: Option<Fingerprint>) -> Member {
    Member {
        fingerprint,
        name: super::clean_name(name),
        by,
        gone: false,
    }
}

impl Group {
    pub fn get(&self, fp: &Fingerprint) -> Option<&Member> {
        self.members.iter().find(|m| m.fingerprint == *fp)
    }

    pub fn has(&self, fp: &Fingerprint) -> bool {
        self.get(fp).is_some()
    }

    pub fn dead(&self, fp: &Fingerprint) -> bool {
        self.tombstones.iter().any(|t| t.fingerprint == *fp)
    }

    pub fn others(&self, own: &Fingerprint) -> Vec<Fingerprint> {
        self.members
            .iter()
            .map(|m| m.fingerprint)
            .filter(|fp| fp != own)
            .collect()
    }

    pub fn may_join(&self, own: &Fingerprint) -> bool {
        !self.dead(own) && (!self.settled || self.others(own).is_empty())
    }

    pub fn start(&mut self, own: Fingerprint, name: &str) {
        self.members = vec![entry(own, name, None)];
        self.settled = true;
    }

    pub fn join(&mut self, own: Fingerprint, name: &str, by: Fingerprint, by_name: &str) {
        self.members = vec![entry(own, name, Some(by)), entry(by, by_name, None)];
        self.settled = false;
    }

    pub fn admit(&mut self, own: Fingerprint, fp: Fingerprint, name: &str) {
        self.members.retain(|m| m.fingerprint != fp);
        self.members.push(entry(fp, name, Some(own)));
    }

    pub fn disband(&mut self) {
        self.members.clear();
        self.settled = false;
    }

    pub fn closure(&self, fp: &Fingerprint) -> Vec<Fingerprint> {
        let mut found = vec![*fp];
        let mut next = 0;
        while let Some(by) = found.get(next).copied() {
            for m in &self.members {
                if m.by == Some(by) && !found.contains(&m.fingerprint) {
                    found.push(m.fingerprint);
                }
            }
            next += 1;
        }
        found
    }

    fn bury(&mut self, fps: &[Fingerprint], by: Fingerprint, at: u64) {
        for fp in fps {
            if !self.dead(fp) {
                self.tombstones.push(Tombstone {
                    fingerprint: *fp,
                    by: Some(by),
                    at,
                });
            }
        }
        self.members.retain(|m| !fps.contains(&m.fingerprint));
    }

    pub fn revoke(&mut self, own: Fingerprint, fp: &Fingerprint, at: u64) -> Vec<Fingerprint> {
        let mut gone = self.closure(fp);
        let orphan = gone.contains(&own);
        gone.retain(|g| *g != own);
        self.bury(&gone, own, at);
        if orphan && let Some(me) = self.members.iter_mut().find(|m| m.fingerprint == own) {
            me.by = None;
            self.settled = true;
        }
        gone
    }

    pub fn outgoing(&self, own: &Fingerprint, to: &Fingerprint) -> Members {
        let mine = self
            .members
            .iter()
            .filter(|m| m.by == Some(*own))
            .map(|m| (m.fingerprint, m.name.clone()));
        let introduced = self.get(to).is_some_and(|m| m.by == Some(*own));
        let known = self.members.iter().filter(|_| introduced).map(|m| Known {
            fingerprint: m.fingerprint,
            name: m.name.clone(),
            by: m.by,
        });
        Members {
            approved: mine.collect(),
            known: known.collect(),
            left: Vec::new(),
            revoked: self.tombstones.iter().map(|t| t.fingerprint).collect(),
        }
    }

    pub fn apply(
        &mut self,
        own: Fingerprint,
        from: Fingerprint,
        msg: &Members,
        listed: &[Fingerprint],
        at: u64,
    ) -> Change {
        let mut change = Change::default();
        if !self.has(&own) || !self.has(&from) || self.dead(&from) || from == own {
            return change;
        }
        for fp in &msg.revoked {
            if !self.dead(fp) {
                let gone = self.closure(fp);
                self.bury(&gone, from, at);
                change.buried.extend(gone);
            }
        }
        if self.dead(&own) {
            self.disband();
            change.expelled = true;
            return change;
        }
        if !self.has(&from) {
            return change;
        }
        if msg.left == [from] {
            self.members.retain(|m| m.fingerprint != from);
            change.left = Some(from);
            return change;
        }
        if self.get(&own).is_some_and(|m| m.by == Some(from)) {
            for k in &msg.known {
                if k.fingerprint == from && !self.settled && k.by != Some(own) {
                    self.members
                        .iter_mut()
                        .filter(|m| m.fingerprint == from)
                        .for_each(|m| m.by = k.by);
                }
                if k.by != Some(own) {
                    self.learn(own, k.fingerprint, &k.name, k.by, listed, &mut change);
                }
            }
            self.settled = true;
        }
        for (fp, name) in &msg.approved {
            self.learn(own, *fp, name, Some(from), listed, &mut change);
        }
        change
    }

    fn learn(
        &mut self,
        own: Fingerprint,
        fp: Fingerprint,
        name: &str,
        by: Option<Fingerprint>,
        listed: &[Fingerprint],
        change: &mut Change,
    ) {
        let known = fp == own || self.has(&fp) || self.dead(&fp);
        let vouched = by.is_none_or(|by| !self.dead(&by));
        if known || !vouched || !listed.contains(&fp) || self.members.len() >= MAX_MEMBERS {
            return;
        }
        let member = entry(fp, name, by);
        change.added.push((fp, member.name.clone()));
        self.members.push(member);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Fingerprint = Fingerprint([1; 32]);
    const B: Fingerprint = Fingerprint([2; 32]);
    const C: Fingerprint = Fingerprint([3; 32]);
    const D: Fingerprint = Fingerprint([4; 32]);
    const X: Fingerprint = Fingerprint([9; 32]);
    const ALL: [Fingerprint; 5] = [A, B, C, D, X];

    fn group(members: &[(Fingerprint, Option<Fingerprint>)]) -> Group {
        Group {
            members: members
                .iter()
                .map(|(fp, by)| entry(*fp, "m", *by))
                .collect(),
            tombstones: Vec::new(),
            settled: true,
        }
    }

    fn approved(fps: &[Fingerprint]) -> Members {
        Members {
            approved: fps.iter().map(|fp| (*fp, "m".to_owned())).collect(),
            ..Members::default()
        }
    }

    fn revoked(fps: &[Fingerprint]) -> Members {
        Members {
            revoked: fps.to_vec(),
            ..Members::default()
        }
    }

    fn send(from: (&Group, Fingerprint), to: (&mut Group, Fingerprint)) -> Change {
        let msg = from.0.outgoing(&from.1, &to.1);
        to.0.apply(to.1, from.1, &msg, &ALL, 1)
    }

    #[test]
    fn a_new_device_learns_everyone_from_its_approver() {
        let mut a = group(&[(A, None)]);
        a.admit(A, B, "b");
        let mut b = Group::default();
        b.join(B, "b", A, "a");
        assert!(b.may_join(&B));
        send((&a, A), (&mut b, B));
        assert!(b.settled);
        b.admit(B, C, "c");
        let mut c = Group::default();
        c.join(C, "c", B, "b");
        send((&b, B), (&mut c, C));
        assert_eq!(send((&b, B), (&mut a, A)).added, vec![(C, "c".to_owned())]);
        for g in [&a, &b, &c] {
            assert_eq!(g.members.len(), 3);
            assert_eq!(g.get(&A).unwrap().by, None);
            assert_eq!(g.get(&B).unwrap().by, Some(A));
            assert_eq!(g.get(&C).unwrap().by, Some(B));
        }
        assert!(!c.may_join(&C));
    }

    #[test]
    fn only_a_member_is_heard() {
        let start = group(&[(A, None), (B, Some(A))]);
        for (own, from) in [(A, X), (A, A), (C, A)] {
            let mut g = start.clone();
            let mut msg = approved(&[C]);
            msg.revoked = vec![B];
            assert_eq!(g.apply(own, from, &msg, &ALL, 1), Change::default());
            assert_eq!(g, start);
        }
    }

    #[test]
    fn an_add_needs_the_server_to_list_it() {
        let mut g = group(&[(A, None), (B, Some(A))]);
        let got = g.apply(A, B, &approved(&[C, X]), &[A, B, C], 1);
        assert_eq!(got.added, vec![(C, "m".to_owned())]);
        assert!(!g.has(&X));
    }

    #[test]
    fn a_tombstone_beats_an_old_list() {
        let mut g = group(&[(A, None), (B, Some(A)), (C, Some(B))]);
        assert_eq!(g.revoke(A, &C, 5), vec![C]);
        assert_eq!(g.apply(A, B, &approved(&[C]), &ALL, 6).added, vec![]);
        assert!(!g.has(&C) && g.dead(&C));
        assert_eq!(g.tombstones[0].at, 5);
    }

    #[test]
    fn revoking_takes_everything_it_introduced() {
        let all = [
            (A, None),
            (B, Some(A)),
            (C, Some(B)),
            (D, Some(C)),
            (X, Some(A)),
        ];
        let mut a = group(&all);
        assert_eq!(a.revoke(A, &B, 1), vec![B, C, D]);
        assert_eq!(a.others(&A), vec![X]);
        let mut x = group(&all);
        let got = x.apply(X, A, &revoked(&[B]), &ALL, 2);
        assert_eq!(got.buried, vec![B, C, D]);
        assert_eq!(x.others(&X), vec![A]);
    }

    #[test]
    fn a_revocation_that_races_an_approval_still_wins() {
        let mut a = group(&[(A, None), (B, Some(A)), (X, Some(A))]);
        a.apply(A, X, &approved(&[C]), &ALL, 1);
        assert!(a.has(&C));
        a.apply(A, B, &revoked(&[X]), &ALL, 2);
        assert!(!a.has(&C) && a.dead(&C));
        let mut late = group(&[(A, None), (B, Some(A)), (X, Some(A))]);
        late.apply(A, B, &revoked(&[X]), &ALL, 1);
        assert_eq!(
            late.apply(A, X, &approved(&[C]), &ALL, 2),
            Change::default()
        );
    }

    #[test]
    fn a_revoked_device_puts_itself_out() {
        let mut b = group(&[(A, None), (B, Some(A)), (C, Some(A))]);
        let got = b.apply(B, C, &revoked(&[B]), &ALL, 1);
        assert!(got.expelled && b.members.is_empty() && b.dead(&B));
        assert!(!b.may_join(&B));
        let mut b = group(&[(A, None), (B, Some(A)), (C, None)]);
        assert!(b.apply(B, C, &revoked(&[A]), &ALL, 1).expelled);
    }

    #[test]
    fn revoking_the_device_that_approved_this_one_keeps_this_one() {
        let mut b = group(&[(A, None), (B, Some(A)), (C, Some(B))]);
        assert_eq!(b.revoke(B, &A, 1), vec![A, C]);
        assert_eq!(b.members.len(), 1);
        assert_eq!(b.get(&B).unwrap().by, None);
        assert!(!b.dead(&B) && b.may_join(&B));
    }

    #[test]
    fn a_device_can_only_leave_for_itself() {
        let start = group(&[(A, None), (B, Some(A)), (C, Some(A))]);
        for left in [vec![C], vec![B, C]] {
            let mut g = start.clone();
            let msg = Members {
                left,
                ..Members::default()
            };
            assert_eq!(g.apply(A, B, &msg, &ALL, 1), Change::default());
            assert_eq!(g, start);
        }
        let mut g = start.clone();
        let msg = Members {
            left: vec![B],
            ..approved(&[D])
        };
        assert_eq!(g.apply(A, B, &msg, &ALL, 1).left, Some(B));
        assert!(!g.has(&B) && !g.dead(&B) && !g.has(&D));
    }

    #[test]
    fn the_first_approver_is_never_rewritten() {
        let mut g = group(&[(A, None), (B, Some(A)), (C, Some(A))]);
        let msg = approved(&[C, A, B]);
        assert_eq!(g.apply(A, B, &msg, &ALL, 1), Change::default());
        assert_eq!(g.get(&C).unwrap().by, Some(A));
    }

    #[test]
    fn only_the_approver_can_pass_on_the_whole_list() {
        let known = |fp, by| Known {
            fingerprint: fp,
            name: "m".to_owned(),
            by,
        };
        let msg = Members {
            known: vec![known(X, None)],
            ..Members::default()
        };
        let mut g = group(&[(A, None), (B, Some(A)), (C, Some(A))]);
        assert_eq!(g.apply(B, C, &msg, &ALL, 1), Change::default());
        let msg = Members {
            known: vec![known(X, Some(B)), known(D, Some(C)), known(A, Some(X))],
            revoked: vec![C],
            ..Members::default()
        };
        let got = g.apply(B, A, &msg, &ALL, 1);
        assert_eq!((got.added, got.buried), (vec![], vec![C]));
        assert_eq!(g.get(&A).unwrap().by, None);
    }

    #[test]
    fn a_circle_of_approvals_ends() {
        let g = group(&[(A, Some(B)), (B, Some(A))]);
        assert_eq!(g.closure(&A), vec![A, B]);
    }
}
