pub mod client;
pub mod desk;
pub mod group;

use std::collections::{HashMap, HashSet};
use std::io::ErrorKind;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use tokio::time::{Instant, timeout};

use crate::protocol::Members;
use crate::settings::Relay;
use crate::transport::approval::Net;
use crate::transport::{Fingerprint, Kind, Origin, Peer, Peers};
use desk::{Desk, Step};
use group::{Change, Group};

use client::{
    ALREADY_IN, Client, Listed, LoginState, NO_ACCOUNT, NO_DEVICE, NO_LOGIN, OFFLINE, Overview,
    clean_name,
};

pub const UNAVAILABLE: &str = "account data unavailable";
pub const NOT_SAVED: &str = "account data not saved";
pub const BUSY: &str = "sign-in already running";
pub const NOT_IN: &str = "not signed in";
pub const NO_BROWSER: &str = "browser did not open";
pub const EXPIRED: &str = "sign-in expired";
pub const FAILED: &str = "sign-in failed";
pub const REMOVED: &str = "device removed from account";
pub const REVOKED: &str = "device revoked from account";
pub const NOT_LISTED: &str = "device not in account list";
pub const NOT_MEMBER: &str = "device not approved yet";
pub const MEMBER: &str = "device already approved";
pub const NOT_PAIRED: &str = "device not paired";

const RESEND: u32 = 10;
const SEND_WAIT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    signed_in: bool,
    relay: Option<Relay>,
    #[serde(default)]
    group: Group,
}

#[derive(Clone, Copy)]
pub struct Timing {
    pub poll: Duration,
    pub login: Duration,
    pub refresh: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            poll: Duration::from_secs(2),
            login: Duration::from_secs(300),
            refresh: Duration::from_secs(60),
        }
    }
}

pub type Sending = Pin<Box<dyn Future<Output = bool> + Send>>;

pub struct Hooks {
    pub open: Box<dyn Fn(&str) -> bool + Send + Sync>,
    pub name: Box<dyn Fn() -> String + Send + Sync>,
    pub relay: Box<dyn Fn(Option<Relay>) + Send + Sync>,
    pub send: Box<dyn Fn(Fingerprint, Members) -> Sending + Send + Sync>,
    pub trust: Box<dyn Fn() + Send + Sync>,
}

#[derive(Clone, PartialEq, Eq)]
enum Phase {
    Out,
    Starting,
    Waiting { id: String, until: Instant },
    In,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Off,
    SignedOut,
    Waiting,
    SignedIn,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[allow(clippy::struct_excessive_bools)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub own: bool,
    pub paired: bool,
    pub member: bool,
    pub listed: bool,
    pub addable: bool,
    pub by: Option<String>,
    pub drops: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)]
pub struct Status {
    pub state: State,
    pub devices: Vec<Row>,
    pub joined: bool,
    pub can_join: bool,
    pub revoked: bool,
    pub approval: Step,
    pub offline: bool,
    pub relay: bool,
    pub error: Option<String>,
}

struct Live {
    saved: Saved,
    phase: Phase,
    devices: Vec<Listed>,
    offline: bool,
    error: Option<String>,
    epoch: u64,
    fresh: bool,
    told: HashMap<Fingerprint, Members>,
    heard: HashSet<Fingerprint>,
    turns: u32,
}

pub struct Account {
    client: Client,
    own: Fingerprint,
    peers: Peers,
    path: PathBuf,
    broken: bool,
    live: Mutex<Live>,
    wake: Notify,
    hooks: Hooks,
    timing: Timing,
    net: Net,
    desk: Desk,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn load(path: &PathBuf) -> Option<Saved> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).ok(),
        Err(e) if e.kind() == ErrorKind::NotFound => Some(Saved::default()),
        Err(_) => None,
    }
}

pub fn off() -> Status {
    Status {
        state: State::Off,
        devices: Vec::new(),
        joined: false,
        can_join: false,
        revoked: false,
        approval: Step::Idle,
        offline: false,
        relay: false,
        error: None,
    }
}

fn refusal(reason: &str) -> String {
    match reason {
        "denied" | "google" | "full" | "bound" | "storage" => format!("sign-in failed: {reason}"),
        _ => FAILED.to_owned(),
    }
}

#[derive(Default)]
struct Todo {
    name: Option<String>,
    expel: Vec<Fingerprint>,
}

impl Account {
    pub fn new(
        client: Client,
        net: Net,
        peers: Peers,
        path: PathBuf,
        hooks: Hooks,
        timing: Timing,
    ) -> Self {
        let saved = load(&path);
        let broken = saved.is_none();
        let saved = saved.unwrap_or_default();
        (hooks.relay)(saved.relay.clone());
        Self {
            client,
            own: net.identity.fingerprint(),
            net,
            desk: Desk::default(),
            peers,
            path,
            broken,
            live: Mutex::new(Live {
                phase: if saved.signed_in {
                    Phase::In
                } else {
                    Phase::Out
                },
                saved,
                devices: Vec::new(),
                offline: false,
                error: broken.then(|| UNAVAILABLE.to_owned()),
                epoch: 0,
                fresh: false,
                told: HashMap::new(),
                heard: HashSet::new(),
                turns: 0,
            }),
            wake: Notify::new(),
            hooks,
            timing,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Live> {
        self.live.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn save(&self, live: &mut Live, next: Saved) -> Result<(), String> {
        if live.saved == next {
            return Ok(());
        }
        let tmp = self.path.with_extension("json.tmp");
        let json = serde_json::to_vec(&next).expect("account serializes");
        std::fs::write(&tmp, json)
            .and_then(|()| std::fs::rename(&tmp, &self.path))
            .map_err(|_| NOT_SAVED)?;
        let relay = (live.saved.relay != next.relay).then(|| next.relay.clone());
        live.saved = next;
        if let Some(relay) = relay {
            (self.hooks.relay)(relay);
        }
        Ok(())
    }

    fn enter(&self) -> Result<(), String> {
        let mut live = self.lock();
        let next = Saved {
            signed_in: true,
            ..live.saved.clone()
        };
        let saved = self.save(&mut live, next);
        live.phase = if saved.is_ok() { Phase::In } else { Phase::Out };
        live.error = saved.clone().err();
        live.devices.clear();
        live.epoch += 1;
        live.fresh = true;
        drop(live);
        self.wake.notify_one();
        saved
    }

    fn leave(&self, live: &mut Live, error: Option<&str>) -> Result<(), String> {
        let next = Saved {
            signed_in: false,
            relay: None,
            group: live.saved.group.clone(),
        };
        self.save(live, next)?;
        live.phase = Phase::Out;
        live.devices.clear();
        live.offline = false;
        live.error = error.map(str::to_owned);
        live.epoch += 1;
        Ok(())
    }

    fn fail(&self, error: String) {
        let mut live = self.lock();
        live.phase = Phase::Out;
        live.error = Some(error);
    }

    fn starting(&self, epoch: u64) -> bool {
        let live = self.lock();
        live.phase == Phase::Starting && live.epoch == epoch
    }

    pub fn status(&self) -> Status {
        let live = self.lock();
        let state = match live.phase {
            Phase::Out => State::SignedOut,
            Phase::Starting | Phase::Waiting { .. } => State::Waiting,
            Phase::In => State::SignedIn,
        };
        let group = &live.saved.group;
        let revoked = group.dead(&self.own);
        Status {
            state,
            devices: if state == State::SignedIn {
                self.rows(&live)
            } else {
                Vec::new()
            },
            joined: group.has(&self.own),
            can_join: state == State::SignedIn && group.may_join(&self.own),
            revoked,
            approval: self.desk.step(),
            offline: live.offline,
            relay: live.saved.relay.is_some(),
            error: live.error.clone(),
        }
    }

    fn rows(&self, live: &Live) -> Vec<Row> {
        let group = &live.saved.group;
        let mut all = live.devices.clone();
        for m in &group.members {
            if !all.iter().any(|d| d.fingerprint == m.fingerprint) {
                all.push(Listed {
                    fingerprint: m.fingerprint,
                    name: m.name.clone(),
                });
            }
        }
        let name_of = |fp: &Fingerprint| {
            all.iter()
                .find(|d| d.fingerprint == *fp)
                .map(|d| d.name.clone())
        };
        let trusted = group.has(&self.own) && group.settled;
        all.iter()
            .map(|d| {
                let fp = &d.fingerprint;
                let member = group.get(fp);
                let own = *fp == self.own;
                Row {
                    id: fp.device_id(),
                    name: d.name.clone(),
                    own,
                    paired: self.peers.contains(fp),
                    member: member.is_some(),
                    listed: live.devices.iter().any(|l| l.fingerprint == *fp),
                    addable: trusted && !own && self.addable(live, fp),
                    by: member.and_then(|m| m.by).as_ref().and_then(name_of),
                    drops: if member.is_some() && !own {
                        let gone = group.closure(fp);
                        gone.iter().skip(1).filter_map(name_of).collect()
                    } else {
                        Vec::new()
                    },
                }
            })
            .collect()
    }

    fn addable(&self, live: &Live, fp: &Fingerprint) -> bool {
        let group = &live.saved.group;
        live.devices.iter().any(|l| l.fingerprint == *fp)
            && !group.dead(fp)
            && group.get(fp).is_none_or(|m| m.gone)
    }

    fn listed(&self, live: &Live, id: &str) -> Result<Listed, String> {
        self.rows_known(live)
            .into_iter()
            .find(|d| d.fingerprint.device_id() == id && d.fingerprint != self.own)
            .ok_or_else(|| NOT_LISTED.to_owned())
    }

    fn rows_known(&self, live: &Live) -> Vec<Listed> {
        let members = live.saved.group.members.iter().map(|m| Listed {
            fingerprint: m.fingerprint,
            name: m.name.clone(),
        });
        live.devices.iter().cloned().chain(members).collect()
    }

    fn lan_paired(&self, fp: &Fingerprint) -> bool {
        self.peers
            .list()
            .iter()
            .any(|p| p.fingerprint == *fp && p.origin == Origin::Lan)
    }

    pub fn is_member(&self, id: &str) -> bool {
        let live = self.lock();
        let group = &live.saved.group;
        group
            .others(&self.own)
            .iter()
            .any(|fp| fp.device_id() == id)
    }

    fn change<T>(&self, live: &mut Live, f: impl FnOnce(&mut Group) -> T) -> Result<T, String> {
        let mut next = live.saved.clone();
        let out = f(&mut next.group);
        self.save(live, next)?;
        Ok(out)
    }

    fn pin(&self, fp: Fingerprint, name: &str) -> Result<(), String> {
        if self.peers.contains(&fp) {
            return Ok(());
        }
        self.peers
            .add(Peer {
                fingerprint: fp,
                name: name.to_owned(),
                kind: Kind::App,
                origin: Origin::Account,
            })
            .map_err(|_| NOT_SAVED.to_owned())
    }

    fn unpin(&self, gone: impl Fn(&Peer) -> bool) -> Result<(), String> {
        self.peers
            .drop_where(gone)
            .map_err(|_| NOT_SAVED.to_owned())
    }

    fn follow(&self, change: &Change) -> Result<(), String> {
        if change.expelled {
            self.unpin(|p| p.origin == Origin::Account || change.buried.contains(&p.fingerprint))?;
        } else {
            self.unpin(|p| {
                change.buried.contains(&p.fingerprint)
                    || (change.left == Some(p.fingerprint) && p.origin == Origin::Account)
            })?;
            for (fp, name) in &change.added {
                self.pin(*fp, name)?;
            }
        }
        if *change != Change::default() {
            (self.hooks.trust)();
        }
        Ok(())
    }

    pub async fn receive(&self, from: Fingerprint, msg: Members) {
        let unknown = {
            let live = self.lock();
            let group = &live.saved.group;
            if !group.has(&from) {
                return;
            }
            let named = msg.approved.iter().map(|a| a.0);
            let named = named.chain(msg.known.iter().map(|k| k.fingerprint));
            let mut named = named.filter(|fp| !group.has(fp) && !group.dead(fp));
            live.phase == Phase::In
                && named.any(|fp| !live.devices.iter().any(|d| d.fingerprint == fp))
        };
        if unknown {
            self.refresh().await;
        }
        let mut live = self.lock();
        let first = live.heard.insert(from);
        if first && live.told.remove(&from).is_some() {
            self.wake.notify_one();
        }
        let listed: Vec<Fingerprint> = live.devices.iter().map(|d| d.fingerprint).collect();
        let done = self
            .change(&mut live, |g| {
                let heard = g.members.iter_mut().filter(|m| m.fingerprint == from);
                heard.for_each(|m| m.gone = false);
                g.apply(self.own, from, &msg, &listed, now())
            })
            .and_then(|change| self.follow(&change).map(|()| change));
        match done {
            Ok(change) if change == Change::default() => return,
            Ok(_) => {}
            Err(e) => live.error = Some(e),
        }
        drop(live);
        self.wake.notify_one();
    }

    async fn spread(&self) {
        let jobs: Vec<(Fingerprint, Members)> = {
            let mut live = self.lock();
            live.turns = live.turns.wrapping_add(1);
            if live.turns.is_multiple_of(RESEND) {
                live.told.clear();
            }
            let group = &live.saved.group;
            group
                .others(&self.own)
                .into_iter()
                .map(|to| (to, group.outgoing(&self.own, &to)))
                .filter(|(to, msg)| live.told.get(to) != Some(msg))
                .collect()
        };
        let told = self.tell(jobs).await;
        self.lock().told.extend(told);
    }

    async fn tell(&self, jobs: Vec<(Fingerprint, Members)>) -> Vec<(Fingerprint, Members)> {
        let sends = jobs.into_iter().map(|(to, msg)| async move {
            let sent = timeout(SEND_WAIT, (self.hooks.send)(to, msg.clone())).await;
            (sent == Ok(true)).then_some((to, msg))
        });
        let sent = futures_util::future::join_all(sends).await;
        sent.into_iter().flatten().collect()
    }

    pub fn start_over(&self) -> Result<(), String> {
        self.signed_in()?;
        let name = (self.hooks.name)();
        let mut live = self.lock();
        if live.saved.group.dead(&self.own) {
            return Err(REVOKED.to_owned());
        }
        if live.saved.group.has(&self.own) {
            return Err(MEMBER.to_owned());
        }
        self.change(&mut live, |g| g.start(self.own, &name))
    }

    fn enroll(&self, fp: Fingerprint, name: &str) -> Result<(), String> {
        let name = clean_name(name);
        let mut live = self.lock();
        if live.phase != Phase::In || live.saved.group.dead(&fp) {
            return Err(NOT_LISTED.to_owned());
        }
        self.pin(fp, &name)?;
        self.change(&mut live, |g| g.admit(self.own, fp, &name))?;
        live.told.remove(&fp);
        live.heard.remove(&fp);
        drop(live);
        (self.hooks.trust)();
        self.wake.notify_one();
        Ok(())
    }

    fn enter_group(&self, fp: Fingerprint, name: &str) -> Result<(), String> {
        let (own, name) = ((self.hooks.name)(), clean_name(name));
        let mut live = self.lock();
        if live.phase != Phase::In || live.saved.group.dead(&fp) {
            return Err(NOT_LISTED.to_owned());
        }
        if !live.saved.group.may_join(&self.own) {
            return Err(MEMBER.to_owned());
        }
        self.pin(fp, &name)?;
        self.change(&mut live, |g| g.join(self.own, &own, fp, &name))?;
        drop(live);
        (self.hooks.trust)();
        self.wake.notify_one();
        Ok(())
    }

    pub fn join_paired(&self, id: &str) -> Result<(), String> {
        self.signed_in()?;
        let found = self.listed(&self.lock(), id)?;
        if !self.lan_paired(&found.fingerprint) {
            return Err(NOT_PAIRED.to_owned());
        }
        self.enter_group(found.fingerprint, &found.name)
    }

    pub fn add(self: &Arc<Self>, id: &str) -> Result<(), String> {
        self.signed_in()?;
        let found = {
            let live = self.lock();
            if !live.saved.group.settled {
                return Err(NOT_MEMBER.to_owned());
            }
            let found = self.listed(&live, id)?;
            if !self.addable(&live, &found.fingerprint) {
                return Err(MEMBER.to_owned());
            }
            found
        };
        if self.lan_paired(&found.fingerprint) {
            return self.enroll(found.fingerprint, &found.name);
        }
        let me = Arc::clone(self);
        self.desk.run(
            Step::Dialing {
                peer: found.name.clone(),
            },
            move |mut ui| async move {
                let name = (me.hooks.name)();
                let fp = found.fingerprint;
                let peer = me.net.approve(fp, &name, &mut ui).await?;
                me.enroll(fp, &peer)?;
                Ok(Step::Approved { peer })
            },
        )
    }

    pub fn wait(self: &Arc<Self>) -> Result<(), String> {
        self.signed_in()?;
        let listed: Vec<Fingerprint> = {
            let live = self.lock();
            let group = &live.saved.group;
            if group.dead(&self.own) {
                return Err(REVOKED.to_owned());
            }
            if !group.may_join(&self.own) {
                return Err(MEMBER.to_owned());
            }
            let fps = live.devices.iter().map(|d| d.fingerprint);
            fps.filter(|fp| *fp != self.own && !group.dead(fp))
                .collect()
        };
        let me = Arc::clone(self);
        self.desk.run(Step::Waiting, move |mut ui| async move {
            let name = (me.hooks.name)();
            let (fp, peer) = me.net.wait(listed, &name, &mut ui).await?;
            me.enter_group(fp, &peer)?;
            Ok(Step::Joined { peer })
        })
    }

    pub fn hurry(&self) {
        self.wake.notify_one();
    }

    pub fn desk(&self) -> &Desk {
        &self.desk
    }

    pub async fn remove(&self, id: &str) -> Result<(), String> {
        self.signed_in()?;
        let gone = {
            let mut live = self.lock();
            let fp = self.listed(&live, id)?.fingerprint;
            if live.saved.group.has(&fp) {
                let gone = self.change(&mut live, |g| g.revoke(self.own, &fp, now()))?;
                live.devices.retain(|d| !gone.contains(&d.fingerprint));
                self.follow(&Change {
                    buried: gone.clone(),
                    ..Change::default()
                })?;
                self.wake.notify_one();
                None
            } else {
                Some(fp)
            }
        };
        if let Some(fp) = gone {
            match self.client.remove(&fp).await {
                Err(e) if e != NO_DEVICE => return Err(e),
                _ => self.lock().devices.retain(|d| d.fingerprint != fp),
            }
        }
        Ok(())
    }

    fn disband(&self, bury: bool) -> Result<(), String> {
        let mut live = self.lock();
        let own = self.own;
        let others = self.change(&mut live, |g| {
            let others = g.others(&own);
            if bury {
                for fp in &others {
                    g.revoke(own, fp, now());
                }
            }
            g.disband();
            others
        })?;
        live.told.clear();
        live.heard.clear();
        self.unpin(|p| p.origin == Origin::Account || (bury && others.contains(&p.fingerprint)))?;
        (self.hooks.trust)();
        self.leave(&mut live, None)
    }

    pub async fn forget(&self) -> Result<(), String> {
        self.desk.cancel();
        let _ = self.client.remove(&self.own).await;
        let mut live = self.lock();
        self.change(&mut live, |g| *g = Group::default())?;
        self.leave(&mut live, None)
    }

    pub async fn sign_in(&self) -> Result<(), String> {
        if self.broken {
            return Err(UNAVAILABLE.to_owned());
        }
        let epoch = {
            let mut live = self.lock();
            if live.phase != Phase::Out {
                return Err(BUSY.to_owned());
            }
            live.phase = Phase::Starting;
            live.error = None;
            live.offline = false;
            live.epoch += 1;
            live.epoch
        };
        let started = self.client.start_login(&(self.hooks.name)()).await;
        if !self.starting(epoch) {
            return Ok(());
        }
        let login = match started {
            Ok(login) => login,
            Err(e) if e == ALREADY_IN => return self.enter(),
            Err(e) => {
                self.fail(e.clone());
                return Err(e);
            }
        };
        self.lock().phase = Phase::Waiting {
            id: login.id,
            until: Instant::now() + self.timing.login,
        };
        if !(self.hooks.open)(&login.url) {
            self.fail(NO_BROWSER.to_owned());
            return Err(NO_BROWSER.to_owned());
        }
        self.wake.notify_one();
        Ok(())
    }

    pub fn cancel(&self) {
        let mut live = self.lock();
        if matches!(live.phase, Phase::Starting | Phase::Waiting { .. }) {
            live.phase = Phase::Out;
        }
    }

    pub fn relay(&self) -> Option<Relay> {
        self.lock().saved.relay.clone()
    }

    fn signed_in(&self) -> Result<(), String> {
        if self.lock().phase == Phase::In {
            Ok(())
        } else {
            Err(NOT_IN.to_owned())
        }
    }

    pub async fn sign_out(&self) -> Result<(), String> {
        self.signed_in()?;
        self.desk.cancel();
        if let Err(e) = self.client.remove(&self.own).await
            && e != NO_ACCOUNT
            && e != NO_DEVICE
        {
            return Err(e);
        }
        let others = self.lock().saved.group.others(&self.own);
        let bye = Members {
            left: vec![self.own],
            ..Members::default()
        };
        self.tell(others.into_iter().map(|to| (to, bye.clone())).collect())
            .await;
        self.disband(false)
    }

    pub async fn delete(&self) -> Result<(), String> {
        self.signed_in()?;
        self.desk.cancel();
        match self.client.overview().await {
            Err(e) if e != NO_ACCOUNT => return Err(e),
            _ => {}
        }
        let (others, mut last) = {
            let live = self.lock();
            let others = live.saved.group.others(&self.own);
            let last = live.saved.group.tombstones.iter();
            let last: Vec<Fingerprint> = last.map(|t| t.fingerprint).collect();
            (others, last)
        };
        last.extend(&others);
        let end = Members {
            revoked: last,
            ..Members::default()
        };
        self.tell(others.into_iter().map(|to| (to, end.clone())).collect())
            .await;
        match self.client.delete_account().await {
            Err(e) if e != NO_ACCOUNT => Err(e),
            _ => self.disband(true),
        }
    }

    async fn poll(&self, id: &str, until: Instant) {
        let got = if Instant::now() >= until {
            Err(NO_LOGIN.to_owned())
        } else {
            self.client.login_state(id).await
        };
        let waiting = |p: &Phase| matches!(p, Phase::Waiting { id: now, .. } if now == id);
        if !waiting(&self.lock().phase) {
            return;
        }
        match got {
            Ok(LoginState::Pending) => {}
            Ok(LoginState::Done) => {
                let _ = self.enter();
            }
            Ok(LoginState::Failed(reason)) => self.fail(refusal(&reason)),
            Err(e) if e == OFFLINE => {}
            Err(e) if e == NO_LOGIN => self.fail(EXPIRED.to_owned()),
            Err(_) => self.fail(FAILED.to_owned()),
        }
    }

    async fn refresh(&self) {
        let epoch = self.lock().epoch;
        let got = self.client.overview().await;
        let todo = self.learn(epoch, got);
        if let Some(name) = todo.name {
            let _ = self.client.rename(&name).await;
        }
        for fp in todo.expel {
            let _ = self.client.remove(&fp).await;
        }
    }

    fn learn(&self, epoch: u64, got: Result<Overview, String>) -> Todo {
        let mut live = self.lock();
        if live.epoch != epoch {
            return Todo::default();
        }
        match got {
            Ok(seen) => {
                let name = clean_name(&(self.hooks.name)());
                let renamed = seen
                    .devices
                    .iter()
                    .any(|d| d.fingerprint == self.own && d.name != name);
                let next = Saved {
                    relay: Some(seen.relay),
                    ..live.saved.clone()
                };
                live.error = self.save(&mut live, next).err();
                let listed: Vec<Fingerprint> = seen.devices.iter().map(|d| d.fingerprint).collect();
                if let Err(e) = self.settle(&mut live, &listed, &name) {
                    live.error = Some(e);
                }
                let group = &live.saved.group;
                let expel = listed.into_iter();
                let expel = expel
                    .filter(|fp| *fp != self.own && group.dead(fp))
                    .collect();
                live.devices = seen.devices;
                live.offline = false;
                return Todo {
                    name: renamed.then_some(name),
                    expel,
                };
            }
            Err(e) if e == NO_ACCOUNT => {
                if let Err(e) = self.leave(&mut live, Some(REMOVED)) {
                    live.error = Some(e);
                }
            }
            Err(_) => live.offline = true,
        }
        Todo::default()
    }

    fn settle(&self, live: &mut Live, listed: &[Fingerprint], name: &str) -> Result<(), String> {
        let own = self.own;
        let others = live.saved.group.others(&own);
        let fresh = std::mem::take(&mut live.fresh);
        if fresh && !others.is_empty() && !others.iter().any(|fp| listed.contains(fp)) {
            self.change(live, Group::disband)?;
            self.unpin(|p| p.origin == Origin::Account)?;
        }
        self.change(live, |g| {
            for m in &mut g.members {
                m.gone |= !listed.contains(&m.fingerprint);
            }
            if listed == [own] && !g.has(&own) && !g.dead(&own) {
                g.start(own, name);
            }
        })
    }

    pub async fn run(&self) {
        loop {
            let phase = self.lock().phase.clone();
            let rest = match phase {
                Phase::Out | Phase::Starting => None,
                Phase::Waiting { id, until } => {
                    self.poll(&id, until).await;
                    Some(self.timing.poll)
                }
                Phase::In => {
                    self.refresh().await;
                    self.spread().await;
                    Some(self.timing.refresh)
                }
            };
            match rest {
                None => self.wake.notified().await,
                Some(rest) => {
                    let _ = timeout(rest, self.wake.notified()).await;
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::settings::relay_input;
    use crate::sync::net_tests::{GoProcess, build_go, free_port, start_go_relay, write_cert};
    use crate::sync::{IMAGE_CAP, INBOX_CAP, Images, Inbox, Sink, relay_acceptor};
    use crate::transport::approval::Limits;
    use crate::transport::approval::tests::Hub;
    use crate::transport::tls::{Trust, Verifier};
    use crate::transport::{Config, RelayControl, RelayLinks, Tls};
    use crate::transport::{Identity, Peer};
    use client::PROTOCOL;
    use rcgen::generate_simple_self_signed;
    use rustls::client::WebPkiServerVerifier;
    use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
    use rustls::{RootCertStore, ServerConfig};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio_rustls::TlsAcceptor;

    const FAST: Timing = Timing {
        poll: Duration::from_millis(10),
        login: Duration::from_secs(5),
        refresh: Duration::from_millis(10),
    };
    const LOGIN: &str = "0123456789abcdef0123456789abcdef0123456789a";

    type Answer = (u16, String);
    type Script = Box<dyn Fn(&str, &str) -> Answer + Send>;

    pub(crate) struct Server {
        pub(crate) addr: String,
        roots: Arc<WebPkiServerVerifier>,
        script: Arc<Mutex<Script>>,
        pub(crate) calls: Arc<Mutex<Vec<(String, String)>>>,
    }

    fn acceptor() -> (TlsAcceptor, RootCertStore) {
        let own = generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
        let mut roots = RootCertStore::empty();
        roots.add(own.cert.der().clone()).unwrap();
        let key = PrivateKeyDer::from(PrivatePkcs8KeyDer::from(own.signing_key.serialize_der()));
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_client_cert_verifier(Arc::new(Verifier::new(Trust::Pairing)))
            .with_single_cert(vec![own.cert.der().clone()], key)
            .unwrap();
        (TlsAcceptor::from(Arc::new(config)), roots)
    }

    impl Server {
        pub(crate) async fn start(script: impl Fn(&str, &str) -> Answer + Send + 'static) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = format!("localhost:{}", listener.local_addr().unwrap().port());
            let (tls, roots) = acceptor();
            let script: Arc<Mutex<Script>> = Arc::new(Mutex::new(Box::new(script)));
            let calls: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
            let (s, c) = (Arc::clone(&script), Arc::clone(&calls));
            tokio::spawn(async move {
                while let Ok((tcp, _)) = listener.accept().await {
                    let Ok(mut io) = tls.accept(tcp).await else {
                        continue;
                    };
                    let (line, body) = request(&mut io).await;
                    c.lock().unwrap().push((line.clone(), body.clone()));
                    let (status, answer) = (s.lock().unwrap())(&line, &body);
                    let head = format!(
                        "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                        answer.len()
                    );
                    let _ = io.write_all(head.as_bytes()).await;
                    let _ = io.write_all(answer.as_bytes()).await;
                    let _ = io.shutdown().await;
                }
            });
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let roots = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
                .build()
                .unwrap();
            Self {
                addr,
                roots,
                script,
                calls,
            }
        }

        fn answer(&self, script: impl Fn(&str, &str) -> Answer + Send + 'static) {
            *self.script.lock().unwrap() = Box::new(script);
        }

        fn client(&self, id: &Identity) -> Client {
            Client::new(&self.addr, id, self.roots.clone()).unwrap()
        }

        fn count(&self, line: &str) -> usize {
            let calls = self.calls.lock().unwrap();
            calls.iter().filter(|(l, _)| l == line).count()
        }
    }

    async fn request(io: &mut (impl AsyncReadExt + Unpin)) -> (String, String) {
        let mut got = Vec::new();
        loop {
            let mut buf = [0; 1024];
            let n = io.read(&mut buf).await.unwrap_or(0);
            got.extend_from_slice(&buf[..n]);
            let text = String::from_utf8_lossy(&got).into_owned();
            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                let want = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length: "))
                    .map_or(0, |v| v.parse::<usize>().unwrap());
                if body.len() >= want {
                    let line = head.lines().next().unwrap();
                    let line = line.strip_suffix(" HTTP/1.1").unwrap().to_owned();
                    return (line, body.to_owned());
                }
            }
            if n == 0 {
                return (String::new(), String::new());
            }
        }
    }

    fn dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("pastevia-account-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn relay() -> Relay {
        relay_input("relay.example:47400", &"ab".repeat(32)).unwrap()
    }

    fn listing(devices: &[(Fingerprint, &str)]) -> String {
        let devices: Vec<_> = devices
            .iter()
            .map(|(fp, name)| serde_json::json!({"fp": fp.hex(), "name": name, "created": 1}))
            .collect();
        serde_json::json!({"devices": devices, "relay": relay()}).to_string()
    }

    fn refuse(status: u16, code: &str) -> Answer {
        (status, serde_json::json!({ "error": code }).to_string())
    }

    fn started(addr: &str) -> Answer {
        let host = addr.split(':').next().unwrap();
        let url = format!("https://{host}/v1/login/{LOGIN}/go");
        (
            200,
            serde_json::json!({"id": LOGIN, "url": url}).to_string(),
        )
    }

    struct Rig {
        id: Identity,
        server: Server,
        account: Arc<Account>,
        relays: Arc<Mutex<Vec<Option<Relay>>>>,
        opened: Arc<Mutex<Vec<String>>>,
        browser: Arc<AtomicBool>,
        path: PathBuf,
        peers: Peers,
    }

    async fn rig_at(path: PathBuf, timing: Timing) -> Rig {
        let id = Identity::generate();
        let server = Server::start(|_, _| refuse(500, "internal")).await;
        let relays: Arc<Mutex<Vec<Option<Relay>>>> = Arc::default();
        let opened: Arc<Mutex<Vec<String>>> = Arc::default();
        let browser = Arc::new(AtomicBool::new(true));
        let (r, o, b) = (relays.clone(), opened.clone(), browser.clone());
        let peers = Peers::load(dir().join("peers.json")).unwrap();
        let hooks = Hooks {
            open: Box::new(move |url| {
                o.lock().unwrap().push(url.to_owned());
                b.load(Ordering::SeqCst)
            }),
            name: Box::new(|| "desk".to_owned()),
            relay: Box::new(move |relay| r.lock().unwrap().push(relay)),
            send: Box::new(|_, _| Box::pin(async { false })),
            trust: Box::new(|| {}),
        };
        let client = server.client(&id);
        let (file, pins) = (path.clone(), peers.clone());
        let me = Identity::from_bytes(&id.to_bytes()).unwrap();
        let net = Hub::default().net(me, &peers, |_, _| {});
        let account = Arc::new(Account::new(client, net, pins, file, hooks, timing));
        Rig {
            id,
            server,
            account,
            relays,
            opened,
            browser,
            path,
            peers,
        }
    }

    async fn rig() -> Rig {
        rig_at(dir().join("account.json"), FAST).await
    }

    impl Rig {
        fn drive(&self) {
            let account = Arc::clone(&self.account);
            tokio::spawn(async move { account.run().await });
        }

        fn serve(&self, status: &'static str) {
            let (addr, own) = (self.server.addr.clone(), self.id.fingerprint());
            self.server.answer(move |line, _| {
                if line == "POST /v1/login" {
                    started(&addr)
                } else if line == "GET /v1/account" {
                    (200, listing(&[(own, "desk")]))
                } else if line.starts_with("GET /v1/login/") {
                    (200, status.to_owned())
                } else {
                    (204, String::new())
                }
            });
        }

        async fn until(&self, ok: impl Fn(&Status) -> bool) -> Status {
            for _ in 0..500 {
                let s = self.account.status();
                if ok(&s) {
                    return s;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("never matched: {:?}", self.account.status());
        }

        async fn joined(&self) {
            self.serve(r#"{"status":"done"}"#);
            self.drive();
            self.account.sign_in().await.unwrap();
            self.until(|s| !s.devices.is_empty()).await;
        }
    }

    #[tokio::test]
    async fn signing_in_opens_the_browser_and_takes_the_relay() {
        let r = rig().await;
        r.serve(r#"{"status":"pending"}"#);
        r.drive();
        r.account.sign_in().await.unwrap();
        assert_eq!(r.account.status().state, State::Waiting);
        assert_eq!(r.account.sign_in().await, Err(BUSY.to_owned()));
        r.serve(r#"{"status":"done"}"#);
        let s = r.until(|s| !s.devices.is_empty()).await;
        assert_eq!(s.state, State::SignedIn);
        assert!(s.relay && !s.offline && s.error.is_none());
        let own = &s.devices[0];
        assert_eq!(
            (own.id.clone(), own.name.as_str()),
            (r.id.device_id(), "desk")
        );
        assert!(own.own && own.member && own.listed && !own.paired && !own.addable);
        assert!(s.joined && s.can_join && !s.revoked);
        assert_eq!(
            *r.opened.lock().unwrap(),
            vec![format!("https://localhost/v1/login/{LOGIN}/go")]
        );
        assert_eq!(*r.relays.lock().unwrap(), vec![None, Some(relay())]);
        let calls = r.server.calls.lock().unwrap().clone();
        assert_eq!(calls[0].1, r#"{"name":"desk"}"#);
    }

    #[tokio::test]
    async fn listed_devices_are_not_trusted() {
        let r = rig().await;
        r.joined().await;
        let (known, stranger) = (Identity::generate(), Identity::generate());
        r.peers
            .add(Peer {
                fingerprint: known.fingerprint(),
                name: "known".into(),
                kind: crate::transport::Kind::App,
                origin: crate::transport::Origin::Lan,
            })
            .unwrap();
        let body = listing(&[
            (r.id.fingerprint(), "desk"),
            (known.fingerprint(), "phone"),
            (stranger.fingerprint(), "Your\u{202e} iPhone"),
        ]);
        r.server.answer(move |_, _| (200, body.clone()));
        let s = r.until(|s| s.devices.len() == 3).await;
        let paired: Vec<bool> = s.devices.iter().map(|d| d.paired).collect();
        assert_eq!(paired, [false, true, false]);
        assert_eq!(s.devices[2].name, "Your iPhone");
        assert!(!r.peers.contains(&stranger.fingerprint()));
        assert_eq!(r.peers.list().len(), 1);
    }

    #[tokio::test]
    async fn a_restart_stays_signed_in() {
        let r = rig().await;
        r.joined().await;
        let again = rig_at(r.path.clone(), FAST).await;
        assert_eq!(again.account.status().state, State::SignedIn);
        assert_eq!(*again.relays.lock().unwrap(), vec![Some(relay())]);
    }

    #[tokio::test]
    async fn an_existing_registration_counts_as_signed_in() {
        let r = rig().await;
        r.server.answer(|_, _| refuse(409, ALREADY_IN));
        r.account.sign_in().await.unwrap();
        assert_eq!(r.account.status().state, State::SignedIn);
        assert!(r.opened.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_failed_login_says_why() {
        for (status, want) in [
            (
                r#"{"status":"failed","reason":"full"}"#,
                "sign-in failed: full",
            ),
            (r#"{"status":"failed","reason":"<b>"}"#, FAILED),
            (r#"{"status":"odd"}"#, FAILED),
        ] {
            let r = rig().await;
            r.serve(status);
            r.drive();
            r.account.sign_in().await.unwrap();
            let s = r.until(|s| s.state == State::SignedOut).await;
            assert_eq!(s.error.as_deref(), Some(want));
            assert!(!s.relay);
        }
    }

    #[tokio::test]
    async fn a_login_expires_here_or_on_the_server() {
        let short = Timing {
            login: Duration::from_millis(60),
            ..FAST
        };
        let r = rig_at(dir().join("account.json"), short).await;
        r.serve(r#"{"status":"pending"}"#);
        r.drive();
        r.account.sign_in().await.unwrap();
        let s = r.until(|s| s.state == State::SignedOut).await;
        assert_eq!(s.error.as_deref(), Some(EXPIRED));

        let r = rig().await;
        let addr = r.server.addr.clone();
        r.server.answer(move |line, _| {
            if line.starts_with("POST") {
                started(&addr)
            } else {
                refuse(404, NO_LOGIN)
            }
        });
        r.drive();
        r.account.sign_in().await.unwrap();
        let s = r.until(|s| s.state == State::SignedOut).await;
        assert_eq!(s.error.as_deref(), Some(EXPIRED));
    }

    #[tokio::test]
    async fn cancel_stops_waiting_and_a_late_finish_is_ignored() {
        let r = rig().await;
        r.serve(r#"{"status":"pending"}"#);
        r.drive();
        r.account.sign_in().await.unwrap();
        r.account.cancel();
        r.serve(r#"{"status":"done"}"#);
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(r.account.status().state, State::SignedOut);
        assert_eq!(r.account.sign_out().await, Err(NOT_IN.to_owned()));
        assert_eq!(r.account.delete().await, Err(NOT_IN.to_owned()));
        assert_eq!(r.server.count("GET /v1/account"), 0);
        r.account.cancel();
    }

    #[tokio::test]
    async fn cancel_while_starting_never_opens_the_browser() {
        let r = rig().await;
        let account = Arc::clone(&r.account);
        let addr = r.server.addr.clone();
        r.server.answer(move |_, _| {
            account.cancel();
            started(&addr)
        });
        assert_eq!(r.account.sign_in().await, Ok(()));
        assert_eq!(r.account.status().state, State::SignedOut);
        assert!(r.opened.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_missing_browser_ends_the_login() {
        let r = rig().await;
        r.serve(r#"{"status":"pending"}"#);
        r.browser.store(false, Ordering::SeqCst);
        assert_eq!(r.account.sign_in().await, Err(NO_BROWSER.to_owned()));
        assert_eq!(r.account.status().state, State::SignedOut);
    }

    #[tokio::test]
    async fn a_refused_start_is_reported() {
        let r = rig().await;
        r.server.answer(|_, _| refuse(429, "too-many-logins"));
        assert_eq!(r.account.sign_in().await, Err("too-many-logins".to_owned()));
        let s = r.account.status();
        assert_eq!(s.error.as_deref(), Some("too-many-logins"));
    }

    #[tokio::test]
    async fn an_unreachable_server_keeps_the_account() {
        let r = rig().await;
        r.joined().await;
        r.server.answer(|_, _| refuse(500, "internal"));
        let s = r.until(|s| s.offline).await;
        assert_eq!((s.state, s.devices.len()), (State::SignedIn, 1));
        assert_eq!(r.account.sign_out().await, Err("internal".to_owned()));
        assert_eq!(r.account.delete().await, Err("internal".to_owned()));
        assert_eq!(r.account.status().state, State::SignedIn);
        r.serve("");
        r.until(|s| !s.offline).await;
    }

    #[tokio::test]
    async fn signing_out_removes_this_device_and_the_relay() {
        let r = rig().await;
        r.joined().await;
        r.account.sign_out().await.unwrap();
        let s = r.account.status();
        assert_eq!((s.state, s.relay, s.error), (State::SignedOut, false, None));
        let path = format!("DELETE /v1/devices/{}", r.id.fingerprint().hex());
        assert_eq!(r.server.count(&path), 1);
        assert_eq!(r.relays.lock().unwrap().last(), Some(&None));
        let again = rig_at(r.path.clone(), FAST).await;
        assert_eq!(again.account.status().state, State::SignedOut);
    }

    #[tokio::test]
    async fn deleting_removes_the_whole_account() {
        let r = rig().await;
        r.joined().await;
        r.account.delete().await.unwrap();
        assert_eq!(r.server.count("DELETE /v1/account"), 1);
        assert_eq!(r.account.status().state, State::SignedOut);
    }

    #[tokio::test]
    async fn leaving_an_account_that_is_gone_succeeds() {
        for delete in [false, true] {
            let r = rig().await;
            r.server.answer(|_, _| refuse(409, ALREADY_IN));
            r.account.sign_in().await.unwrap();
            r.server.answer(|_, _| refuse(404, NO_ACCOUNT));
            if delete {
                r.account.delete().await.unwrap();
            } else {
                r.account.sign_out().await.unwrap();
            }
            assert_eq!(r.account.status().state, State::SignedOut);
        }
    }

    #[tokio::test]
    async fn a_removed_device_says_so_and_keeps_its_pins() {
        let r = rig().await;
        r.joined().await;
        let peer = Peer {
            fingerprint: Identity::generate().fingerprint(),
            name: "phone".into(),
            kind: crate::transport::Kind::App,
            origin: crate::transport::Origin::Lan,
        };
        r.peers.add(peer.clone()).unwrap();
        r.server.answer(|_, _| refuse(404, NO_ACCOUNT));
        let s = r.until(|s| s.state == State::SignedOut).await;
        assert_eq!(s.error.as_deref(), Some(REMOVED));
        assert!(!s.relay);
        assert_eq!(r.peers.list(), vec![peer]);
    }

    #[tokio::test]
    async fn a_new_name_reaches_the_server() {
        let r = rig().await;
        r.joined().await;
        let own = r.id.fingerprint();
        r.server.answer(move |line, _| {
            if line == "GET /v1/account" {
                (200, listing(&[(own, "old")]))
            } else {
                (204, String::new())
            }
        });
        for _ in 0..500 {
            if r.server.count("PUT /v1/devices/self") > 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("never renamed");
    }

    #[tokio::test]
    async fn corrupt_data_blocks_signing_in() {
        let path = dir().join("account.json");
        std::fs::write(&path, r#"{"signed_in":true,"relay":null,"more":1}"#).unwrap();
        let r = rig_at(path.clone(), FAST).await;
        let s = r.account.status();
        assert_eq!(s.state, State::SignedOut);
        assert_eq!(s.error.as_deref(), Some(UNAVAILABLE));
        assert_eq!(r.account.sign_in().await, Err(UNAVAILABLE.to_owned()));
        assert!(std::fs::read_to_string(path).unwrap().contains("more"));
        let r = rig_at(dir(), FAST).await;
        assert_eq!(r.account.sign_in().await, Err(UNAVAILABLE.to_owned()));
    }

    #[tokio::test]
    async fn an_unwritable_folder_fails_the_sign_in() {
        let r = rig_at(dir().join("missing").join("account.json"), FAST).await;
        r.server.answer(|_, _| refuse(409, ALREADY_IN));
        assert_eq!(r.account.sign_in().await, Err(NOT_SAVED.to_owned()));
        let s = r.account.status();
        assert_eq!(s.state, State::SignedOut);
        assert_eq!(s.error.as_deref(), Some(NOT_SAVED));
    }

    #[test]
    fn status_reaches_the_window_in_camel_case() {
        assert_eq!(
            serde_json::to_string(&off()).unwrap(),
            r#"{"state":"off","devices":[],"joined":false,"canJoin":false,"revoked":false,"approval":{"step":"idle"},"offline":false,"relay":false,"error":null}"#
        );
        assert_eq!(
            serde_json::to_string(&State::SignedOut).unwrap(),
            r#""signedOut""#
        );
    }

    async fn asked(answer: Answer) -> (Server, Client) {
        let s = Server::start(move |_, _| answer.clone()).await;
        let c = s.client(&Identity::generate());
        (s, c)
    }

    #[tokio::test]
    async fn a_login_url_must_stay_on_the_server() {
        for (id, url) in [
            (LOGIN, format!("http://localhost/v1/login/{LOGIN}/go")),
            (LOGIN, format!("https://evil.example/v1/login/{LOGIN}/go")),
            (LOGIN, format!("https://localhost.evil/v1/login/{LOGIN}/go")),
            (LOGIN, format!("https://localhost:0/v1/login/{LOGIN}/go")),
            (LOGIN, format!("https://localhost@evil/v1/login/{LOGIN}/go")),
            (LOGIN, "https://localhost/v1/login/other/go".to_owned()),
            (LOGIN, "https://localhost".to_owned()),
            ("short", "https://localhost/v1/login/short/go".to_owned()),
            (
                "../../../../../../../x",
                "https://localhost/v1/login/../../../../../../../x/go".to_owned(),
            ),
        ] {
            let body = serde_json::json!({"id": id, "url": url}).to_string();
            let (_s, c) = asked((200, body)).await;
            assert_eq!(c.start_login("a").await, Err(PROTOCOL.to_owned()), "{url}");
        }
        let url = format!("https://localhost:8443/v1/login/{LOGIN}/go");
        let (_s, c) = asked((
            200,
            serde_json::json!({"id": LOGIN, "url": url}).to_string(),
        ))
        .await;
        assert_eq!(c.start_login("a").await.unwrap().url, url);
    }

    #[tokio::test]
    async fn a_wrong_account_answer_is_refused() {
        let fp = Identity::generate().fingerprint();
        let good = listing(&[(fp, "a")]);
        let many: Vec<_> = (0..65).map(|_| (fp, "a")).collect();
        for body in [
            "not json".to_owned(),
            good.replace(&fp.hex(), "abc"),
            good.replace(&fp.hex(), &"G".repeat(64)),
            good.replace("relay.example:47400", "relay"),
            good.replace(&"ab".repeat(32), "ab"),
            listing(&many),
        ] {
            let (_s, c) = asked((200, body)).await;
            assert_eq!(c.overview().await, Err(PROTOCOL.to_owned()));
        }
        let (_s, c) = asked((200, good)).await;
        assert_eq!(c.overview().await.unwrap().devices[0].fingerprint, fp);
    }

    #[tokio::test]
    async fn an_oversized_answer_is_dropped() {
        let (_s, c) = asked((200, "x".repeat(70_000))).await;
        assert_eq!(c.login_state(LOGIN).await, Err(OFFLINE.to_owned()));
        let (_s, c) = asked((200, r#"{"status":"pending"}"#.to_owned())).await;
        assert_eq!(c.login_state(LOGIN).await, Ok(LoginState::Pending));
        let (_s, c) = asked((502, "<html>".to_owned())).await;
        assert_eq!(c.login_state(LOGIN).await, Err(PROTOCOL.to_owned()));
    }

    #[tokio::test]
    async fn another_certificate_is_refused() {
        let (real, fake) = (
            Server::start(|_, _| (204, String::new())).await,
            Server::start(|_, _| (204, String::new())).await,
        );
        let id = Identity::generate();
        let c = Client::new(&fake.addr, &id, real.roots.clone()).unwrap();
        assert_eq!(c.delete_account().await, Err(OFFLINE.to_owned()));
        assert!(fake.calls.lock().unwrap().is_empty());
        assert_eq!(real.client(&id).delete_account().await, Ok(()));
    }

    #[test]
    fn an_address_needs_a_host_and_port() {
        let id = Identity::generate();
        let (_, roots) = acceptor();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let roots = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
            .build()
            .unwrap();
        for addr in ["localhost", "", " :1", "a b:1"] {
            assert!(Client::new(addr, &id, roots.clone()).is_none(), "{addr}");
        }
        assert!(Client::new("account.example:47402", &id, roots).is_some());
    }

    #[test]
    fn names_are_cleaned_for_the_server() {
        assert_eq!(clean_name("  a\tb\u{202e}\n "), "a b");
        assert_eq!(clean_name(" \u{200b} "), "Pastevia");
        assert_eq!(clean_name(&"ก".repeat(70)), "ก".repeat(64));
    }

    #[tokio::test]
    #[ignore = "needs a running account server (PASTEVIA_TEST_*)"]
    async fn through_running_account_server() {
        let var = |name: &str| std::env::var(format!("PASTEVIA_TEST_{name}")).unwrap();
        let der = std::fs::read(var("CERT")).unwrap();
        let mut roots = RootCertStore::empty();
        roots.add(der.into()).unwrap();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let roots = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
            .build()
            .unwrap();
        let id = Identity::generate();
        let c = Client::new(&var("SERVER"), &id, roots).unwrap();
        let login = c.start_login("desk").await.unwrap();
        assert_eq!(c.login_state(&login.id).await, Ok(LoginState::Pending));
        assert_eq!(c.login_state(LOGIN).await, Err(NO_LOGIN.to_owned()));
        assert_eq!(c.overview().await, Err(NO_ACCOUNT.to_owned()));
        let own = id.fingerprint().hex();
        let db = rusqlite::Connection::open(var("DB")).unwrap();
        db.execute(
            "INSERT INTO accounts (google_sub, created) VALUES (?1, 1)",
            [&own],
        )
        .unwrap();
        db.execute(
            "INSERT INTO devices (fp, account_id, name, created, last_seen) VALUES (?1, ?2, 'desk', 1, 1)",
            rusqlite::params![own, db.last_insert_rowid()],
        )
        .unwrap();
        assert_eq!(c.start_login("desk").await, Err(ALREADY_IN.to_owned()));
        c.rename("โต๊ะ").await.unwrap();
        let seen = c.overview().await.unwrap();
        assert_eq!(seen.devices[0].name, "โต๊ะ");
        assert_eq!(seen.devices[0].fingerprint, id.fingerprint());
        let stranger = Identity::generate().fingerprint();
        assert_eq!(c.remove(&stranger).await, Err(NO_DEVICE.to_owned()));
        c.remove(&id.fingerprint()).await.unwrap();
        assert_eq!(c.overview().await, Err(NO_ACCOUNT.to_owned()));
        assert_eq!(c.delete_account().await, Err(NO_ACCOUNT.to_owned()));
    }

    type Listing = Arc<Mutex<Vec<(Fingerprint, String)>>>;

    #[derive(Clone, Default)]
    struct World {
        hub: Hub,
        list: Listing,
    }

    struct Device {
        world: World,
        fp: Fingerprint,
        peers: Peers,
        account: Arc<Account>,
        path: PathBuf,
        links: Arc<RelayLinks>,
        inbox: Arc<Inbox>,
        tls: Arc<Tls>,
        _server: Option<Server>,
    }

    type Accept = Box<dyn Fn(Fingerprint, tokio::io::DuplexStream) + Send + Sync>;

    fn serve(list: &Listing, own: Fingerprint, line: &str) -> Answer {
        let mut list = list.lock().unwrap();
        if !list.iter().any(|d| d.0 == own) {
            return refuse(404, NO_ACCOUNT);
        }
        if line == "GET /v1/account" {
            let all: Vec<_> = list.iter().map(|d| (d.0, d.1.as_str())).collect();
            return (200, listing(&all));
        }
        if line == "DELETE /v1/account" {
            list.clear();
        } else if let Some(fp) = line.strip_prefix("DELETE /v1/devices/") {
            let fp = Fingerprint::from_hex(fp).unwrap();
            list.retain(|d| d.0 != fp);
        }
        (204, String::new())
    }

    impl World {
        async fn device(&self, name: &'static str) -> Device {
            let id = Identity::generate();
            let fp = id.fingerprint();
            let list = Arc::clone(&self.list);
            let server = Server::start(move |line, _| {
                if line == "POST /v1/login" {
                    list.lock().unwrap().push((fp, name.to_owned()));
                    return refuse(409, ALREADY_IN);
                }
                serve(&list, fp, line)
            })
            .await;
            let client = server.client(&id);
            let net = |id, peers: &Peers, accept| self.hub.net(id, peers, accept);
            let timing = Timing {
                refresh: Duration::from_millis(100),
                ..FAST
            };
            let mut device = self.equip(name, id, client, net, timing);
            device._server = Some(server);
            device
        }

        fn equip(
            &self,
            name: &'static str,
            id: Identity,
            client: Client,
            net: impl FnOnce(Identity, &Peers, Accept) -> Net,
            timing: Timing,
        ) -> Device {
            let fp = id.fingerprint();
            let peers = Peers::load(dir().join("peers.json")).unwrap();
            let inbox = Arc::new(Inbox::new(INBOX_CAP));
            let sink = Arc::new(Sink::new(
                Arc::clone(&inbox),
                Arc::new(Images::new(IMAGE_CAP)),
                Arc::new(crate::autosync::AutoSync::new()),
                Box::new(|_, _| {}),
            ));
            let cfg = Config::default();
            let tls = Arc::new(Tls::pinned(&id, peers.clone()));
            let accept = relay_acceptor(
                id.device_id(),
                Arc::clone(&tls),
                peers.clone(),
                Arc::clone(&sink),
                cfg,
            );
            let own_id = id.device_id();
            let net = net(id, &peers, Box::new(accept));
            let (links, control) = (Arc::clone(&net.links), Arc::clone(&net.control));
            let (routes, relayed) = (Arc::clone(&links), Arc::clone(&control));
            let own_tls = Arc::clone(&tls);
            let hooks = Hooks {
                open: Box::new(|_| true),
                name: Box::new(move || name.to_owned()),
                relay: Box::new(move |relay| {
                    if relay.as_ref().is_some_and(|r| r.addr.starts_with("127.")) {
                        relayed.set(relay);
                    }
                }),
                send: Box::new(move |to, msg| {
                    let (links, tls, own_id) = (links.clone(), tls.clone(), own_id.clone());
                    Box::pin(async move {
                        crate::sync::send_members_relay(&links, to, &own_id, &tls, msg, &cfg)
                            .await
                            .is_ok()
                    })
                }),
                trust: Box::new(move || control.restart()),
            };
            let path = dir().join("account.json");
            let account = Account::new(client, net, peers.clone(), path.clone(), hooks, timing);
            let account = Arc::new(account);
            let hearing = Arc::clone(&account);
            sink.on_members(Box::new(move |from, msg| {
                let account = Arc::clone(&hearing);
                tokio::spawn(async move { account.receive(from, msg).await });
            }));
            let running = Arc::clone(&account);
            tokio::spawn(async move { running.run().await });
            Device {
                world: self.clone(),
                fp,
                peers,
                account,
                path,
                links: routes,
                inbox,
                tls: own_tls,
                _server: None,
            }
        }

        async fn root(&self, name: &'static str) -> Device {
            let d = self.device(name).await;
            d.enter().await;
            d.until(|s| s.joined).await;
            d
        }
    }

    impl Device {
        async fn enter(&self) {
            self.account.sign_in().await.unwrap();
            self.until(|s| s.devices.iter().any(|d| d.own && d.listed))
                .await;
        }

        async fn until(&self, ok: impl Fn(&Status) -> bool) -> Status {
            for _ in 0..6000 {
                let s = self.account.status();
                if ok(&s) {
                    return s;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("never matched: {:?}", self.account.status());
        }

        async fn sees(&self, other: &Device) {
            let id = other.fp.device_id();
            self.until(|s| s.devices.iter().any(|d| d.id == id && d.listed))
                .await;
        }

        async fn trusts(&self, other: &Device, yes: bool) {
            let id = other.fp.device_id();
            self.until(|s| {
                let member = s.devices.iter().any(|d| d.id == id && d.member);
                member == yes && self.peers.contains(&other.fp) == yes
            })
            .await;
        }

        async fn approve(&self, new: &Device) {
            self.sees(new).await;
            new.sees(self).await;
            new.account.wait().unwrap();
            self.account.add(&new.fp.device_id()).unwrap();
            self.until(|s| matches!(s.approval, Step::Typing { .. }))
                .await;
            let s = new
                .until(|s| matches!(s.approval, Step::Showing { .. }))
                .await;
            let Step::Showing { code } = s.approval else {
                panic!("no code");
            };
            self.account
                .desk()
                .answer(desk::Answer::Code(code))
                .unwrap();
            new.until(|s| matches!(s.approval, Step::Asking { .. }))
                .await;
            new.account
                .desk()
                .answer(desk::Answer::Accept(true))
                .unwrap();
            self.until(|s| matches!(s.approval, Step::Approved { .. }))
                .await;
            new.until(|s| matches!(s.approval, Step::Joined { .. }))
                .await;
            new.until(|s| !s.can_join).await;
        }

        fn lan_pair(&self, other: &Device) {
            self.peers.add(lan(other.fp)).unwrap();
        }

        fn saved(&self) -> Saved {
            load(&self.path).unwrap()
        }

        fn listed(&self) -> bool {
            self.world
                .list
                .lock()
                .unwrap()
                .iter()
                .any(|d| d.0 == self.fp)
        }
    }

    fn lan(fingerprint: Fingerprint) -> Peer {
        Peer {
            fingerprint,
            name: "lan".into(),
            kind: Kind::App,
            origin: Origin::Lan,
        }
    }

    #[tokio::test]
    async fn one_approval_links_a_device_with_all_of_them() {
        let w = World::default();
        let a = w.root("desk").await;
        let b = w.device("laptop").await;
        b.enter().await;
        assert!(!b.account.status().joined);
        a.approve(&b).await;
        let c = w.device("phone").await;
        c.enter().await;
        b.approve(&c).await;
        for (x, y) in [(&a, &b), (&b, &a), (&a, &c), (&c, &a), (&b, &c), (&c, &b)] {
            x.trusts(y, true).await;
            assert!(x.peers.list().iter().all(|p| p.origin == Origin::Account));
        }
        let s = a
            .until(|s| s.devices.iter().any(|d| d.by.as_deref() == Some("laptop")))
            .await;
        let laptop = s.devices.iter().find(|d| d.name == "laptop").unwrap();
        assert_eq!(laptop.drops, ["phone"]);
        assert_eq!(a.account.add(&c.fp.device_id()), Err(MEMBER.to_owned()));
        assert_eq!(c.account.wait(), Err(MEMBER.to_owned()));
        assert_eq!(c.account.start_over(), Err(MEMBER.to_owned()));
        assert!(a.account.is_member(&c.fp.device_id()));
        assert!(!a.account.is_member(&a.fp.device_id()));
    }

    #[tokio::test]
    async fn a_server_cannot_add_trust() {
        let w = World::default();
        let a = w.root("desk").await;
        let b = w.device("laptop").await;
        b.enter().await;
        a.approve(&b).await;
        let evil = w.device("Your laptop").await;
        evil.enter().await;
        a.sees(&evil).await;
        b.sees(&evil).await;
        evil.account.start_over().unwrap();
        evil.account.enter_group(a.fp, "desk").unwrap();
        evil.account.enroll(b.fp, "laptop").unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        for d in [&a, &b] {
            assert!(!d.peers.contains(&evil.fp));
            assert_eq!(d.saved().group.members.len(), 2);
        }
    }

    #[tokio::test]
    async fn revoking_spreads_and_a_revoked_device_stays_out() {
        let w = World::default();
        let a = w.root("desk").await;
        let b = w.device("laptop").await;
        b.enter().await;
        a.approve(&b).await;
        let c = w.device("phone").await;
        c.enter().await;
        a.approve(&c).await;
        let d = w.device("tablet").await;
        d.enter().await;
        c.approve(&d).await;
        b.trusts(&d, true).await;
        a.trusts(&d, true).await;
        b.lan_pair(&c);
        a.account.remove(&c.fp.device_id()).await.unwrap();
        for x in [&a, &b] {
            x.trusts(&c, false).await;
            x.trusts(&d, false).await;
        }
        a.trusts(&b, true).await;
        c.until(|s| s.state == State::SignedOut).await;
        assert!(!c.listed() && !d.listed());
        assert_eq!(c.account.status().error.as_deref(), Some(REMOVED));
        c.account.sign_in().await.unwrap();
        c.until(|s| s.state == State::SignedOut).await;
        assert!(!a.peers.contains(&c.fp) && !b.peers.contains(&c.fp));
        for x in [&a, &b] {
            assert!(x.saved().group.dead(&c.fp) && x.saved().group.dead(&d.fp));
        }
    }

    #[tokio::test]
    async fn an_expelled_device_drops_its_account_pins() {
        let w = World::default();
        let a = w.root("desk").await;
        let b = w.device("laptop").await;
        b.enter().await;
        a.approve(&b).await;
        let friend = Identity::generate().fingerprint();
        b.peers.add(lan(friend)).unwrap();
        let msg = Members {
            revoked: vec![b.fp],
            ..Members::default()
        };
        b.account.receive(a.fp, msg).await;
        let s = b.account.status();
        assert!(s.revoked && !s.joined && !s.can_join);
        assert_eq!(b.peers.list(), vec![lan(friend)]);
        assert_eq!(b.account.wait(), Err(REVOKED.to_owned()));
        assert_eq!(b.account.start_over(), Err(REVOKED.to_owned()));
        b.account.forget().await.unwrap();
        assert_eq!(b.saved(), Saved::default());
        assert!(!b.listed());
    }

    #[tokio::test]
    async fn signing_out_leaves_without_a_tombstone() {
        let w = World::default();
        let a = w.root("desk").await;
        let b = w.device("laptop").await;
        b.enter().await;
        a.approve(&b).await;
        b.account.remove(&b.fp.device_id()).await.unwrap_err();
        let gone = Fingerprint([7; 32]);
        b.account
            .change(&mut b.account.lock(), |g| g.revoke(b.fp, &gone, 1))
            .unwrap();
        b.account.sign_out().await.unwrap();
        a.trusts(&b, false).await;
        assert!(b.peers.list().is_empty());
        let saved = b.saved();
        assert!(!saved.signed_in && saved.group.members.is_empty() && saved.group.dead(&gone));
        assert!(!a.saved().group.dead(&b.fp));
        b.enter().await;
        a.approve(&b).await;
        a.trusts(&b, true).await;
    }

    #[tokio::test]
    async fn deleting_the_account_revokes_the_others() {
        let w = World::default();
        let a = w.root("desk").await;
        let b = w.device("laptop").await;
        b.enter().await;
        a.approve(&b).await;
        a.account.delete().await.unwrap();
        assert!(w.list.lock().unwrap().is_empty());
        b.until(|s| s.revoked).await;
        assert!(a.peers.list().is_empty() && b.peers.list().is_empty());
        assert!(a.saved().group.dead(&b.fp));
    }

    #[tokio::test]
    async fn a_lan_pair_joins_without_a_code_when_both_agree() {
        let w = World::default();
        let a = w.root("desk").await;
        let b = w.device("laptop").await;
        a.lan_pair(&b);
        b.lan_pair(&a);
        b.enter().await;
        a.sees(&b).await;
        tokio::time::sleep(Duration::from_millis(250)).await;
        assert!(!a.account.is_member(&b.fp.device_id()) && !b.account.status().joined);
        a.account.add(&b.fp.device_id()).unwrap();
        tokio::time::sleep(Duration::from_millis(250)).await;
        assert!(!b.account.status().joined);
        b.account.join_paired(&a.fp.device_id()).unwrap();
        b.until(|s| !s.can_join).await;
        assert_eq!(a.peers.list(), vec![lan(b.fp)]);
        b.account.sign_out().await.unwrap();
        a.until(|s| s.devices.len() == 1).await;
        assert_eq!(a.peers.list(), vec![lan(b.fp)]);
        assert_eq!(b.peers.list(), vec![lan(a.fp)]);
    }

    #[tokio::test]
    async fn a_lan_only_peer_cannot_change_the_account() {
        let w = World::default();
        let a = w.root("desk").await;
        let b = w.device("laptop").await;
        b.enter().await;
        a.approve(&b).await;
        let stranger = w.device("other").await;
        stranger.enter().await;
        a.sees(&stranger).await;
        b.sees(&stranger).await;
        a.lan_pair(&stranger);
        let before = a.saved();
        let msg = Members {
            approved: vec![(stranger.fp, "other".into())],
            revoked: vec![b.fp],
            ..Members::default()
        };
        a.account.receive(stranger.fp, msg).await;
        assert_eq!(a.saved(), before);
        assert!(a.peers.contains(&b.fp));
        assert_eq!(
            b.account.join_paired(&stranger.fp.device_id()),
            Err(NOT_PAIRED.to_owned())
        );
    }

    #[tokio::test]
    async fn a_device_the_server_drops_keeps_its_pin() {
        let w = World::default();
        let a = w.root("desk").await;
        let b = w.device("laptop").await;
        b.enter().await;
        a.approve(&b).await;
        w.list.lock().unwrap().retain(|d| d.0 != b.fp);
        let id = b.fp.device_id();
        a.until(|s| {
            s.devices
                .iter()
                .any(|d| d.id == id && !d.listed && d.member)
        })
        .await;
        assert!(a.peers.contains(&b.fp));
        b.until(|s| s.state == State::SignedOut).await;
        assert!(b.peers.contains(&a.fp));
        b.enter().await;
        a.sees(&b).await;
        a.trusts(&b, true).await;
    }

    #[tokio::test]
    async fn a_device_nobody_approved_can_be_removed_or_start_over() {
        let w = World::default();
        let a = w.root("desk").await;
        let b = w.device("laptop").await;
        b.enter().await;
        assert_eq!(b.account.add(&a.fp.device_id()), Err(NOT_MEMBER.to_owned()));
        a.sees(&b).await;
        a.account.remove(&b.fp.device_id()).await.unwrap();
        assert!(!b.listed() && !a.saved().group.dead(&b.fp));
        b.until(|s| s.state == State::SignedOut).await;
        b.enter().await;
        b.account.start_over().unwrap();
        assert!(b.account.status().joined && b.peers.list().is_empty());
        assert_eq!(
            a.account.remove(&"0".repeat(32)).await,
            Err(NOT_LISTED.to_owned())
        );
    }

    #[tokio::test]
    async fn an_approval_can_be_stopped_and_run_again() {
        let w = World::default();
        let a = w.root("desk").await;
        let b = w.device("laptop").await;
        b.enter().await;
        b.sees(&a).await;
        b.account.wait().unwrap();
        assert_eq!(b.account.wait(), Err(desk::RUNNING.to_owned()));
        assert_eq!(
            b.account.desk().answer(desk::Answer::Accept(true)),
            Err(desk::NOTHING.to_owned())
        );
        b.account.desk().cancel();
        assert_eq!(b.account.status().approval, Step::Idle);
        a.approve(&b).await;
        a.trusts(&b, true).await;
    }

    #[tokio::test]
    async fn a_wrong_code_trusts_nobody() {
        let w = World::default();
        let a = w.root("desk").await;
        let b = w.device("laptop").await;
        b.enter().await;
        a.sees(&b).await;
        b.sees(&a).await;
        b.account.wait().unwrap();
        a.account.add(&b.fp.device_id()).unwrap();
        a.until(|s| matches!(s.approval, Step::Typing { .. })).await;
        a.account
            .desk()
            .answer(desk::Answer::Code("12".into()))
            .unwrap();
        for d in [&a, &b] {
            let s = d.until(|s| matches!(s.approval, Step::Failed { .. })).await;
            let reason = "approval code wrong".to_owned();
            assert_eq!(s.approval, Step::Failed { reason });
            assert!(d.peers.list().is_empty());
        }
        assert!(!b.account.status().joined);
    }

    #[tokio::test]
    async fn an_account_with_none_of_the_old_devices_starts_clean() {
        let w = World::default();
        let a = w.root("desk").await;
        let b = w.device("laptop").await;
        b.enter().await;
        a.approve(&b).await;
        w.list.lock().unwrap().clear();
        b.until(|s| s.state == State::SignedOut).await;
        a.until(|s| s.state == State::SignedOut).await;
        b.enter().await;
        b.until(|s| s.devices.len() == 1 && s.joined).await;
        assert!(b.peers.list().is_empty());
    }

    struct Service {
        db: rusqlite::Connection,
        roots: Arc<WebPkiServerVerifier>,
        api: String,
        _relay: GoProcess,
        _server: GoProcess,
    }

    impl Service {
        fn start() -> Self {
            let exe = build_go("src-server");
            let at = exe.parent().unwrap();
            let allow = at.join("allow.txt");
            std::fs::write(&allow, "").unwrap();
            let (relay_process, relay) = start_go_relay(&["-allow".as_ref(), allow.as_ref()]);
            let cert = write_cert(at, "localhost");
            let google = r#"{"web":{"client_id":"c","client_secret":"s"}}"#;
            std::fs::write(at.join("google.json"), google).unwrap();
            let (web, api) = (free_port(), free_port());
            let server = std::process::Command::new(&exe)
                .current_dir(at)
                .args(["-web", &format!("127.0.0.1:{web}")])
                .args(["-api", &format!("127.0.0.1:{api}")])
                .args(["-origin", &format!("https://localhost:{web}")])
                .args(["-cert", "cert.pem", "-key", "key.pem"])
                .args(["-google", "google.json", "-db", "s.db"])
                .args(["-allow", "allow.txt", "-relay-addr", &relay.addr])
                .args(["-relay-pin", &relay.pin])
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap();
            let server = GoProcess(server);
            let up = || std::net::TcpStream::connect(("127.0.0.1", api)).is_ok();
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
            while !up() {
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(50));
            }
            let db = rusqlite::Connection::open(at.join("s.db")).unwrap();
            db.busy_timeout(Duration::from_secs(5)).unwrap();
            let one = "INSERT INTO accounts (id, google_sub, created) VALUES (1, 'x', 1)";
            db.execute(one, []).unwrap();
            let mut roots = RootCertStore::empty();
            roots.add(cert.der().clone()).unwrap();
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let roots = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider);
            Self {
                db,
                roots: roots.build().unwrap(),
                api: format!("localhost:{api}"),
                _relay: relay_process,
                _server: server,
            }
        }

        fn client(&self, id: &Identity) -> Client {
            Client::new(&self.api, id, self.roots.clone()).unwrap()
        }

        fn insert(&self, fp: &Fingerprint) {
            let row = "INSERT INTO devices (fp, account_id, name, created, last_seen) \
                       VALUES (?1, 1, 'new', 1, 1)";
            self.db.execute(row, [fp.hex()]).unwrap();
        }

        fn lists(&self, fp: &Fingerprint) -> bool {
            let row = "SELECT count(*) FROM devices WHERE fp = ?1";
            let found = self.db.query_row(row, [fp.hex()], |r| r.get::<_, i64>(0));
            found.unwrap() == 1
        }

        async fn drops(&self, fp: &Fingerprint) {
            for _ in 0..600 {
                if !self.lists(fp) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            panic!("still listed");
        }

        async fn bind(&self, fp: &Fingerprint) {
            self.insert(fp);
            let passer = Identity::generate();
            self.insert(&passer.fingerprint());
            let client = self.client(&passer);
            client.remove(&passer.fingerprint()).await.unwrap();
        }

        async fn device(&self, name: &'static str) -> Device {
            let id = Identity::generate();
            self.bind(&id.fingerprint()).await;
            let timing = Timing {
                refresh: Duration::from_millis(500),
                ..FAST
            };
            let client = self.client(&id);
            World::default().equip(name, id, client, real_net, timing)
        }
    }

    fn real_net(id: Identity, peers: &Peers, accept: Accept) -> Net {
        let id = Arc::new(id);
        let control = Arc::new(RelayControl::new(None));
        let links = Arc::new(RelayLinks::default());
        let (c, l, p) = (Arc::clone(&control), Arc::clone(&links), peers.clone());
        let me = Arc::clone(&id);
        tokio::spawn(async move {
            let cfg = Config::default();
            let connect = move |r: Relay, fps: Vec<Fingerprint>| {
                let me = Arc::clone(&me);
                async move { crate::transport::relay::connect(&r, &me, &fps, &cfg).await }
            };
            crate::transport::run_relay(&c, p, connect, l, accept, cfg).await;
        });
        Net {
            links,
            control,
            identity: id,
            limits: Limits::default(),
        }
    }

    impl Device {
        async fn send(&self, to: &Device, text: &str) -> bool {
            let own = self.fp.device_id();
            let (id, cfg) = (uuid::Uuid::new_v4(), Config::default());
            let sent = crate::sync::send_relay(
                &self.links,
                to.fp,
                &own,
                &self.tls,
                id,
                text.to_owned(),
                &cfg,
            );
            sent.await.is_ok()
        }

        async fn delivers(&self, to: &Device, text: &str) {
            for _ in 0..600 {
                if self.send(to, text).await {
                    let got = to.inbox.list();
                    assert!(got.iter().any(|i| i.text == text));
                    return;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            panic!("{text} never arrived");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "builds and runs the Go relay and account server"]
    async fn accounts_through_go_servers() {
        let service = Service::start();
        let a = service.device("desk").await;
        a.enter().await;
        a.until(|s| s.joined && s.relay).await;
        let b = service.device("laptop").await;
        b.enter().await;
        assert!(!b.send(&a, "too early").await);
        a.approve(&b).await;
        let c = service.device("phone").await;
        c.enter().await;
        b.approve(&c).await;
        for (x, y) in [(&a, &b), (&b, &a), (&a, &c), (&c, &a), (&b, &c), (&c, &b)] {
            x.trusts(y, true).await;
        }
        a.delivers(&c, "a to c").await;
        c.delivers(&a, "c to a").await;
        b.delivers(&c, "b to c").await;
        a.account.remove(&b.fp.device_id()).await.unwrap();
        a.trusts(&b, false).await;
        a.trusts(&c, false).await;
        for gone in [&b, &c] {
            service.drops(&gone.fp).await;
            gone.until(|s| s.state == State::SignedOut).await;
        }
        service.bind(&b.fp).await;
        let _ = b.account.sign_in().await;
        service.drops(&b.fp).await;
        assert!(!a.peers.contains(&b.fp));
        assert!(!b.send(&a, "too late").await);
        assert!(a.inbox.list().iter().all(|i| i.text == "c to a"));
    }
}
