use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};

use futures_util::FutureExt;
use pastevia_rich::Doc;

use tokio::time::timeout;
use uuid::Uuid;

use crate::autosync::AutoSync;
use crate::budget::{Budget, Charge, Space};
use crate::commands::RelayTry;
use crate::files::ReceivedFile;
use crate::history::{History, HistoryError, Row};
use crate::picture::{Mime, Picture};
use crate::protocol::{Body, Envelope, MAX_TEXT_BYTES, Members, Reason, chunks};
use crate::transport::gate::Gate;
use crate::transport::{
    Config, Delivery, Fingerprint, Link, Listener, Peers, RelayLinks, Tls, TransportError, WsLink,
    accept_stream, dial, greet, run_receiver,
};
use tokio::io::{AsyncRead, AsyncWrite, DuplexStream};
use tokio::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SendError {
    pub sent: bool,
    pub error: TransportError,
}

pub async fn send_once<L: Link>(
    link: &mut L,
    own_id: &str,
    id: Uuid,
    text: String,
    cfg: &Config,
) -> Result<(), SendError> {
    if text.len() > MAX_TEXT_BYTES {
        let error = TransportError::Rejected(Reason::TooLarge);
        return Err(SendError { sent: false, error });
    }
    send_body_once(link, own_id, id, Body::ClipboardSync { text }, cfg).await
}

async fn send_body_once<L: Link>(
    link: &mut L,
    own_id: &str,
    id: Uuid,
    body: Body,
    cfg: &Config,
) -> Result<(), SendError> {
    let before = |error| SendError { sent: false, error };
    let after = |error| SendError { sent: true, error };
    let mut seq = 0;
    greet(link, own_id, &mut seq, cfg.reply_timeout)
        .await
        .map_err(before)?;
    let sync = Envelope {
        message_id: id,
        origin_device_id: own_id.to_owned(),
        sequence: seq,
        body,
    };
    link.send(&sync).await.map_err(before)?;
    let reply = timeout(cfg.reply_timeout, link.recv())
        .await
        .map_err(|_| after(TransportError::Timeout))?
        .map_err(after)?;
    match reply.body {
        Body::Ack { message_id } if message_id == id => Ok(()),
        Body::Reject {
            message_id: Some(message_id),
            reason,
        } if message_id == id => Err(after(TransportError::Rejected(reason))),
        _ => Err(after(TransportError::Unexpected)),
    }
}

#[derive(Clone, Copy)]
pub struct Content<'a> {
    pub mime: Mime,
    pub bytes: &'a [u8],
}

impl<'a> From<&'a Picture> for Content<'a> {
    fn from(p: &'a Picture) -> Self {
        Self {
            mime: p.mime,
            bytes: &p.bytes,
        }
    }
}

impl Content<'_> {
    fn label(self) -> fn(SendError) -> &'static str {
        match self.mime {
            Mime::Rich => rich_label,
            Mime::File => file_label,
            Mime::Png | Mime::Jpeg => image_label,
        }
    }
}

pub async fn send_content_once<L: Link>(
    link: &mut L,
    own_id: &str,
    id: Uuid,
    content: impl Into<Content<'_>>,
    cfg: &Config,
) -> Result<(), SendError> {
    let after = |error| SendError { sent: true, error };
    let mut seq = 0;
    greet(link, own_id, &mut seq, cfg.reply_timeout)
        .await
        .map_err(|error| SendError { sent: false, error })?;
    let mut failed = None;
    let mut early = None;
    let mut sent_all = true;
    let Content { mime, bytes } = content.into();
    let all = chunks(own_id, seq, id, mime, bytes);
    for (i, e) in all.iter().enumerate() {
        if let Err(error) = link.send(e).await {
            failed = Some(error);
            break;
        }
        if cfg.chunk_pause.is_zero() {
            tokio::task::yield_now().await;
        } else {
            tokio::time::sleep(cfg.chunk_pause).await;
        }
        if let Some(r) = link.recv().now_or_never() {
            early = Some(r);
            sent_all = i + 1 == all.len();
            break;
        }
    }
    let reply = match early {
        Some(r) => Ok(r),
        None => timeout(cfg.reply_timeout, link.recv()).await,
    };
    let error = match (reply, failed) {
        (
            Ok(Ok(Envelope {
                body:
                    Body::Reject {
                        message_id: Some(m),
                        reason,
                    },
                ..
            })),
            _,
        ) if m == id => TransportError::Rejected(reason),
        (_, Some(error)) => error,
        (
            Ok(Ok(Envelope {
                body: Body::Ack { message_id },
                ..
            })),
            None,
        ) if message_id == id && sent_all => return Ok(()),
        (Ok(Ok(_)), None) => TransportError::Unexpected,
        (Ok(Err(error)), None) => error,
        (Err(_), None) => TransportError::Timeout,
    };
    Err(after(error))
}

pub fn image_label(e: SendError) -> &'static str {
    match e.error {
        TransportError::Rejected(Reason::TooLarge) => "device has no room for the image",
        TransportError::Rejected(Reason::UnsupportedMime | Reason::Malformed) => {
            "unsupported image"
        }
        TransportError::Rejected(Reason::UnsupportedType) => "device does not support images",
        _ => label(e),
    }
}

pub fn rich_label(e: SendError) -> &'static str {
    match e.error {
        TransportError::Rejected(Reason::TooLarge) => "device has no room for the text",
        TransportError::Rejected(Reason::UnsupportedMime | Reason::UnsupportedType) => NO_RICH_TEXT,
        TransportError::Rejected(Reason::Malformed) => "formatted text refused",
        _ => label(e),
    }
}

pub fn file_label(e: SendError) -> &'static str {
    match e.error {
        TransportError::Rejected(Reason::TooLarge) => "device has no room for the file",
        TransportError::Rejected(Reason::UnsupportedMime | Reason::UnsupportedType) => {
            "device does not support files"
        }
        TransportError::Rejected(Reason::Malformed) => "file refused",
        _ => label(e),
    }
}

pub fn label(e: SendError) -> &'static str {
    use TransportError::{Closed, Io, Refused, Rejected, Timeout, Untrusted};
    match (e.sent, e.error) {
        (_, Untrusted | Refused) => "device not trusted",
        (_, Rejected(Reason::TooLarge)) => "text exceeds 64 KiB",
        (false, Io | Timeout | Closed) => "device offline",
        (true, Io | Timeout | Closed) => "no reply from device",
        _ => "send failed",
    }
}

pub const INBOX_CAP: usize = 50;
pub const FAV_CAP: usize = 50;
pub const NO_ITEM: &str = "item not found";
pub const FAV_FULL: &str = "favorite limit";
pub const NO_RICH_TEXT: &str = "device does not support formatted text";
pub const HISTORY_FAILED: &str = "history unavailable";

#[derive(Clone, PartialEq, Eq, serde::Serialize)]
pub struct Incoming {
    pub id: u64,
    pub from: String,
    pub text: String,
    pub fav: bool,
    pub links: Option<Vec<String>>,
    #[serde(skip)]
    pub row: Option<i64>,
}

impl std::fmt::Debug for Incoming {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Incoming")
            .field("id", &self.id)
            .field("len", &self.text.len())
            .field("fav", &self.fav)
            .finish()
    }
}

pub struct Rich {
    pub text: String,
    pub links: Vec<String>,
    pub html: Option<String>,
    charge: Charge,
}

impl Rich {
    fn new(doc: &Doc, charge: Charge) -> Self {
        Self {
            text: doc.text(),
            links: doc.links(),
            html: doc.html(),
            charge,
        }
    }
}

pub(crate) type Slot = Mutex<Option<Arc<Rich>>>;

fn held(slot: &Slot) -> MutexGuard<'_, Option<Arc<Rich>>> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Entry {
    from_id: String,
    item: Incoming,
    slot: Arc<Slot>,
}

pub struct Inbox {
    cap: usize,
    inner: Mutex<(u64, VecDeque<Entry>)>,
    history: Mutex<(Option<History>, bool)>,
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn write_row(
    stored: &(Option<History>, bool),
    row: Option<i64>,
    write: impl FnOnce(&History, i64) -> Result<(), HistoryError>,
) -> Result<(), &'static str> {
    match (stored, row) {
        ((Some(h), true), Some(row)) => write(h, row).map_err(|_| HISTORY_FAILED),
        _ => Ok(()),
    }
}

fn next_out(q: &VecDeque<Entry>, incoming: &str) -> Option<usize> {
    let mut held = HashMap::from([(incoming, 1)]);
    for e in q.iter().filter(|e| !e.item.fav) {
        *held.entry(e.from_id.as_str()).or_insert(0) += 1;
    }
    let most = held.values().max()?;
    q.iter()
        .rposition(|e| !e.item.fav && held.get(e.from_id.as_str()) == Some(most))
}

impl Inbox {
    pub fn new(cap: usize) -> Self {
        Self {
            cap,
            inner: Mutex::new((0, VecDeque::new())),
            history: Mutex::new((None, false)),
        }
    }

    fn stored(&self) -> MutexGuard<'_, (Option<History>, bool)> {
        self.history.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn push(&self, from_id: &str, from: String, text: String) {
        self.store(from_id, from, text, None);
    }

    pub(crate) fn push_doc(
        &self,
        from_id: &str,
        from: &str,
        doc: &Doc,
        charge: Charge,
    ) -> Weak<Slot> {
        let rich = Rich::new(doc, charge);
        let text = &rich.text;
        let kept = text[..text.floor_char_boundary(MAX_TEXT_BYTES)].to_owned();
        self.store(from_id, from.to_owned(), kept, Some(rich))
    }

    fn store(&self, from_id: &str, from: String, text: String, rich: Option<Rich>) -> Weak<Slot> {
        let stored = self.stored();
        let history = stored.0.as_ref().filter(|_| stored.1);
        let row = history.and_then(|h| h.push(from_id, &from, &text, unix_now()).ok());
        let received = Row {
            id: row.unwrap_or_default(),
            from_id: from_id.to_owned(),
            from,
            text,
            fav: false,
        };
        self.remember(received, row, rich, history)
    }

    fn remember(
        &self,
        received: Row,
        row: Option<i64>,
        rich: Option<Rich>,
        history: Option<&History>,
    ) -> Weak<Slot> {
        let slot = Arc::new(Mutex::new(rich.map(Arc::new)));
        let weak = Arc::downgrade(&slot);
        let mut guard = self.items();
        let (next, q) = &mut *guard;
        *next += 1;
        while !received.fav
            && q.iter().filter(|e| !e.item.fav).count() >= self.cap
            && let Some(gone) = next_out(q, &received.from_id).and_then(|at| q.remove(at))
        {
            if let (Some(h), Some(row)) = (history, gone.item.row) {
                let _ = h.delete(row);
            }
        }
        let item = Incoming {
            id: *next,
            from: received.from,
            text: received.text,
            fav: received.fav,
            links: None,
            row,
        };
        q.push_front(Entry {
            from_id: received.from_id,
            item,
            slot,
        });
        weak
    }

    fn items(&self) -> MutexGuard<'_, (u64, VecDeque<Entry>)> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn remove(&self, id: u64) -> Result<(), &'static str> {
        let stored = self.stored();
        let mut guard = self.items();
        let q = &mut guard.1;
        let at = q.iter().position(|e| e.item.id == id).ok_or(NO_ITEM)?;
        write_row(&stored, q[at].item.row, History::delete)?;
        q.remove(at);
        Ok(())
    }

    pub fn favorite(&self, id: u64, on: bool) -> Result<(), &'static str> {
        let stored = self.stored();
        let mut guard = self.items();
        let q = &mut guard.1;
        let at = q.iter().position(|e| e.item.id == id).ok_or(NO_ITEM)?;
        if on && !q[at].item.fav && q.iter().filter(|e| e.item.fav).count() >= FAV_CAP {
            return Err(FAV_FULL);
        }
        write_row(&stored, q[at].item.row, |h, row| h.set_fav(row, on))?;
        q[at].item.fav = on;
        Ok(())
    }

    pub fn attach(&self, history: History, on: bool) {
        if on {
            for row in history
                .load(unix_now())
                .unwrap_or_default()
                .into_iter()
                .rev()
            {
                let id = row.id;
                self.remember(row, Some(id), None, Some(&history));
            }
        } else {
            let _ = history.clear();
        }
        *self.stored() = (Some(history), on);
    }

    pub fn set_history(&self, on: bool) -> Result<(), HistoryError> {
        let mut stored = self.stored();
        stored.1 = on;
        match &stored.0 {
            Some(h) if !on => h.clear(),
            None if on => Err(HistoryError),
            _ => Ok(()),
        }
    }

    pub fn set_history_days(&self, days: u8) -> Result<(), HistoryError> {
        self.stored()
            .0
            .as_mut()
            .map_or(Err(HistoryError), |h| h.set_days(days, unix_now()))
    }

    pub fn history_on(&self) -> bool {
        let stored = self.stored();
        stored.0.is_some() && stored.1
    }

    pub fn clear(&self) -> Result<(), HistoryError> {
        self.items().1.clear();
        self.stored().0.as_ref().map_or(Ok(()), History::clear)
    }

    pub fn list(&self) -> Vec<Incoming> {
        let items = self.items();
        let shown = items.1.iter().map(|e| match &*held(&e.slot) {
            Some(rich) => Incoming {
                id: e.item.id,
                from: e.item.from.clone(),
                text: rich.text.clone(),
                fav: e.item.fav,
                links: Some(rich.links.clone()),
                row: e.item.row,
            },
            None => e.item.clone(),
        });
        shown.collect()
    }

    pub fn rich(&self, id: u64) -> Result<Option<Arc<Rich>>, &'static str> {
        let items = self.items();
        let entry = items.1.iter().find(|e| e.item.id == id).ok_or(NO_ITEM)?;
        Ok(held(&entry.slot).clone())
    }
}

const PRUNE_EVERY: std::time::Duration = std::time::Duration::from_secs(60 * 60);

pub async fn prune_history(inbox: Arc<Inbox>) {
    loop {
        tokio::time::sleep(PRUNE_EVERY).await;
        if let Some(history) = &inbox.stored().0 {
            let _ = history.prune(unix_now());
        }
    }
}

pub const IMAGE_CAP: usize = 5;

#[derive(Clone, PartialEq, Eq, serde::Serialize)]
pub struct ImageInfo {
    pub id: u64,
    pub from: String,
    pub mime: Mime,
    pub size: u64,
    pub width: u32,
    pub height: u32,
}

impl std::fmt::Debug for ImageInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImageInfo")
            .field("id", &self.id)
            .field("mime", &self.mime)
            .field("size", &self.size)
            .finish()
    }
}

pub const FILE_TTL: std::time::Duration = std::time::Duration::from_secs(600);
pub const SAVE_BUSY: &str = "a save dialog is already open";

#[derive(Clone, PartialEq, Eq, serde::Serialize)]
pub struct FileInfo {
    pub id: u64,
    pub from: String,
    pub name: String,
    pub size: u64,
}

impl std::fmt::Debug for FileInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileInfo")
            .field("id", &self.id)
            .field("size", &self.size)
            .finish()
    }
}

struct HeldFile {
    info: FileInfo,
    file: Arc<ReceivedFile>,
    charge: Charge,
    open: bool,
    gone: bool,
}

pub struct Saving {
    images: Arc<Images>,
    id: u64,
    file: Arc<ReceivedFile>,
    done: bool,
}

impl Saving {
    pub fn name(&self) -> &str {
        &self.file.name
    }

    pub fn content(&self) -> &[u8] {
        self.file.content()
    }

    pub fn done(mut self) {
        self.done = true;
    }
}

impl Drop for Saving {
    fn drop(&mut self) {
        let mut items = self.images.items();
        items.1.retain_mut(|h| match &mut h.kept {
            Kept::File(f) if f.info.id == self.id => {
                f.open = false;
                !(self.done || f.gone)
            }
            _ => true,
        });
    }
}

enum Kept {
    File(HeldFile),
    Image(ImageInfo, Picture, Charge),
    Rich(Weak<Slot>),
}

struct Held {
    peer: Fingerprint,
    kept: Kept,
}

impl Held {
    fn image(&self) -> Option<(&ImageInfo, &Picture)> {
        match &self.kept {
            Kept::Image(info, picture, _) => Some((info, picture)),
            Kept::Rich(_) | Kept::File(_) => None,
        }
    }

    fn file(&self) -> Option<&HeldFile> {
        match &self.kept {
            Kept::File(f) if !f.gone => Some(f),
            _ => None,
        }
    }

    fn evictable(&self, peer: Fingerprint) -> bool {
        self.peer == peer && !matches!(self.kept, Kept::File(_))
    }

    fn size(&self) -> u64 {
        match &self.kept {
            Kept::Image(_, _, charge) => charge.size(),
            Kept::File(f) => f.charge.size(),
            Kept::Rich(slot) => slot
                .upgrade()
                .and_then(|s| held(&s).as_ref().map(|r| r.charge.size()))
                .unwrap_or(0),
        }
    }
}

pub struct Images {
    cap: usize,
    inner: Mutex<(u64, VecDeque<Held>)>,
}

fn drop_oldest(items: &mut VecDeque<Held>, which: impl Fn(&Held) -> bool) -> bool {
    let oldest = items.iter().rposition(which);
    let Some(dropped) = oldest.and_then(|at| items.remove(at)) else {
        return false;
    };
    if let Kept::Rich(slot) = dropped.kept
        && let Some(slot) = slot.upgrade()
    {
        held(&slot).take();
    }
    true
}

fn drop_files(items: &mut VecDeque<Held>, which: impl Fn(&HeldFile) -> bool) -> bool {
    let mut found = false;
    items.retain_mut(|h| match &mut h.kept {
        Kept::File(f) if !f.gone && which(f) => {
            found = true;
            f.gone = true;
            f.open
        }
        _ => true,
    });
    found
}

impl Images {
    pub fn new(cap: usize) -> Self {
        Self {
            cap,
            inner: Mutex::new((0, VecDeque::new())),
        }
    }

    fn items(&self) -> MutexGuard<'_, (u64, VecDeque<Held>)> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn reserve(
        &self,
        budget: &Arc<Budget>,
        peer: Fingerprint,
        mime: Mime,
        size: u64,
    ) -> Option<Charge> {
        let mut items = self.items();
        let is_file = mime == Mime::File;
        if is_file && budget.has_file(peer) {
            return None;
        }
        items.1.retain(|h| h.image().is_some() || h.size() > 0);
        let own = items.1.iter().filter(|h| h.evictable(peer));
        let held: u64 = own.map(Held::size).sum();
        if budget.short(peer, size) > held {
            return None;
        }
        loop {
            let charge = if is_file {
                budget.charge_file(peer, size)
            } else {
                budget.charge(peer, size)
            };
            if charge.is_some() || !drop_oldest(&mut items.1, |h| h.evictable(peer)) {
                return charge;
            }
        }
    }

    pub fn push(&self, peer: Fingerprint, from: String, picture: Picture, charge: Charge) {
        let mut items = self.items();
        items.0 += 1;
        let info = ImageInfo {
            id: items.0,
            from,
            mime: picture.mime,
            size: picture.bytes.len() as u64,
            width: picture.width,
            height: picture.height,
        };
        let kept = Kept::Image(info, picture, charge);
        self.keep(&mut items.1, Held { peer, kept });
    }

    fn push_rich(&self, peer: Fingerprint, slot: Weak<Slot>) {
        let kept = Kept::Rich(slot);
        self.keep(&mut self.items().1, Held { peer, kept });
    }

    pub fn push_file(
        &self,
        peer: Fingerprint,
        from: String,
        file: ReceivedFile,
        charge: Charge,
    ) -> u64 {
        let mut items = self.items();
        items.0 += 1;
        let id = items.0;
        let info = FileInfo {
            id,
            from,
            name: file.name.clone(),
            size: file.content().len() as u64,
        };
        let kept = Kept::File(HeldFile {
            info,
            file: Arc::new(file),
            charge,
            open: false,
            gone: false,
        });
        items.1.push_front(Held { peer, kept });
        id
    }

    pub fn files(&self) -> Vec<FileInfo> {
        let items = self.items();
        let files = items.1.iter().filter_map(Held::file);
        files.map(|f| f.info.clone()).collect()
    }

    fn drop_file(&self, id: u64) -> bool {
        drop_files(&mut self.items().1, |f| f.info.id == id)
    }

    pub fn remove_file(&self, id: u64) -> Result<(), &'static str> {
        self.drop_file(id).then_some(()).ok_or(NO_ITEM)
    }

    pub fn expire(&self, id: u64) {
        self.drop_file(id);
    }

    pub fn begin_save(self: &Arc<Self>, id: u64) -> Result<Saving, &'static str> {
        let mut items = self.items();
        let is_open = |h: &Held| matches!(&h.kept, Kept::File(f) if f.open);
        if items.1.iter().any(is_open) {
            return Err(SAVE_BUSY);
        }
        let found = items.1.iter_mut().find_map(|h| match &mut h.kept {
            Kept::File(f) if f.info.id == id => Some(f),
            _ => None,
        });
        let held = found.ok_or(NO_ITEM)?;
        held.open = true;
        Ok(Saving {
            images: Arc::clone(self),
            id,
            file: Arc::clone(&held.file),
            done: false,
        })
    }

    fn keep(&self, items: &mut VecDeque<Held>, new: Held) {
        let (peer, kind) = (new.peer, std::mem::discriminant(&new.kept));
        let alike = |h: &Held| h.peer == peer && std::mem::discriminant(&h.kept) == kind;
        items.push_front(new);
        if items.iter().filter(|h| alike(h)).count() > self.cap {
            drop_oldest(items, alike);
        }
    }

    pub fn list(&self) -> Vec<ImageInfo> {
        let items = self.items();
        let images = items.1.iter().filter_map(Held::image);
        images.map(|(info, _)| info.clone()).collect()
    }

    pub fn get(&self, id: u64) -> Result<Picture, &'static str> {
        self.items()
            .1
            .iter()
            .filter_map(Held::image)
            .find(|(info, _)| info.id == id)
            .map(|(_, picture)| picture.clone())
            .ok_or(NO_ITEM)
    }

    pub fn remove(&self, id: u64) -> Result<(), &'static str> {
        let mut items = self.items();
        let before = items.1.len();
        items
            .1
            .retain(|h| h.image().is_none_or(|(info, _)| info.id != id));
        if items.1.len() == before {
            return Err(NO_ITEM);
        }
        Ok(())
    }

    pub fn clear(&self) {
        let mut items = self.items();
        items.1.retain(|h| h.image().is_none());
        drop_files(&mut items.1, |_| true);
    }
}

pub const SEEN_CAP: usize = 64;

pub struct Seen {
    cap: usize,
    ids: VecDeque<Uuid>,
}

impl Seen {
    pub fn new(cap: usize) -> Self {
        Self {
            cap,
            ids: VecDeque::new(),
        }
    }

    pub fn contains(&self, id: Uuid) -> bool {
        self.ids.contains(&id)
    }

    pub fn insert(&mut self, id: Uuid) -> bool {
        if self.contains(id) {
            return false;
        }
        if self.ids.len() >= self.cap {
            self.ids.pop_front();
        }
        self.ids.push_back(id);
        true
    }
}

pub type Writer = Box<dyn Fn(&str, &str) + Send + Sync>;

pub fn serial_writer(
    claim: impl Fn(&str, &str) -> bool + Send + 'static,
    write: impl Fn(&str) + Send + 'static,
) -> Writer {
    let newest = Arc::new(Mutex::new(None::<(String, String)>));
    let (wake, woken) = std::sync::mpsc::sync_channel::<()>(1);
    let slot = Arc::clone(&newest);
    std::thread::spawn(move || {
        for () in woken {
            let next = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some((from_id, text)) = next
                && claim(&from_id, &text)
            {
                write(&text);
            }
        }
    });
    Box::new(move |from_id, text| {
        *newest.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((from_id.to_owned(), text.to_owned()));
        let _ = wake.try_send(());
    })
}

pub struct Sink {
    seen: Mutex<Seen>,
    pub inbox: Arc<Inbox>,
    pub images: Arc<Images>,
    pub autosync: Arc<AutoSync>,
    pub budget: Arc<Budget>,
    write: Writer,
    members: OnceLock<OnMembers>,
}

pub type OnMembers = Box<dyn Fn(Fingerprint, Members) + Send + Sync>;

impl Sink {
    pub fn new(
        inbox: Arc<Inbox>,
        images: Arc<Images>,
        autosync: Arc<AutoSync>,
        write: Writer,
    ) -> Self {
        Self {
            seen: Mutex::new(Seen::new(SEEN_CAP)),
            inbox,
            images,
            autosync,
            budget: Arc::default(),
            write,
            members: OnceLock::new(),
        }
    }

    pub fn on_members(&self, run: OnMembers) {
        let _ = self.members.set(run);
    }

    fn space(&self, peer: Fingerprint, id: Uuid, mime: Mime, size: u64) -> Space {
        if mime == Mime::File && !cfg!(windows) {
            return Space::Unsupported;
        }
        let seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if seen.contains(id) {
            return Space::Duplicate;
        }
        drop(seen);
        self.budget.drop_dead_transfer(peer, id);
        self.images.reserve(&self.budget, peer, mime, size).into()
    }

    pub fn accept_image(
        &self,
        peer: Fingerprint,
        from_name: &str,
        id: Uuid,
        picture: Picture,
        charge: Charge,
    ) {
        let fresh = self
            .seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id);
        if fresh {
            self.images
                .push(peer, from_name.to_owned(), picture, charge);
        }
    }

    pub fn accept_rich(
        &self,
        peer: Fingerprint,
        from_name: &str,
        id: Uuid,
        doc: Doc,
        charge: Charge,
    ) {
        let fresh = self
            .seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id);
        if fresh {
            let slot = self
                .inbox
                .push_doc(&peer.device_id(), from_name, &doc, charge);
            self.images.push_rich(peer, slot);
        }
    }

    pub fn accept_file(
        &self,
        peer: Fingerprint,
        from_name: &str,
        id: Uuid,
        file: ReceivedFile,
        charge: Charge,
    ) {
        let fresh = self
            .seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id);
        if fresh {
            let held = self
                .images
                .push_file(peer, from_name.to_owned(), file, charge);
            let images = Arc::clone(&self.images);
            tokio::spawn(async move {
                tokio::time::sleep(FILE_TTL).await;
                images.expire(held);
            });
        }
    }

    pub fn accept(&self, from_name: &str, from_id: &str, id: Uuid, text: String) {
        let mut one_at_a_time = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if !one_at_a_time.insert(id) {
            return;
        }
        if self.autosync.incoming(from_id, &text) {
            (self.write)(from_id, &text);
        }
        drop(one_at_a_time);
        self.inbox.push(from_id, from_name.to_owned(), text);
    }
}

pub async fn serve(listener: Listener, own_id: String, peers: Peers, sink: Arc<Sink>, cfg: Config) {
    loop {
        let Ok(link) = listener.accept(&own_id, &cfg).await else {
            continue;
        };
        receive(link, own_id.clone(), &peers, Arc::clone(&sink), cfg);
    }
}

pub fn relay_acceptor(
    own_id: String,
    tls: Arc<Tls>,
    peers: Peers,
    sink: Arc<Sink>,
    cfg: Config,
) -> impl Fn(Fingerprint, DuplexStream) + Send + Sync + 'static {
    let gate = Gate::default();
    move |from, io| {
        let Some(pass) = gate.enter(from) else {
            return;
        };
        let (own_id, tls, peers, sink) = (
            own_id.clone(),
            Arc::clone(&tls),
            peers.clone(),
            Arc::clone(&sink),
        );
        tokio::spawn(async move {
            let handshake = accept_stream(io, &own_id, &tls);
            if let Ok(link) = pass.run(cfg.relay_timeout, handshake).await {
                receive(link, own_id, &peers, sink, cfg);
            }
        });
    }
}

pub fn receive<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    link: WsLink<S>,
    own_id: String,
    peers: &Peers,
    sink: Arc<Sink>,
    cfg: Config,
) {
    let fp = link.peer_fingerprint();
    let Some(slot) = sink.budget.link(fp) else {
        return;
    };
    let from_id = fp.device_id();
    let from = peers
        .list()
        .into_iter()
        .find(|p| p.fingerprint == fp)
        .map_or_else(|| from_id[..8].to_owned(), |p| p.name);
    let (tx, mut rx) = mpsc::channel(1);
    let store = Arc::clone(&sink);
    let reserve = move |id, mime, size| store.space(fp, id, mime, size);
    tokio::spawn(async move {
        while let Some(delivery) = rx.recv().await {
            match delivery {
                Delivery::Members(msg) => {
                    if let Some(run) = sink.members.get() {
                        run(fp, msg);
                    }
                }
                Delivery::Text { id, text } => sink.accept(&from, &from_id, id, text),
                Delivery::Image {
                    id,
                    picture,
                    charge,
                } => sink.accept_image(fp, &from, id, picture, charge),
                Delivery::Rich { id, doc, charge } => sink.accept_rich(fp, &from, id, doc, charge),
                Delivery::File { id, file, charge } => {
                    sink.accept_file(fp, &from, id, file, charge)
                }
            }
        }
    });
    tokio::spawn(async move {
        run_receiver(link, &own_id, &cfg, reserve, tx).await;
        drop(slot);
    });
}

fn relay_outcome(
    links: &RelayLinks,
    peer: Fingerprint,
    sent: Result<(), SendError>,
    label: fn(SendError) -> &'static str,
) -> Result<(), RelayTry> {
    match sent {
        Ok(()) => Ok(()),
        Err(e)
            if matches!(
                e.error,
                TransportError::Rejected(_) | TransportError::Untrusted | TransportError::Refused
            ) =>
        {
            Err(RelayTry::Final(label(e)))
        }
        Err(_) if links.take_nack(&peer) == Some(1) => Err(RelayTry::Final("device offline")),
        Err(_) => Err(RelayTry::Retry),
    }
}

const RELAY_PAUSE: std::time::Duration = std::time::Duration::from_millis(5);

fn relay_config(cfg: &Config) -> Config {
    Config {
        chunk_pause: RELAY_PAUSE,
        ..*cfg
    }
}

const CLOSE_LIMIT: std::time::Duration = std::time::Duration::from_secs(1);

async fn hang_up(mut link: WsLink<DuplexStream>) {
    let _ = timeout(CLOSE_LIMIT, link.close()).await;
}

async fn relay_link(
    links: &RelayLinks,
    peer: Fingerprint,
    own_id: &str,
    tls: &Tls,
    cfg: &Config,
) -> Result<WsLink<DuplexStream>, SendError> {
    links.take_nack(&peer);
    let link = links
        .dial(peer, own_id, tls, cfg)
        .await
        .map_err(|error| SendError { sent: false, error })?;
    if link.peer_fingerprint() == peer {
        Ok(link)
    } else {
        Err(SendError {
            sent: false,
            error: TransportError::Untrusted,
        })
    }
}

pub async fn send_relay(
    links: &RelayLinks,
    peer: Fingerprint,
    own_id: &str,
    tls: &Tls,
    id: Uuid,
    text: String,
    cfg: &Config,
) -> Result<(), RelayTry> {
    let sent = match relay_link(links, peer, own_id, tls, cfg).await {
        Ok(mut link) => {
            let sent = send_once(&mut link, own_id, id, text, cfg).await;
            hang_up(link).await;
            sent
        }
        Err(e) => Err(e),
    };
    relay_outcome(links, peer, sent, label)
}

pub async fn send_members_relay(
    links: &RelayLinks,
    peer: Fingerprint,
    own_id: &str,
    tls: &Tls,
    msg: Members,
    cfg: &Config,
) -> Result<(), RelayTry> {
    let sent = match relay_link(links, peer, own_id, tls, cfg).await {
        Ok(mut link) => {
            let body = Body::Members(msg);
            let sent = send_body_once(&mut link, own_id, Uuid::new_v4(), body, cfg).await;
            hang_up(link).await;
            sent
        }
        Err(e) => Err(e),
    };
    relay_outcome(links, peer, sent, label)
}

pub async fn send_members_to(
    addr: SocketAddr,
    expected: Fingerprint,
    own_id: &str,
    tls: &Tls,
    msg: Members,
    cfg: &Config,
) -> Result<(), &'static str> {
    let mut link = dial_expected(addr, expected, own_id, tls, cfg).await?;
    send_body_once(&mut link, own_id, Uuid::new_v4(), Body::Members(msg), cfg)
        .await
        .map_err(label)
}

pub async fn send_content_relay(
    links: &RelayLinks,
    peer: Fingerprint,
    own_id: &str,
    tls: &Tls,
    id: Uuid,
    content: impl Into<Content<'_>>,
    cfg: &Config,
) -> Result<(), RelayTry> {
    let content = content.into();
    let sent = match relay_link(links, peer, own_id, tls, cfg).await {
        Ok(mut link) => {
            let cfg = relay_config(cfg);
            let sent = send_content_once(&mut link, own_id, id, content, &cfg).await;
            hang_up(link).await;
            sent
        }
        Err(e) => Err(e),
    };
    relay_outcome(links, peer, sent, content.label())
}

async fn dial_expected(
    addr: SocketAddr,
    expected: Fingerprint,
    own_id: &str,
    tls: &Tls,
    cfg: &Config,
) -> Result<WsLink, &'static str> {
    match dial(addr, own_id, tls, cfg).await {
        Ok(link) if link.peer_fingerprint() == expected => Ok(link),
        Ok(_) | Err(TransportError::Untrusted) => Err("device offline"),
        Err(error) => Err(label(SendError { sent: false, error })),
    }
}

pub async fn send_to(
    addr: SocketAddr,
    expected: Fingerprint,
    own_id: &str,
    tls: &Tls,
    id: Uuid,
    text: String,
    cfg: &Config,
) -> Result<(), &'static str> {
    let mut link = dial_expected(addr, expected, own_id, tls, cfg).await?;
    send_once(&mut link, own_id, id, text, cfg)
        .await
        .map_err(label)
}

pub async fn send_content_to(
    addr: SocketAddr,
    expected: Fingerprint,
    own_id: &str,
    tls: &Tls,
    id: Uuid,
    content: impl Into<Content<'_>>,
    cfg: &Config,
) -> Result<(), &'static str> {
    let mut link = dial_expected(addr, expected, own_id, tls, cfg).await?;
    let content = content.into();
    send_content_once(&mut link, own_id, id, content, cfg)
        .await
        .map_err(content.label())
}

#[cfg(test)]
fn recording(on: bool) -> (Sink, Arc<Mutex<Vec<String>>>) {
    let writes: Arc<Mutex<Vec<String>>> = Arc::default();
    let w = Arc::clone(&writes);
    let autosync = Arc::new(AutoSync::new());
    autosync.set_on(on);
    let sink = Sink::new(
        Arc::new(Inbox::new(INBOX_CAP)),
        Arc::new(Images::new(IMAGE_CAP)),
        autosync,
        Box::new(move |_: &str, t: &str| w.lock().unwrap().push(t.to_owned())),
    );
    (sink, writes)
}

#[cfg(test)]
pub(crate) mod net_tests {
    use super::*;
    use crate::clipboard::SAMPLES;
    use crate::transport::{Identity, Peer};
    use std::time::Duration;

    fn peers_with(list: &[(&Identity, &str)]) -> Peers {
        let d = std::env::temp_dir().join(format!("pastevia-sync-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        let peers = Peers::load(d.join("peers.json")).unwrap();
        for (id, name) in list {
            peers
                .add(Peer {
                    fingerprint: id.fingerprint(),
                    name: (*name).to_owned(),
                    kind: crate::transport::Kind::App,
                    origin: crate::transport::Origin::Lan,
                })
                .unwrap();
        }
        peers
    }

    fn local() -> SocketAddr {
        "127.0.0.1:0".parse().unwrap()
    }

    async fn receiver_with(a: &Identity, b: &Identity, sink: Arc<Sink>) -> (SocketAddr, Peers) {
        let pb = peers_with(&[(a, "PC-A")]);
        let listener = Listener::bind(local(), &Tls::pinned(b, pb.clone()))
            .await
            .unwrap();
        let addr = listener.local_addr();
        tokio::spawn(serve(
            listener,
            b.device_id(),
            pb.clone(),
            sink,
            Config::default(),
        ));
        (addr, pb)
    }

    async fn receiver(a: &Identity, b: &Identity) -> (SocketAddr, Arc<Inbox>, Peers) {
        let (sink, _) = recording(false);
        let inbox = Arc::clone(&sink.inbox);
        let (addr, pb) = receiver_with(a, b, Arc::new(sink)).await;
        (addr, inbox, pb)
    }

    #[tokio::test]
    async fn members_reach_the_account_over_lan() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (sink, _) = recording(false);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        sink.on_members(Box::new(move |from, msg| {
            let _ = tx.send((from, msg));
        }));
        let inbox = Arc::clone(&sink.inbox);
        let (addr, _) = receiver_with(&a, &b, Arc::new(sink)).await;
        let tls = Tls::pinned(&a, peers_with(&[(&b, "PC-B")]));
        let msg = Members {
            revoked: vec![Fingerprint([7; 32])],
            ..Members::default()
        };
        let cfg = Config::default();
        let (own, to) = (a.device_id(), b.fingerprint());
        let sent = send_members_to(addr, to, &own, &tls, msg.clone(), &cfg).await;
        assert_eq!(sent, Ok(()));
        assert_eq!(rx.recv().await, Some((a.fingerprint(), msg)));
        assert!(inbox.list().is_empty());
    }

    #[tokio::test]
    async fn members_are_dropped_without_an_account() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (addr, inbox, _) = receiver(&a, &b).await;
        let tls = Tls::pinned(&a, peers_with(&[(&b, "PC-B")]));
        let cfg = Config::default();
        let (own, to) = (a.device_id(), b.fingerprint());
        let sent = send_members_to(addr, to, &own, &tls, Members::default(), &cfg).await;
        assert_eq!(sent, Ok(()));
        assert!(inbox.list().is_empty());
    }

    #[tokio::test]
    async fn aborted_serve_refuses_connections() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let pb = peers_with(&[(&a, "PC-A")]);
        let listener = Listener::bind(local(), &Tls::pinned(&b, pb.clone()))
            .await
            .unwrap();
        let addr = listener.local_addr();
        let (sink, _) = recording(false);
        let h = tokio::spawn(serve(
            listener,
            b.device_id(),
            pb,
            Arc::new(sink),
            Config::default(),
        ));
        assert!(tokio::net::TcpStream::connect(addr).await.is_ok());
        h.abort();
        let _ = h.await;
        assert!(tokio::net::TcpStream::connect(addr).await.is_err());
    }

    async fn send_x(a: &Identity, b: &Identity, addr: SocketAddr, text: &str) {
        let ta = Tls::pinned(a, peers_with(&[(b, "PC-B")]));
        let r = send_to(
            addr,
            b.fingerprint(),
            &a.device_id(),
            &ta,
            Uuid::new_v4(),
            text.to_owned(),
            &Config::default(),
        )
        .await;
        assert_eq!(r, Ok(()));
    }

    async fn send_with_id(a: &Identity, b: &Identity, addr: SocketAddr, id: Uuid, text: &str) {
        let ta = Tls::pinned(a, peers_with(&[(b, "PC-B")]));
        let r = send_to(
            addr,
            b.fingerprint(),
            &a.device_id(),
            &ta,
            id,
            text.to_owned(),
            &Config::default(),
        )
        .await;
        assert_eq!(r, Ok(()));
    }

    async fn hybrid_dedup(same_id: bool) -> usize {
        use crate::commands::{Route, SEND_LIMIT, send_hybrid};
        use crate::transport::relay::tests::{node, up, wire};
        let (a, b) = (Identity::generate(), Identity::generate());
        let (a_id, b_fp) = (a.device_id(), b.fingerprint());
        let (sink, _) = recording(false);
        let sink = Arc::new(sink);
        let (addr, pb) = receiver_with(&a, &b, Arc::clone(&sink)).await;
        let (ia, ib, _w) = wire(&a, &b);
        let cfg = Config::default();
        let links_b = Arc::new(crate::transport::RelayLinks::default());
        let accept = relay_acceptor(
            b.device_id(),
            Arc::new(Tls::pinned(&b, pb.clone())),
            pb.clone(),
            Arc::clone(&sink),
            cfg,
        );
        let l = Arc::clone(&links_b);
        tokio::spawn(
            async move { crate::transport::relay::run_session(ib, l, pb, accept, &cfg).await },
        );
        let na = node(a, &b, ia, cfg);
        up(&na.links).await;
        up(&links_b).await;
        let msg = Uuid::new_v4();
        let relay_id = if same_id { msg } else { Uuid::new_v4() };
        let tls = &na.tls;
        let r = send_hybrid(
            &[addr],
            SEND_LIMIT,
            |x| {
                let a_id = a_id.clone();
                async move {
                    send_to(x, b_fp, &a_id, tls, msg, "dup?".into(), &cfg).await?;
                    Err("no reply from device")
                }
            },
            Some(|| send_relay(&na.links, b_fp, &a_id, tls, relay_id, "dup?".into(), &cfg)),
        )
        .await;
        assert_eq!(r, Ok(Route::Relay));
        newest(&sink.inbox, "dup?").await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        sink.inbox.list().len()
    }

    #[tokio::test]
    async fn lan_ack_lost_then_relay_is_received_once() {
        assert_eq!(hybrid_dedup(true).await, 1);
    }

    #[tokio::test]
    async fn fresh_id_on_relay_is_received_twice() {
        assert_eq!(hybrid_dedup(false).await, 2);
    }

    async fn relay_text(nack: Option<u8>, to_other: bool, text: String) -> Result<(), RelayTry> {
        use crate::transport::relay::tests::pair_nodes;
        let (a, b, w) = pair_nodes(Config::default()).await;
        *w.nack_a.lock().unwrap() = nack;
        let target = if to_other {
            Identity::generate().fingerprint()
        } else {
            b.id.fingerprint()
        };
        let cfg = Config::default();
        send_relay(
            &a.links,
            target,
            &a.id.device_id(),
            &a.tls,
            Uuid::new_v4(),
            text,
            &cfg,
        )
        .await
    }

    #[tokio::test]
    async fn relay_text_is_delivered() {
        assert_eq!(relay_text(None, false, "hi".into()).await, Ok(()));
    }

    #[tokio::test]
    async fn relay_nack1_is_final_offline() {
        assert_eq!(
            relay_text(Some(1), false, "hi".into()).await,
            Err(RelayTry::Final("device offline"))
        );
    }

    #[tokio::test]
    async fn relay_nack2_is_retry() {
        assert_eq!(
            relay_text(Some(2), false, "hi".into()).await,
            Err(RelayTry::Retry)
        );
    }

    #[tokio::test]
    async fn relay_too_large_is_final() {
        assert_eq!(
            relay_text(None, false, "a".repeat(65537)).await,
            Err(RelayTry::Final("text exceeds 64 KiB"))
        );
    }

    #[tokio::test]
    async fn reply_from_another_device_is_ignored() {
        assert_eq!(
            relay_text(None, true, "hi".into()).await,
            Err(RelayTry::Retry)
        );
    }

    #[tokio::test]
    async fn relay_without_session_is_retry() {
        let a = Identity::generate();
        let tls = Tls::pinned(&a, peers_with(&[]));
        let r = send_relay(
            &crate::transport::RelayLinks::default(),
            Identity::generate().fingerprint(),
            &a.device_id(),
            &tls,
            Uuid::new_v4(),
            "hi".into(),
            &Config::default(),
        )
        .await;
        assert_eq!(r, Err(RelayTry::Retry));
    }

    #[tokio::test]
    async fn relay_image_is_delivered() {
        use crate::transport::relay::tests::pair_nodes;
        let (a, b, _w) = pair_nodes(Config::default()).await;
        let cfg = Config::default();
        let p = Picture::from_rgba(2, 2, &[9; 16]).unwrap();
        let send = |p: Picture| {
            let (a, b) = (&a, &b);
            async move {
                send_content_relay(
                    &a.links,
                    b.id.fingerprint(),
                    &a.id.device_id(),
                    &a.tls,
                    Uuid::new_v4(),
                    &p,
                    &cfg,
                )
                .await
            }
        };
        assert_eq!(send(p).await, Ok(()));
    }

    pub(crate) struct GoProcess(pub(crate) std::process::Child);

    impl Drop for GoProcess {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    pub(crate) fn build_go(module: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("pastevia-go-{module}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join(format!("{module}.exe"));
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join(module);
        let built = std::process::Command::new("go")
            .args(["build", "-o"])
            .arg(&exe)
            .arg(".")
            .current_dir(src)
            .status()
            .unwrap();
        assert!(built.success());
        exe
    }

    pub(crate) fn write_cert(dir: &std::path::Path, host: &str) -> rcgen::Certificate {
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
        let mut params = rcgen::CertificateParams::new(vec![host.to_owned()]).unwrap();
        params.is_ca = rcgen::IsCa::ExplicitNoCa;
        let cert = params.self_signed(&key).unwrap();
        std::fs::write(dir.join("cert.pem"), pem("CERTIFICATE", cert.der())).unwrap();
        std::fs::write(
            dir.join("key.pem"),
            pem("PRIVATE KEY", &key.serialize_der()),
        )
        .unwrap();
        cert
    }

    pub(crate) fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    pub(crate) fn start_go_relay(more: &[&std::ffi::OsStr]) -> (GoProcess, crate::settings::Relay) {
        let exe = build_go("relay");
        let dir = exe.parent().unwrap();
        let cert = write_cert(dir, "relay.test");
        let addr = format!("127.0.0.1:{}", free_port());
        let child = std::process::Command::new(&exe)
            .args(["-addr", &addr, "-cert"])
            .arg(dir.join("cert.pem"))
            .arg("-key")
            .arg(dir.join("key.pem"))
            .args(more)
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pin = crate::transport::relay::tests::hex(&Fingerprint::of(cert.der()).0);
        (
            GoProcess(child),
            crate::settings::relay_input(&addr, &pin).unwrap(),
        )
    }

    fn pem(label: &str, der: &[u8]) -> String {
        use base64::Engine;
        let b64 = base64::engine::general_purpose::STANDARD.encode(der);
        let lines: Vec<&str> = b64
            .as_bytes()
            .chunks(64)
            .map(|c| std::str::from_utf8(c).unwrap())
            .collect();
        format!(
            "-----BEGIN {label}-----
{}
-----END {label}-----
",
            lines.join(
                "
"
            )
        )
    }

    struct RelayNode {
        id: Arc<Identity>,
        tls: Tls,
        sink: Arc<Sink>,
        links: Arc<crate::transport::RelayLinks>,
        _control: Arc<crate::transport::RelayControl>,
    }

    fn relay_node(
        id: Arc<Identity>,
        other: &Identity,
        relay: &crate::settings::Relay,
    ) -> RelayNode {
        let peers = peers_with(&[(other, "PEER")]);
        let (sink, _) = recording(false);
        let sink = Arc::new(sink);
        let links = Arc::new(crate::transport::RelayLinks::default());
        let control = Arc::new(crate::transport::RelayControl::new(Some(relay.clone())));
        let cfg = Config::default();
        let accept = relay_acceptor(
            id.device_id(),
            Arc::new(Tls::pinned(&id, peers.clone())),
            peers.clone(),
            Arc::clone(&sink),
            cfg,
        );
        let identity = Arc::clone(&id);
        let (c, l, p) = (Arc::clone(&control), Arc::clone(&links), peers.clone());
        tokio::spawn(async move {
            let connect = move |r: crate::settings::Relay, fps: Vec<Fingerprint>| {
                let identity = Arc::clone(&identity);
                async move { crate::transport::relay::connect(&r, &identity, &fps, &cfg).await }
            };
            crate::transport::run_relay(&c, p, connect, l, accept, cfg).await;
        });
        RelayNode {
            tls: Tls::pinned(&id, peers),
            id,
            sink,
            links,
            _control: control,
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "builds and runs the Go relay from ../relay"]
    async fn through_go_relay() {
        let (_relay, cfg_relay) = start_go_relay(&[]);
        let (a, b) = (
            Arc::new(Identity::generate()),
            Arc::new(Identity::generate()),
        );
        text_and_image_through(&cfg_relay, a, b).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs a running relay; see .github/scripts/relay-container.sh"]
    async fn through_running_relay() {
        let env = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("set {k}"));
        let relay =
            crate::settings::relay_input(&env("PV29_ADDR"), &env("PV29_PIN")).expect("PV29 relay");
        let (a, b) = (
            Arc::new(Identity::generate()),
            Arc::new(Identity::generate()),
        );
        let hex = |id: &Identity| crate::transport::relay::tests::hex(&id.fingerprint().0);
        let listed = format!("{} a\n{} b\n", hex(&a), hex(&b));
        std::fs::write(env("PV29_ALLOW"), listed).unwrap();
        text_and_image_through(&relay, a, b).await;
    }

    async fn text_and_image_through(
        cfg_relay: &crate::settings::Relay,
        a: Arc<Identity>,
        b: Arc<Identity>,
    ) {
        use crate::transport::relay::tests::up;
        let na = relay_node(Arc::clone(&a), &b, cfg_relay);
        let nb = relay_node(Arc::clone(&b), &a, cfg_relay);
        tokio::time::timeout(Duration::from_secs(60), async {
            up(&na.links).await;
            up(&nb.links).await;
        })
        .await
        .unwrap();
        let cfg = Config::default();
        let (ida, idb) = (na.id.device_id(), nb.id.device_id());
        let id = Uuid::new_v4();
        let sent = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let text = "a to b".into();
                let to = b.fingerprint();
                let sent = send_relay(&na.links, to, &ida, &na.tls, id, text, &cfg).await;
                if sent != Err(RelayTry::Final("device offline")) {
                    return sent;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        assert_eq!(sent.unwrap(), Ok(()));
        let mut seed = 0x2545_f491_u32;
        let rgba: Vec<u8> = (0..512 * 512 * 4)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed.to_le_bytes()[0]
            })
            .collect();
        let picture = Picture::from_rgba(512, 512, &rgba).unwrap();
        assert!(
            picture.bytes.len() >= 1024 * 1024,
            "{}",
            picture.bytes.len()
        );
        let image = send_content_relay(
            &na.links,
            b.fingerprint(),
            &ida,
            &na.tls,
            Uuid::new_v4(),
            &picture,
            &cfg,
        )
        .await;
        assert_eq!(image, Ok(()));
        let back = send_relay(
            &nb.links,
            a.fingerprint(),
            &idb,
            &nb.tls,
            Uuid::new_v4(),
            "b to a".into(),
            &cfg,
        )
        .await;
        assert_eq!(back, Ok(()));
        newest(&nb.sink.inbox, "a to b").await;
        newest(&na.sink.inbox, "b to a").await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(nb.sink.inbox.list().len(), 1);
        assert_eq!(na.sink.inbox.list().len(), 1);
        assert_eq!(nb.sink.images.list().len(), 1);
    }

    #[cfg(windows)]
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "builds and runs the Go relay from ../relay; run in release"]
    async fn largest_file_through_go_relay() {
        use crate::transport::relay::tests::up;
        let (_relay, cfg_relay) = start_go_relay(&[]);
        let (a, b) = (
            Arc::new(Identity::generate()),
            Arc::new(Identity::generate()),
        );
        let na = relay_node(Arc::clone(&a), &b, &cfg_relay);
        let nb = relay_node(Arc::clone(&b), &a, &cfg_relay);
        tokio::time::timeout(Duration::from_secs(20), async {
            up(&na.links).await;
            up(&nb.links).await;
        })
        .await
        .unwrap();
        let bytes = file_tests::largest();
        let sent = Content {
            mime: Mime::File,
            bytes: &bytes,
        };
        let (own, to, cfg) = (na.id.device_id(), b.fingerprint(), Config::default());
        let start = std::time::Instant::now();
        let result = loop {
            let id = Uuid::new_v4();
            let r = send_content_relay(&na.links, to, &own, &na.tls, id, sent, &cfg).await;
            if r != Err(RelayTry::Final("device offline")) || start.elapsed().as_secs() > 20 {
                break r;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        println!("go relay: {} bytes in {:?}", bytes.len(), start.elapsed());
        assert_eq!(result, Ok(()));
        assert!(start.elapsed() < crate::commands::IMAGE_SEND_LIMIT);
        file_tests::arrived(&nb.sink).await;
        let held = nb.sink.images.begin_save(1).unwrap();
        assert!(held.content() == &bytes[bytes.len() - held.content().len()..]);
    }

    #[tokio::test]
    async fn accepted_relay_link_reaches_sink() {
        use crate::transport::relay::tests::{node, up, wire};
        let (a, b) = (Identity::generate(), Identity::generate());
        let (ia, ib, _w) = wire(&a, &b);
        let (sink, _) = recording(false);
        let sink = Arc::new(sink);
        let pb = peers_with(&[(&a, "PC-A")]);
        let links_b = Arc::new(crate::transport::RelayLinks::default());
        let accept = relay_acceptor(
            b.device_id(),
            Arc::new(Tls::pinned(&b, pb.clone())),
            pb.clone(),
            Arc::clone(&sink),
            Config::default(),
        );
        let l = Arc::clone(&links_b);
        tokio::spawn(async move {
            crate::transport::relay::run_session(ib, l, pb, accept, &Config::default()).await
        });
        let na = node(a, &b, ia, Config::default());
        up(&na.links).await;
        up(&links_b).await;
        let cfg = Config::default();
        let mut link = na
            .links
            .dial(b.fingerprint(), &na.id.device_id(), &na.tls, &cfg)
            .await
            .unwrap();
        send_once(
            &mut link,
            &na.id.device_id(),
            Uuid::new_v4(),
            "via relay".into(),
            &cfg,
        )
        .await
        .unwrap();
        let got = newest(&sink.inbox, "via relay").await;
        assert_eq!(got.from, "PC-A");
    }

    async fn greeted(a: &Identity, b: &Identity, addr: SocketAddr) -> Result<WsLink, ()> {
        let cfg = Config::default();
        let ta = Tls::pinned(a, peers_with(&[(b, "PC-B")]));
        let own = a.device_id();
        let mut link = dial(addr, &own, &ta, &cfg).await.map_err(|_| ())?;
        let hello = greet(&mut link, &own, &mut 0, cfg.reply_timeout).await;
        hello.map(|()| link).map_err(|_| ())
    }

    async fn greeted_stream(
        a: &Identity,
        b: &Identity,
        accept: &impl Fn(Fingerprint, DuplexStream),
    ) -> Result<WsLink<DuplexStream>, ()> {
        let cfg = Config::default();
        let ta = Tls::pinned(a, peers_with(&[(b, "PC-B")]));
        let own = a.device_id();
        let (near, far) = tokio::io::duplex(64 * 1024);
        accept(a.fingerprint(), far);
        let dialed = crate::transport::dial_stream(near, &own, &ta, &cfg).await;
        let mut link = dialed.map_err(|_| ())?;
        let hello = greet(&mut link, &own, &mut 0, cfg.reply_timeout).await;
        hello.map(|()| link).map_err(|_| ())
    }

    #[tokio::test]
    async fn third_link_is_refused_and_a_closed_one_frees_its_slot() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (addr, _, _) = receiver(&a, &b).await;
        let one = greeted(&a, &b, addr).await.unwrap();
        let _two = greeted(&a, &b, addr).await.unwrap();
        assert!(greeted(&a, &b, addr).await.is_err());
        drop(one);
        let freed = async {
            while greeted(&a, &b, addr).await.is_err() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(1), freed)
            .await
            .expect("slot was not freed");
    }

    fn acceptor(a: &Identity, b: &Identity) -> impl Fn(Fingerprint, DuplexStream) + use<> {
        let pb = peers_with(&[(a, "PC-A")]);
        relay_acceptor(
            b.device_id(),
            Arc::new(Tls::pinned(b, pb.clone())),
            pb,
            Arc::new(recording(false).0),
            Config::default(),
        )
    }

    async fn ends_after(mut near: DuplexStream, most: Duration) -> Option<Duration> {
        use tokio::io::AsyncReadExt;
        let start = tokio::time::Instant::now();
        let read = tokio::time::timeout(most, near.read(&mut [0; 1])).await;
        matches!(read, Ok(Ok(0) | Err(_))).then(|| start.elapsed())
    }

    #[tokio::test(start_paused = true)]
    async fn third_pending_relay_handshake_for_one_sender_is_closed() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let accept = acceptor(&a, &b);
        let mut near = Vec::new();
        for _ in 0..3 {
            let (n, far) = tokio::io::duplex(1024);
            accept(a.fingerprint(), far);
            near.push(n);
        }
        let second = Duration::from_secs(1);
        assert!(ends_after(near.pop().unwrap(), second).await.is_some());
        assert!(ends_after(near.pop().unwrap(), second).await.is_none());
        assert!(ends_after(near.pop().unwrap(), second).await.is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn stalled_relay_handshake_ends_at_ten_seconds() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (near, far) = tokio::io::duplex(1024);
        acceptor(&a, &b)(a.fingerprint(), far);
        let took = ends_after(near, Duration::from_secs(60)).await.unwrap();
        assert_eq!(took.as_secs(), 10);
    }

    #[tokio::test]
    async fn lan_and_relay_links_count_as_one_peer() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let sink = Arc::new(recording(false).0);
        let (addr, pb) = receiver_with(&a, &b, Arc::clone(&sink)).await;
        let accept = relay_acceptor(
            b.device_id(),
            Arc::new(Tls::pinned(&b, pb.clone())),
            pb,
            sink,
            Config::default(),
        );
        let _lan = greeted(&a, &b, addr).await.unwrap();
        let _relay = greeted_stream(&a, &b, &accept).await.unwrap();
        assert!(greeted(&a, &b, addr).await.is_err());
        assert!(greeted_stream(&a, &b, &accept).await.is_err());
    }

    #[tokio::test]
    async fn finished_relay_sends_free_their_slots() {
        use crate::transport::relay::tests::{node, up, wire};
        let (a, b) = (Identity::generate(), Identity::generate());
        let (ia, ib, _w) = wire(&a, &b);
        let sink = Arc::new(recording(false).0);
        let pb = peers_with(&[(&a, "PC-A")]);
        let links_b = Arc::new(crate::transport::RelayLinks::default());
        let cfg = Config::default();
        let accept = relay_acceptor(
            b.device_id(),
            Arc::new(Tls::pinned(&b, pb.clone())),
            pb.clone(),
            Arc::clone(&sink),
            cfg,
        );
        let l = Arc::clone(&links_b);
        tokio::spawn(
            async move { crate::transport::relay::run_session(ib, l, pb, accept, &cfg).await },
        );
        let na = node(a, &b, ia, cfg);
        up(&na.links).await;
        up(&links_b).await;
        let (to, own) = (b.fingerprint(), na.id.device_id());
        let picture = Picture::from_rgba(2, 2, &[9; 16]).unwrap();
        for n in 0..4 {
            let id = Uuid::new_v4();
            let text = send_relay(&na.links, to, &own, &na.tls, id, n.to_string(), &cfg).await;
            assert_eq!(text, Ok(()), "text {n}");
            let id = Uuid::new_v4();
            let image = send_content_relay(&na.links, to, &own, &na.tls, id, &picture, &cfg).await;
            assert_eq!(image, Ok(()), "image {n}");
        }
    }

    #[tokio::test]
    async fn same_id_over_two_links_is_accepted_once() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (addr, inbox, _) = receiver(&a, &b).await;
        let id = Uuid::new_v4();
        send_with_id(&a, &b, addr, id, "once").await;
        send_with_id(&a, &b, addr, id, "once").await;
        newest(&inbox, "once").await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(inbox.list().len(), 1);
    }

    #[tokio::test]
    async fn new_id_per_link_is_accepted_twice() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (addr, inbox, _) = receiver(&a, &b).await;
        send_with_id(&a, &b, addr, Uuid::new_v4(), "twice").await;
        send_with_id(&a, &b, addr, Uuid::new_v4(), "twice").await;
        for _ in 0..100 {
            if inbox.list().len() == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(inbox.list().len(), 2);
    }

    #[tokio::test]
    async fn same_image_id_twice_is_stored_once() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (sink, _) = recording(false);
        let sink = Arc::new(sink);
        let (addr, _) = receiver_with(&a, &b, Arc::clone(&sink)).await;
        let ta = Tls::pinned(&a, peers_with(&[(&b, "PC-B")]));
        let picture = Picture::from_rgba(2, 2, &[9; 16]).unwrap();
        let id = Uuid::new_v4();
        for _ in 0..2 {
            let r = send_content_to(
                addr,
                b.fingerprint(),
                &a.device_id(),
                &ta,
                id,
                &picture,
                &Config::default(),
            )
            .await;
            assert_eq!(r, Ok(()));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(sink.images.list().len(), 1);
    }

    #[tokio::test]
    async fn serve_applies_when_on() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (sink, writes) = recording(true);
        let sink = Arc::new(sink);
        let (addr, _) = receiver_with(&a, &b, Arc::clone(&sink)).await;
        send_x(&a, &b, addr, "x").await;
        newest(&sink.inbox, "x").await;
        assert_eq!(*writes.lock().unwrap(), ["x"]);
    }

    #[tokio::test]
    async fn serve_skips_apply_when_off() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (sink, writes) = recording(false);
        let sink = Arc::new(sink);
        let (addr, _) = receiver_with(&a, &b, Arc::clone(&sink)).await;
        send_x(&a, &b, addr, "x").await;
        newest(&sink.inbox, "x").await;
        assert!(writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn serve_skips_apply_from_paused_sender() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (sink, writes) = recording(true);
        sink.autosync.set_paused(&a.device_id(), true);
        let sink = Arc::new(sink);
        let (addr, _) = receiver_with(&a, &b, Arc::clone(&sink)).await;
        send_x(&a, &b, addr, "x").await;
        newest(&sink.inbox, "x").await;
        assert!(writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn serve_applies_once_and_not_twice() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (sink, writes) = recording(true);
        let sink = Arc::new(sink);
        let (addr, _) = receiver_with(&a, &b, Arc::clone(&sink)).await;
        send_x(&a, &b, addr, "x").await;
        newest(&sink.inbox, "x").await;
        send_x(&a, &b, addr, "x").await;
        for _ in 0..100 {
            if sink.inbox.list().len() == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(sink.inbox.list().len(), 2);
        assert_eq!(*writes.lock().unwrap(), ["x"]);
    }

    async fn newest(inbox: &Inbox, text: &str) -> Incoming {
        for _ in 0..100 {
            if let Some(i) = inbox.list().into_iter().next().filter(|i| i.text == text) {
                return i;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("text never reached the inbox");
    }

    #[tokio::test]
    async fn serve_delivers_samples_with_sender_name() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (addr, inbox, _) = receiver(&a, &b).await;
        let ta = Tls::pinned(&a, peers_with(&[(&b, "PC-B")]));
        let url = "https://example.com/a?b=c&d=ไทย";
        for s in SAMPLES.iter().copied().chain([url]) {
            let r = send_to(
                addr,
                b.fingerprint(),
                &a.device_id(),
                &ta,
                Uuid::new_v4(),
                s.to_owned(),
                &Config::default(),
            )
            .await;
            assert_eq!(r, Ok(()));
            let first = newest(&inbox, s).await;
            assert_eq!((first.from.as_str(), first.text.as_str()), ("PC-A", s));
        }
    }

    #[tokio::test]
    async fn closed_port_is_offline() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let addr: SocketAddr = "127.0.0.1:1".parse().unwrap();
        let ta = Tls::pinned(&a, peers_with(&[(&b, "PC-B")]));
        let r = send_to(
            addr,
            b.fingerprint(),
            &a.device_id(),
            &ta,
            Uuid::new_v4(),
            "x".into(),
            &Config::default(),
        )
        .await;
        assert_eq!(r, Err("device offline"));
    }

    #[tokio::test]
    async fn unpaired_by_the_other_side_reads_as_not_trusted() {
        use crate::commands::{SEND_LIMIT, send_hybrid};
        let (a, b) = (Identity::generate(), Identity::generate());
        let (addr, inbox, pb) = receiver(&a, &b).await;
        assert_eq!(pb.revoke(&a.fingerprint()), Ok(true));
        let ta = Tls::pinned(&a, peers_with(&[(&b, "PC-B")]));
        let (own_id, cfg) = (a.device_id(), Config::default());
        let lan = |to| {
            send_to(
                to,
                b.fingerprint(),
                &own_id,
                &ta,
                Uuid::new_v4(),
                "x".into(),
                &cfg,
            )
        };
        let no_relay = None::<fn() -> std::future::Ready<Result<(), crate::commands::RelayTry>>>;
        assert_eq!(
            send_hybrid(&[addr], SEND_LIMIT, lan, no_relay).await,
            Err("device not trusted".to_owned())
        );
        assert!(inbox.list().is_empty());
    }

    #[tokio::test]
    async fn other_paired_device_at_the_address_reads_as_offline() {
        let (a, b, c) = (
            Identity::generate(),
            Identity::generate(),
            Identity::generate(),
        );
        let (addr, inbox, _) = receiver(&a, &b).await;
        let ta = Tls::pinned(&a, peers_with(&[(&b, "PC-B"), (&c, "PC-C")]));
        let r = send_to(
            addr,
            c.fingerprint(),
            &a.device_id(),
            &ta,
            Uuid::new_v4(),
            "x".into(),
            &Config::default(),
        )
        .await;
        assert_eq!(r, Err("device offline"));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(inbox.list().is_empty());
    }

    #[tokio::test]
    async fn serve_survives_a_refused_handshake() {
        let (a, b, stranger) = (
            Identity::generate(),
            Identity::generate(),
            Identity::generate(),
        );
        let (addr, inbox, _) = receiver(&a, &b).await;
        let ts = Tls::pinned(&stranger, peers_with(&[(&b, "PC-B")]));
        let cfg = Config::default();
        let sid = stranger.device_id();
        let refused = send_to(
            addr,
            b.fingerprint(),
            &sid,
            &ts,
            Uuid::new_v4(),
            "x".into(),
            &cfg,
        )
        .await;
        assert!(refused.is_err());
        let ta = Tls::pinned(&a, peers_with(&[(&b, "PC-B")]));
        let r = send_to(
            addr,
            b.fingerprint(),
            &a.device_id(),
            &ta,
            Uuid::new_v4(),
            "y".into(),
            &cfg,
        )
        .await;
        assert_eq!(r, Ok(()));
        newest(&inbox, "y").await;
        assert_eq!(inbox.list().len(), 1);
    }

    #[tokio::test]
    async fn revoked_sender_text_is_not_kept() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (addr, inbox, pb) = receiver(&a, &b).await;
        assert_eq!(pb.revoke(&a.fingerprint()), Ok(true));
        let ta = Tls::pinned(&a, peers_with(&[(&b, "PC-B")]));
        let r = send_to(
            addr,
            b.fingerprint(),
            &a.device_id(),
            &ta,
            Uuid::new_v4(),
            "x".into(),
            &Config::default(),
        )
        .await;
        assert!(r.is_err());
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(inbox.list().is_empty());
    }

    #[tokio::test]
    async fn loopback_latency_p95_under_500ms() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (addr, _inbox, _) = receiver(&a, &b).await;
        let ta = Tls::pinned(&a, peers_with(&[(&b, "PC-B")]));
        let (cfg, text, n) = (Config::default(), "a".repeat(1024), 200);
        let mut d = Vec::with_capacity(n);
        for _ in 0..n {
            let t = std::time::Instant::now();
            let r = send_to(
                addr,
                b.fingerprint(),
                &a.device_id(),
                &ta,
                Uuid::new_v4(),
                text.clone(),
                &cfg,
            )
            .await;
            d.push(t.elapsed());
            assert_eq!(r, Ok(()));
        }
        assert_p95_under_500ms("loopback", d);
    }

    fn assert_p95_under_500ms(path: &str, mut d: Vec<Duration>) {
        d.sort();
        let n = d.len();
        let p95 = d[(n * 95).div_ceil(100) - 1];
        eprintln!(
            "pv14 latency {path} n={n} p50={:?} p95={p95:?} max={:?}",
            d[n / 2],
            d[n - 1]
        );
        assert!(p95 < Duration::from_millis(500), "p95 {p95:?}");
    }

    async fn serving(
        me: &Identity,
        other: &Identity,
        inbox: Arc<Inbox>,
    ) -> (SocketAddr, tokio::task::JoinHandle<()>) {
        serving_at(local(), me, other, inbox).await
    }

    async fn serving_at(
        at: SocketAddr,
        me: &Identity,
        other: &Identity,
        inbox: Arc<Inbox>,
    ) -> (SocketAddr, tokio::task::JoinHandle<()>) {
        let peers = peers_with(&[(other, "PEER")]);
        let tls = Tls::pinned(me, peers.clone());
        let mut tries = 0;
        let listener = loop {
            match Listener::bind(at, &tls).await {
                Ok(l) => break l,
                Err(e) if tries == 10 => panic!("bind {at}: {e:?}"),
                Err(_) => tries += 1,
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        let addr = listener.local_addr();
        let sink = Sink::new(
            inbox,
            Arc::new(Images::new(IMAGE_CAP)),
            Arc::new(AutoSync::new()),
            Box::new(|_: &str, _: &str| {}),
        );
        let h = tokio::spawn(serve(
            listener,
            me.device_id(),
            peers,
            Arc::new(sink),
            Config::default(),
        ));
        (addr, h)
    }

    async fn send(
        from: &Identity,
        to: &Identity,
        addr: SocketAddr,
        text: &str,
    ) -> Result<(), &'static str> {
        let tls = Tls::pinned(from, peers_with(&[(to, "PEER")]));
        send_to(
            addr,
            to.fingerprint(),
            &from.device_id(),
            &tls,
            Uuid::new_v4(),
            text.to_owned(),
            &Config::default(),
        )
        .await
    }

    #[tokio::test]
    async fn disconnect_then_recover_on_same_port() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let inbox = Arc::new(Inbox::new(INBOX_CAP));
        let (addr, h) = serving(&b, &a, Arc::clone(&inbox)).await;
        assert_eq!(send(&a, &b, addr, "one").await, Ok(()));
        h.abort();
        let _ = h.await;
        assert_eq!(send(&a, &b, addr, "two").await, Err("device offline"));
        let (_, _h) = serving_at(addr, &b, &a, Arc::clone(&inbox)).await;
        assert_eq!(send(&a, &b, addr, "three").await, Ok(()));
        newest(&inbox, "three").await;
    }

    #[tokio::test]
    async fn both_devices_send_at_once() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (inbox_a, inbox_b) = (
            Arc::new(Inbox::new(INBOX_CAP)),
            Arc::new(Inbox::new(INBOX_CAP)),
        );
        let (addr_a, _ha) = serving(&a, &b, Arc::clone(&inbox_a)).await;
        let (addr_b, _hb) = serving(&b, &a, Arc::clone(&inbox_b)).await;
        let both = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(
                send(&a, &b, addr_b, "from-a"),
                send(&b, &a, addr_a, "from-b")
            )
        })
        .await
        .expect("simultaneous sends hung");
        assert_eq!(both, (Ok(()), Ok(())));
        newest(&inbox_b, "from-a").await;
        newest(&inbox_a, "from-b").await;
        assert_eq!((inbox_a.list().len(), inbox_b.list().len()), (1, 1));
    }

    const PV18_WAIT: Duration = Duration::from_secs(120);
    const PV14_DONE: &str = "pv14 done";
    const PV14_SETTLE: Duration = Duration::from_secs(2);

    async fn pv18_other_identity(dir: &std::path::Path, other: &str) -> Identity {
        let path = dir.join(format!("{other}.id"));
        let start = std::time::Instant::now();
        while start.elapsed() < PV18_WAIT {
            if let Ok(bytes) = std::fs::read(&path)
                && let Ok(id) = Identity::from_bytes(&bytes)
            {
                return id;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("no {other}.id in {}", dir.display());
    }

    async fn pv18_wait_for(inbox: &Inbox, text: &str) {
        let start = std::time::Instant::now();
        while start.elapsed() < PV18_WAIT {
            if inbox.list().iter().any(|i| i.text == text) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("{text:?} never reached the inbox");
    }

    #[tokio::test]
    #[ignore = "one side of a cross-OS run; needs PV18_ROLE, PV18_DIR, PV18_ADDR"]
    async fn pv18_peer() {
        let env = |k| std::env::var(k).ok();
        let (Some(role), Some(dir), Some(addr)) =
            (env("PV18_ROLE"), env("PV18_DIR"), env("PV18_ADDR"))
        else {
            panic!("set PV18_ROLE (serve|send), PV18_DIR and PV18_ADDR");
        };
        let latency = env("PV14_LATENCY").is_some();
        let other = match role.as_str() {
            "serve" => "send",
            "send" => "serve",
            _ => panic!("PV18_ROLE must be serve or send, got {role:?}"),
        };
        let dir = std::path::PathBuf::from(dir);
        let addr: SocketAddr = addr.parse().expect("PV18_ADDR is not ip:port");
        let me = Identity::generate();
        std::fs::write(dir.join(format!("{role}.id")), me.to_bytes()).unwrap();
        let peer = pv18_other_identity(&dir, other).await;
        if role == "serve" {
            let inbox = Arc::new(Inbox::new(INBOX_CAP));
            let (bound, _h) = serving_at(addr, &me, &peer, Arc::clone(&inbox)).await;
            for text in SAMPLES {
                pv18_wait_for(&inbox, text).await;
            }
            assert_eq!(inbox.list().len(), SAMPLES.len());
            if latency {
                pv18_wait_for(&inbox, PV14_DONE).await;
                tokio::time::sleep(PV14_SETTLE).await;
            }
            eprintln!("pv18 serve {bound} ok n={}", SAMPLES.len());
        } else {
            for text in SAMPLES {
                let start = std::time::Instant::now();
                let mut result = send(&me, &peer, addr, text).await;
                while result == Err("device offline") && start.elapsed() < PV18_WAIT {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    result = send(&me, &peer, addr, text).await;
                }
                assert_eq!(result, Ok(()), "{text:?}");
            }
            if latency {
                tokio::time::sleep(PV14_SETTLE).await;
                let text = "a".repeat(1024);
                let mut d = Vec::with_capacity(200);
                for _ in 0..200 {
                    let start = std::time::Instant::now();
                    assert_eq!(send(&me, &peer, addr, &text).await, Ok(()));
                    d.push(start.elapsed());
                }
                assert_eq!(send(&me, &peer, addr, PV14_DONE).await, Ok(()));
                assert_p95_under_500ms(&addr.to_string(), d);
            }
            eprintln!("pv18 send {addr} ok n={}", SAMPLES.len());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::SAMPLES;
    use crate::protocol::{Body, Reason};
    use crate::transport::tests::{ID, pair};

    const URL: &str = "https://example.com/a?b=c&d=ไทย";

    async fn run(text: String) -> (Result<(), SendError>, Option<Body>) {
        let (mut link, mut peer) = pair();
        let cfg = Config::default();
        let far = async move {
            peer.greet().await;
            let sync = peer.next().await;
            peer.reply(Body::Ack {
                message_id: sync.message_id,
            });
            sync.body
        };
        let (r, body) = tokio::join!(send_once(&mut link, ID, Uuid::new_v4(), text, &cfg), far);
        (r, Some(body))
    }

    #[tokio::test(start_paused = true)]
    async fn ack_with_same_id_is_success() {
        assert_eq!(run("x".into()).await.0, Ok(()));
    }

    #[tokio::test(start_paused = true)]
    async fn samples_and_url_arrive_unchanged() {
        for s in SAMPLES.iter().copied().chain([URL]) {
            let (r, body) = run(s.to_owned()).await;
            assert_eq!(r, Ok(()));
            assert_eq!(body, Some(Body::ClipboardSync { text: s.to_owned() }));
        }
    }

    async fn answered(reply: impl FnOnce(uuid::Uuid) -> Option<Body>) -> Result<(), SendError> {
        let (mut link, mut peer) = pair();
        let cfg = Config::default();
        let far = async move {
            peer.greet().await;
            let sync = peer.next().await;
            if let Some(b) = reply(sync.message_id) {
                peer.reply(b);
            }
            peer
        };
        let (r, _peer) = tokio::join!(
            send_once(&mut link, ID, Uuid::new_v4(), "x".into(), &cfg),
            far
        );
        r
    }

    #[tokio::test(start_paused = true)]
    async fn reject_with_same_id_is_rejected() {
        let r = answered(|id| {
            Some(Body::Reject {
                message_id: Some(id),
                reason: Reason::TooLarge,
            })
        })
        .await;
        assert_eq!(
            r,
            Err(SendError {
                sent: true,
                error: TransportError::Rejected(Reason::TooLarge)
            })
        );
    }

    #[tokio::test(start_paused = true)]
    async fn ack_for_other_id_is_unexpected() {
        let r = answered(|_| {
            Some(Body::Ack {
                message_id: uuid::Uuid::new_v4(),
            })
        })
        .await;
        assert_eq!(
            r,
            Err(SendError {
                sent: true,
                error: TransportError::Unexpected
            })
        );
    }

    #[tokio::test(start_paused = true)]
    async fn silence_after_sync_is_timeout() {
        assert_eq!(
            answered(|_| None).await,
            Err(SendError {
                sent: true,
                error: TransportError::Timeout
            })
        );
    }

    #[tokio::test(start_paused = true)]
    async fn close_after_sync_is_sent_closed() {
        let (mut link, mut peer) = pair();
        let cfg = Config::default();
        let far = async move {
            peer.greet().await;
            peer.next().await;
            drop(peer);
        };
        let (r, ()) = tokio::join!(
            send_once(&mut link, ID, Uuid::new_v4(), "x".into(), &cfg),
            far
        );
        assert_eq!(
            r,
            Err(SendError {
                sent: true,
                error: TransportError::Closed
            })
        );
    }

    #[tokio::test(start_paused = true)]
    async fn silence_in_greet_is_not_sent() {
        let (mut link, _peer) = pair();
        let r = send_once(
            &mut link,
            ID,
            Uuid::new_v4(),
            "x".into(),
            &Config::default(),
        )
        .await;
        assert_eq!(
            r,
            Err(SendError {
                sent: false,
                error: TransportError::Timeout
            })
        );
    }

    #[tokio::test(start_paused = true)]
    async fn limit_is_checked_before_any_frame() {
        let (mut link, mut peer) = pair();
        let r = send_once(
            &mut link,
            ID,
            Uuid::new_v4(),
            "a".repeat(65537),
            &Config::default(),
        )
        .await;
        assert_eq!(
            r,
            Err(SendError {
                sent: false,
                error: TransportError::Rejected(Reason::TooLarge)
            })
        );
        assert!(peer.from_link.try_recv().is_err());
        assert_eq!(run("a".repeat(65536)).await.0, Ok(()));
    }

    #[test]
    fn labels() {
        use TransportError::*;
        let e = |sent, error| label(SendError { sent, error });
        for err in [Io, Timeout, Closed] {
            assert_eq!(e(false, err), "device offline");
            assert_eq!(e(true, err), "no reply from device");
        }
        assert_eq!(e(false, Untrusted), "device not trusted");
        assert_eq!(e(true, Untrusted), "device not trusted");
        assert_eq!(e(false, Rejected(Reason::TooLarge)), "text exceeds 64 KiB");
        assert_eq!(e(true, Rejected(Reason::TooLarge)), "text exceeds 64 KiB");
        assert_eq!(e(true, Unexpected), "send failed");
        assert_eq!(e(true, Rejected(Reason::Malformed)), "send failed");
        assert_eq!(e(false, GaveUp), "send failed");
    }

    #[test]
    fn seen_rejects_repeat_and_evicts_oldest() {
        let mut seen = Seen::new(SEEN_CAP);
        let first = uuid::Uuid::new_v4();
        assert!(seen.insert(first));
        assert!(!seen.insert(first));
        for _ in 0..SEEN_CAP {
            assert!(seen.insert(uuid::Uuid::new_v4()));
        }
        assert!(seen.insert(first));
        assert_eq!(SEEN_CAP, 64);
    }

    #[test]
    fn serial_writer_ends_with_the_last_text() {
        let got: Arc<Mutex<Vec<String>>> = Arc::default();
        let g = Arc::clone(&got);
        let write = serial_writer(
            |_, _| true,
            move |t: &str| {
                if t == "1" {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                g.lock().unwrap().push(t.to_owned());
            },
        );
        write("b", "1");
        write("b", "2");
        for _ in 0..100 {
            if got.lock().unwrap().last().is_some_and(|t| t == "2") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(got.lock().unwrap().last().unwrap(), "2");
    }

    #[test]
    fn texts_arriving_together_end_on_the_one_auto_sync_remembers() {
        let (sink, writes) = recording(true);
        for round in 0..2000 {
            std::thread::scope(|s| {
                for from in ["a", "b"] {
                    let sink = &sink;
                    s.spawn(move || {
                        sink.accept("PC", from, Uuid::new_v4(), format!("{from}{round}"));
                    });
                }
            });
            let newest = writes.lock().unwrap().last().unwrap().clone();
            assert!(!sink.autosync.outgoing(&newest), "round {round}");
        }
    }

    type Blocked = (
        Sink,
        std::sync::mpsc::Receiver<()>,
        std::sync::mpsc::Sender<()>,
        Arc<Mutex<Vec<String>>>,
    );

    fn blocked_sink() -> Blocked {
        let (started_tx, started) = std::sync::mpsc::channel();
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let writes: Arc<Mutex<Vec<String>>> = Arc::default();
        let w = Arc::clone(&writes);
        let autosync = Arc::new(AutoSync::new());
        autosync.set_on(true);
        let current = Arc::clone(&autosync);
        let writer = serial_writer(
            move |id, text| current.claim(id, text),
            move |t: &str| {
                let _ = started_tx.send(());
                let _ = gate.recv();
                w.lock().unwrap().push(t.to_owned());
            },
        );
        let sink = Sink::new(
            Arc::new(Inbox::new(INBOX_CAP)),
            Arc::new(Images::new(IMAGE_CAP)),
            autosync,
            writer,
        );
        (sink, started, release, writes)
    }

    fn settled(writes: &Mutex<Vec<String>>) -> Vec<String> {
        std::thread::sleep(std::time::Duration::from_millis(200));
        writes.lock().unwrap().clone()
    }

    #[test]
    fn slow_clipboard_keeps_only_the_newest_text() {
        let (sink, started, release, writes) = blocked_sink();
        sink.accept("PC", "b", Uuid::new_v4(), "first".into());
        started.recv().unwrap();
        for n in 0..1000 {
            sink.accept("PC", "b", Uuid::new_v4(), format!("text {n}"));
        }
        drop(release);
        assert_eq!(settled(&writes), ["first", "text 999"]);
    }

    #[test]
    fn queued_text_is_not_written_after_pause_or_off() {
        let stops: [fn(&AutoSync); 2] = [|a| a.set_paused("b", true), |a| a.set_on(false)];
        for stop in stops {
            let (sink, started, release, writes) = blocked_sink();
            sink.accept("PC", "b", Uuid::new_v4(), "first".into());
            started.recv().unwrap();
            sink.accept("PC", "b", Uuid::new_v4(), "queued".into());
            stop(&sink.autosync);
            drop(release);
            assert_eq!(settled(&writes), ["first"]);
        }
    }

    #[test]
    fn text_dropped_by_a_stop_is_forgotten() {
        type Step = fn(&AutoSync);
        let stops: [(Step, Step); 2] = [
            (|a| a.set_paused("b", true), |a| a.set_paused("b", false)),
            (|a| a.set_on(false), |a| a.set_on(true)),
        ];
        for (stop, resume) in stops {
            let (sink, started, release, writes) = blocked_sink();
            sink.accept("PC", "b", Uuid::new_v4(), "first".into());
            started.recv().unwrap();
            sink.accept("PC", "b", Uuid::new_v4(), "queued".into());
            stop(&sink.autosync);
            resume(&sink.autosync);
            drop(release);
            assert_eq!(settled(&writes), ["first"]);
            assert!(!sink.autosync.outgoing("first"));
            sink.accept("PC", "b", Uuid::new_v4(), "queued".into());
            assert_eq!(settled(&writes), ["first", "queued"]);
            assert!(!sink.autosync.outgoing("queued"));
        }
    }

    #[test]
    fn repeat_id_is_dropped() {
        let (sink, writes) = recording(true);
        let id = uuid::Uuid::new_v4();
        sink.accept("PC-2", "b", id, "x".into());
        sink.accept("PC-2", "b", id, "x".into());
        assert_eq!(sink.inbox.list().len(), 1);
        assert_eq!(*writes.lock().unwrap(), ["x"]);
    }

    #[test]
    fn inbox_keeps_newest_cap_first() {
        assert_eq!(INBOX_CAP, 50);
        let inbox = Inbox::new(3);
        for n in 0..4 {
            inbox.push("pc-2", "PC-2".into(), n.to_string());
        }
        let list = inbox.list();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].text, "3");
        assert_eq!(list[2].text, "1");
        assert_eq!(list[0].from, "PC-2");
        assert!(list.windows(2).all(|w| w[0].id > w[1].id));
    }

    fn history_file() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("pastevia-inbox-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d.join("history.db")
    }

    fn texts(inbox: &Inbox) -> Vec<String> {
        inbox.list().into_iter().map(|i| i.text).collect()
    }

    #[test]
    fn inbox_restores_received_text_from_history() {
        let p = history_file();
        let first = Inbox::new(INBOX_CAP);
        first.attach(History::open(&p, [1; 32], 7).unwrap(), true);
        first.push("pc-2", "PC-2".into(), "a".into());
        first.push("pc-2", "PC-2".into(), "b".into());
        let again = Inbox::new(INBOX_CAP);
        again.attach(History::open(&p, [1; 32], 7).unwrap(), true);
        assert_eq!(texts(&again), ["b", "a"]);
        assert_eq!(again.list()[0].from, "PC-2");
        again.push("pc-3", "PC-3".into(), "c".into());
        assert!(again.list().windows(2).all(|w| w[0].id > w[1].id));
    }

    #[test]
    fn history_off_forgets_the_file_and_stops_writing() {
        let p = history_file();
        let inbox = Inbox::new(INBOX_CAP);
        inbox.attach(History::open(&p, [1; 32], 7).unwrap(), true);
        inbox.push("pc-2", "PC-2".into(), "a".into());
        inbox.set_history(false).unwrap();
        assert!(!inbox.history_on());
        inbox.push("pc-2", "PC-2".into(), "b".into());
        assert_eq!(texts(&inbox), ["b", "a"]);
        let again = Inbox::new(INBOX_CAP);
        again.attach(History::open(&p, [1; 32], 7).unwrap(), true);
        assert!(again.list().is_empty());
    }

    #[test]
    fn inbox_history_days_keeps_todays_text() {
        let p = history_file();
        let inbox = Inbox::new(INBOX_CAP);
        inbox.attach(History::open(&p, [1; 32], 7).unwrap(), true);
        inbox.push("pc-2", "PC-2".into(), "a".into());
        inbox.set_history_days(1).unwrap();
        let again = Inbox::new(INBOX_CAP);
        again.attach(History::open(&p, [1; 32], 7).unwrap(), true);
        assert_eq!(texts(&again), ["a"]);
    }

    #[tokio::test(start_paused = true)]
    async fn expired_history_leaves_the_disk_while_the_app_is_idle() {
        let p = history_file();
        let inbox = Arc::new(Inbox::new(INBOX_CAP));
        inbox.attach(History::open(&p, [1; 32], 7).unwrap(), true);
        inbox.push("pc-2", "PC-2".into(), "new".into());
        let file = History::open(&p, [1; 32], 7).unwrap();
        let eight_days_ago = unix_now() - 8 * 24 * 60 * 60;
        let on_disk = || -> Vec<String> {
            let rows = file.load(eight_days_ago).unwrap();
            rows.into_iter().map(|r| r.text).collect()
        };
        let task = tokio::spawn(prune_history(Arc::clone(&inbox)));
        for _ in 0..2 {
            file.push("pc-2", "PC-2", "old", eight_days_ago).unwrap();
            assert_eq!(on_disk(), ["old", "new"]);
            tokio::time::sleep(PRUNE_EVERY + std::time::Duration::from_secs(1)).await;
            assert_eq!(on_disk(), ["new"]);
        }
        task.abort();
        assert_eq!(texts(&inbox), ["new"]);
    }

    #[test]
    fn inbox_history_days_without_a_file_is_an_error() {
        assert_eq!(Inbox::new(INBOX_CAP).set_history_days(7), Err(HistoryError));
    }

    #[test]
    fn history_attached_off_is_not_loaded() {
        let p = history_file();
        let first = Inbox::new(INBOX_CAP);
        first.attach(History::open(&p, [1; 32], 7).unwrap(), true);
        first.push("pc-2", "PC-2".into(), "a".into());
        let off = Inbox::new(INBOX_CAP);
        off.attach(History::open(&p, [1; 32], 7).unwrap(), false);
        assert!(off.list().is_empty());
        off.set_history(true).unwrap();
        assert!(off.history_on());
        off.push("pc-2", "PC-2".into(), "b".into());
        let again = Inbox::new(INBOX_CAP);
        again.attach(History::open(&p, [1; 32], 7).unwrap(), true);
        assert_eq!(texts(&again), ["b"]);
    }

    #[test]
    fn clear_empties_memory_and_history() {
        let p = history_file();
        let inbox = Inbox::new(INBOX_CAP);
        inbox.attach(History::open(&p, [1; 32], 7).unwrap(), true);
        inbox.push("pc-2", "PC-2".into(), "a".into());
        inbox.clear().unwrap();
        assert!(inbox.list().is_empty());
        let again = Inbox::new(INBOX_CAP);
        again.attach(History::open(&p, [1; 32], 7).unwrap(), true);
        assert!(again.list().is_empty());
    }

    #[test]
    fn inbox_without_history_still_clears_and_switches() {
        let inbox = Inbox::new(INBOX_CAP);
        assert!(!inbox.history_on());
        assert_eq!(inbox.set_history(true), Err(HistoryError));
        assert!(!inbox.history_on());
        assert_eq!(inbox.set_history(false), Ok(()));
        inbox.push("pc-2", "PC-2".into(), "a".into());
        inbox.clear().unwrap();
        assert!(inbox.list().is_empty());
    }

    #[test]
    fn incoming_debug_hides_text() {
        let i = Incoming {
            id: 1,
            from: "PC-2".into(),
            text: "secret-text".into(),
            fav: false,
            links: Some(vec!["https://secret.example/".into()]),
            row: None,
        };
        let s = format!("{i:?}");
        assert!(!s.contains("secret"));
        assert!(!s.contains("PC-2"));
        assert!(s.contains("11"));
    }

    fn on_disk(p: &std::path::Path) -> Inbox {
        let inbox = Inbox::new(INBOX_CAP);
        inbox.attach(History::open(p, [1; 32], 7).unwrap(), true);
        inbox
    }

    fn id_of(inbox: &Inbox, text: &str) -> u64 {
        inbox
            .list()
            .into_iter()
            .find(|i| i.text == text)
            .unwrap()
            .id
    }

    fn count_from(inbox: &Inbox, prefix: &str) -> usize {
        texts(inbox)
            .iter()
            .filter(|t| t.starts_with(prefix))
            .count()
    }

    #[test]
    fn flood_from_one_device_keeps_another_devices_items() {
        let p = history_file();
        let inbox = on_disk(&p);
        for n in 0..10 {
            inbox.push("victim", "PC".into(), format!("mine {n}"));
        }
        for n in 0..200 {
            inbox.push("flooder", "PC".into(), format!("flood {n}"));
        }
        assert_eq!(count_from(&inbox, "mine"), 10);
        assert_eq!(inbox.list().len(), INBOX_CAP);
        let again = on_disk(&p);
        assert_eq!(texts(&again), texts(&inbox));
        for n in 200..400 {
            again.push("flooder", "PC".into(), format!("flood {n}"));
        }
        assert_eq!(count_from(&again, "mine"), 10);
        assert_eq!(texts(&on_disk(&p)), texts(&again));
        assert_eq!(texts(&again)[0], "flood 399");
    }

    #[test]
    fn full_list_from_one_device_shrinks_to_an_equal_share() {
        let inbox = Inbox::new(INBOX_CAP);
        for n in 0..INBOX_CAP {
            inbox.push("victim", "PC".into(), format!("mine {n}"));
        }
        for n in 0..200 {
            inbox.push("flooder", "PC".into(), format!("flood {n}"));
        }
        assert_eq!(count_from(&inbox, "mine"), INBOX_CAP / 2);
        assert_eq!(texts(&inbox).last().unwrap(), "mine 25");
    }

    #[test]
    fn unmarked_favorite_leaves_the_file_when_the_list_is_full() {
        let p = history_file();
        let inbox = on_disk(&p);
        inbox.push("pc-2", "PC-2".into(), "keep".into());
        let id = id_of(&inbox, "keep");
        inbox.favorite(id, true).unwrap();
        for n in 0..INBOX_CAP {
            inbox.push("pc-2", "PC-2".into(), n.to_string());
        }
        assert_eq!(on_disk(&p).list().len(), INBOX_CAP + 1);
        inbox.favorite(id, false).unwrap();
        inbox.push("pc-2", "PC-2".into(), "more".into());
        assert_eq!(count_from(&on_disk(&p), "keep"), 0);
        assert_eq!(texts(&on_disk(&p)), texts(&inbox));
    }

    #[test]
    fn restart_with_a_full_list_and_a_newer_favorite_keeps_every_item() {
        let p = history_file();
        let inbox = on_disk(&p);
        for n in 0..INBOX_CAP {
            inbox.push("pc-2", "PC-2".into(), n.to_string());
            if n == 0 {
                inbox.favorite(id_of(&inbox, "0"), true).unwrap();
            }
        }
        inbox.push("pc-2", "PC-2".into(), "newest".into());
        inbox.favorite(id_of(&inbox, "newest"), true).unwrap();
        inbox.favorite(id_of(&inbox, "0"), false).unwrap();
        assert_eq!(texts(&inbox).len(), INBOX_CAP + 1);
        assert_eq!(texts(&on_disk(&p)), texts(&inbox));
        assert_eq!(texts(&on_disk(&p)), texts(&inbox));
    }

    #[test]
    fn remove_drops_one_item_and_its_row() {
        let p = history_file();
        let inbox = on_disk(&p);
        inbox.push("pc-2", "PC-2".into(), "a".into());
        inbox.push("pc-2", "PC-2".into(), "b".into());
        inbox.remove(id_of(&inbox, "a")).unwrap();
        assert_eq!(texts(&inbox), ["b"]);
        assert_eq!(texts(&on_disk(&p)), ["b"]);
    }

    #[test]
    fn remove_unknown_id_is_refused() {
        let inbox = Inbox::new(INBOX_CAP);
        inbox.push("pc-2", "PC-2".into(), "a".into());
        assert_eq!(inbox.remove(99), Err(NO_ITEM));
        assert_eq!(inbox.favorite(99, true), Err(NO_ITEM));
        assert_eq!(texts(&inbox), ["a"]);
    }

    #[test]
    fn favorite_is_kept_past_the_cap_and_restored() {
        let p = history_file();
        let inbox = Inbox::new(3);
        inbox.attach(History::open(&p, [1; 32], 7).unwrap(), true);
        inbox.push("pc-2", "PC-2".into(), "x".into());
        inbox.favorite(id_of(&inbox, "x"), true).unwrap();
        for n in 0..3 {
            inbox.push("pc-2", "PC-2".into(), n.to_string());
        }
        assert_eq!(texts(&inbox), ["2", "1", "0", "x"]);
        assert!(inbox.list()[3].fav);
        let again = on_disk(&p);
        let x = again.list().into_iter().find(|i| i.text == "x").unwrap();
        assert!(x.fav);
    }

    #[test]
    fn favorite_in_memory_when_history_off() {
        let inbox = Inbox::new(2);
        inbox.push("pc-2", "PC-2".into(), "x".into());
        inbox.favorite(id_of(&inbox, "x"), true).unwrap();
        for n in 0..3 {
            inbox.push("pc-2", "PC-2".into(), n.to_string());
        }
        assert_eq!(texts(&inbox), ["2", "1", "x"]);
        inbox.favorite(id_of(&inbox, "x"), false).unwrap();
        inbox.push("pc-2", "PC-2".into(), "3".into());
        assert_eq!(texts(&inbox), ["3", "2"]);
    }

    #[test]
    fn fifty_first_favorite_is_refused() {
        let inbox = Inbox::new(INBOX_CAP);
        for n in 0..=FAV_CAP {
            inbox.push("pc-2", "PC-2".into(), n.to_string());
            if n < FAV_CAP {
                inbox.favorite(id_of(&inbox, &n.to_string()), true).unwrap();
            }
        }
        let last = id_of(&inbox, &FAV_CAP.to_string());
        assert_eq!(inbox.favorite(last, true), Err(FAV_FULL));
        assert_eq!(inbox.favorite(id_of(&inbox, "0"), true), Ok(()));
        assert_eq!(inbox.favorite(id_of(&inbox, "0"), false), Ok(()));
        assert_eq!(inbox.favorite(last, true), Ok(()));
    }

    #[test]
    fn disk_failure_leaves_memory_unchanged() {
        let p = history_file();
        let inbox = on_disk(&p);
        inbox.push("pc-2", "PC-2".into(), "x".into());
        rusqlite::Connection::open(&p)
            .unwrap()
            .execute_batch("DROP TABLE received")
            .unwrap();
        let x = id_of(&inbox, "x");
        assert_eq!(inbox.remove(x), Err(HISTORY_FAILED));
        assert_eq!(inbox.favorite(x, true), Err(HISTORY_FAILED));
        assert_eq!(texts(&inbox), ["x"]);
        assert!(!inbox.list()[0].fav);
    }

    #[test]
    fn incoming_json_has_fav_but_no_row() {
        let inbox = on_disk(&history_file());
        inbox.push("pc-2", "PC-2".into(), "x".into());
        let json = serde_json::to_string(&inbox.list()[0]).unwrap();
        assert!(json.contains("\"fav\":false"));
        assert!(!json.contains("row"));
    }

    #[test]
    fn removing_an_item_the_cap_dropped_is_refused() {
        let inbox = Inbox::new(2);
        inbox.push("pc-2", "PC-2".into(), "a".into());
        let a = id_of(&inbox, "a");
        inbox.push("pc-2", "PC-2".into(), "b".into());
        inbox.push("pc-2", "PC-2".into(), "c".into());
        assert_eq!(inbox.remove(a), Err(NO_ITEM));
        assert_eq!(texts(&inbox), ["c", "b"]);
    }
}

#[cfg(test)]
mod image_tests {
    use super::*;
    use crate::budget::{PEER_BYTES, RICH_CHARGE, fresh, space};
    use crate::picture::{Mime, Picture};
    use crate::transport::tests::{ID, MockLink, pair};
    use crate::transport::{Delivery, Identity, Peer};

    const PEER_ID: &str = "fedcba9876543210fedcba9876543210";

    pub(super) fn png(w: u32, h: u32) -> Picture {
        let mut seed = 7u32;
        let px: Vec<u8> = (0..w * h * 4)
            .map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (seed >> 16) as u8
            })
            .collect();
        Picture::from_rgba(w, h, &px).unwrap()
    }

    pub(super) fn peers_with(id: &Identity, name: &str) -> Peers {
        let d = std::env::temp_dir().join(format!("pastevia-img-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        let peers = Peers::load(d.join("peers.json")).unwrap();
        peers
            .add(Peer {
                fingerprint: id.fingerprint(),
                name: name.to_owned(),
                kind: crate::transport::Kind::App,
                origin: crate::transport::Origin::Lan,
            })
            .unwrap();
        peers
    }

    async fn image_receiver(a: &Identity, b: &Identity) -> (SocketAddr, mpsc::Receiver<Delivery>) {
        let pb = peers_with(a, "PC-A");
        let listener = Listener::bind("127.0.0.1:0".parse().unwrap(), &Tls::pinned(b, pb))
            .await
            .unwrap();
        let addr = listener.local_addr();
        let (tx, rx) = mpsc::channel(8);
        let own = b.device_id();
        tokio::spawn(async move {
            let cfg = Config::default();
            while let Ok(link) = listener.accept(&own, &cfg).await {
                let (tx, own) = (tx.clone(), own.clone());
                tokio::spawn(async move { run_receiver(link, &own, &cfg, space, tx).await });
            }
        });
        (addr, rx)
    }

    async fn send_pic(
        a: &Identity,
        b: &Identity,
        addr: SocketAddr,
        p: &Picture,
    ) -> Result<(), &'static str> {
        send_pic_as(Uuid::new_v4(), a, b, addr, p).await
    }

    async fn send_pic_as(
        id: Uuid,
        a: &Identity,
        b: &Identity,
        addr: SocketAddr,
        p: &Picture,
    ) -> Result<(), &'static str> {
        let ta = Tls::pinned(a, peers_with(b, "PC-B"));
        send_content_to(
            addr,
            b.fingerprint(),
            &a.device_id(),
            &ta,
            id,
            p,
            &Config::default(),
        )
        .await
    }

    #[tokio::test]
    async fn sends_image_to_receiver() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (addr, mut rx) = image_receiver(&a, &b).await;
        let p = png(120, 120);
        assert_eq!(send_pic(&a, &b, addr, &p).await, Ok(()));
        match rx.recv().await.unwrap() {
            Delivery::Image { picture, .. } => assert_eq!(picture, p),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn receiver_rejection_maps_label() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (addr, mut rx) = image_receiver(&a, &b).await;
        let fake = Picture {
            mime: Mime::Png,
            bytes: vec![7; 70_000],
            width: 1,
            height: 1,
        };
        assert_eq!(
            send_pic(&a, &b, addr, &fake).await,
            Err("unsupported image")
        );
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn early_rejection_of_large_image_reaches_sender() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (addr, mut rx) = image_receiver(&a, &b).await;
        let oversized = Picture {
            mime: Mime::Png,
            bytes: vec![7; crate::picture::MAX_IMAGE_BYTES + 1],
            width: 1,
            height: 1,
        };
        for _ in 0..3 {
            assert_eq!(
                send_pic(&a, &b, addr, &oversized).await,
                Err("device has no room for the image")
            );
        }
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn text_after_image_still_works() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (addr, mut rx) = image_receiver(&a, &b).await;
        assert_eq!(send_pic(&a, &b, addr, &png(4, 4)).await, Ok(()));
        let ta = Tls::pinned(&a, peers_with(&b, "PC-B"));
        let r = send_to(
            addr,
            b.fingerprint(),
            &a.device_id(),
            &ta,
            Uuid::new_v4(),
            "after".into(),
            &Config::default(),
        )
        .await;
        assert_eq!(r, Ok(()));
        assert!(matches!(rx.recv().await.unwrap(), Delivery::Image { .. }));
        assert_eq!(rx.recv().await.unwrap().text(), "after");
    }

    async fn old_peer(mut peer: crate::transport::tests::Peer) {
        peer.greet().await;
        let first = peer.next().await;
        assert!(matches!(first.body, Body::ClipboardChunk { index: 0, .. }));
        peer.reply(Body::Reject {
            message_id: Some(first.message_id),
            reason: Reason::UnsupportedType,
        });
    }

    #[tokio::test(start_paused = true)]
    async fn old_peer_reports_unsupported() {
        let (mut link, peer) = pair();
        let p = png(200, 200);
        let cfg = Config::default();
        let (r, ()) = tokio::join!(
            send_content_once(&mut link, ID, Uuid::new_v4(), &p, &cfg),
            old_peer(peer)
        );
        assert_eq!(
            r.map_err(image_label),
            Err("device does not support images")
        );
    }

    async fn accepts_all(peer: &mut crate::transport::tests::Peer) -> u32 {
        peer.greet().await;
        loop {
            let e = peer.next().await;
            let Body::ClipboardChunk {
                transfer_id: message_id,
                index,
                count,
                ..
            } = e.body
            else {
                panic!("not a chunk");
            };
            if index + 1 == count {
                peer.reply(Body::Ack { message_id });
                return count;
            }
        }
    }

    async fn time_to_send(cfg: &Config) -> (u32, std::time::Duration) {
        let (mut link, mut peer) = pair();
        let p = png(200, 200);
        tokio::time::advance(std::time::Duration::from_micros(100)).await;
        let start = tokio::time::Instant::now();
        let (sent, count) = tokio::join!(
            send_content_once(&mut link, ID, Uuid::new_v4(), &p, cfg),
            accepts_all(&mut peer)
        );
        assert_eq!(sent, Ok(()));
        assert!(count > 2);
        (count, start.elapsed())
    }

    #[tokio::test(start_paused = true)]
    async fn lan_chunks_never_wait_for_a_timer() {
        let (_, took) = time_to_send(&Config::default()).await;
        assert_eq!(took, std::time::Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn relay_chunks_are_spaced() {
        let (count, took) = time_to_send(&relay_config(&Config::default())).await;
        assert!(took >= RELAY_PAUSE * count, "{count} chunks in {took:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn rejected_transfer_stops_early() {
        let (mut link, mut peer) = pair();
        let (p, cfg) = (png(400, 400), Config::default());
        let refuses = async {
            peer.greet().await;
            let message_id = Some(peer.next().await.message_id);
            let reason = Reason::TooLarge;
            peer.reply(Body::Reject { message_id, reason });
        };
        let (sent, ()) = tokio::join!(
            send_content_once(&mut link, ID, Uuid::new_v4(), &p, &cfg),
            refuses
        );
        let error = TransportError::Rejected(Reason::TooLarge);
        assert_eq!(sent, Err(SendError { sent: true, error }));
        let mut late = 0;
        while peer.next().now_or_never().is_some() {
            late += 1;
        }
        let count = p.bytes.len().div_ceil(crate::protocol::CHUNK_BYTES);
        assert!(count > 10 && late <= 2, "{late} of {count} chunks");
    }

    struct Yielding(MockLink);

    impl Link for Yielding {
        async fn send(&mut self, e: &Envelope) -> Result<(), TransportError> {
            let r = self.0.send(e).await;
            tokio::task::yield_now().await;
            r
        }
        async fn recv(&mut self) -> Result<Envelope, TransportError> {
            self.0.recv().await
        }
    }

    #[tokio::test(start_paused = true)]
    async fn early_ack_before_last_chunk_is_unexpected() {
        let (inner, mut peer) = pair();
        let mut link = Yielding(inner);
        let p = png(200, 200);
        assert!(p.bytes.len() > crate::protocol::CHUNK_BYTES);
        let cfg = Config::default();
        let peer_side = async {
            peer.greet().await;
            let first = peer.next().await;
            peer.reply(Body::Ack {
                message_id: first.message_id,
            });
            peer
        };
        let (r, _peer) = tokio::join!(
            send_content_once(&mut link, ID, Uuid::new_v4(), &p, &cfg),
            peer_side
        );
        assert_eq!(r.unwrap_err().error, TransportError::Unexpected);
    }

    struct Breaking {
        inner: MockLink,
        sends_left: usize,
    }

    impl Link for Breaking {
        async fn send(&mut self, e: &Envelope) -> Result<(), TransportError> {
            if self.sends_left == 0 {
                return Err(TransportError::Closed);
            }
            self.sends_left -= 1;
            self.inner.send(e).await
        }
        async fn recv(&mut self) -> Result<Envelope, TransportError> {
            self.inner.recv().await
        }
    }

    #[tokio::test(start_paused = true)]
    async fn send_error_still_reads_rejection() {
        let (inner, peer) = pair();
        let mut link = Breaking {
            inner,
            sends_left: 2,
        };
        let p = png(200, 200);
        let cfg = Config::default();
        let (r, ()) = tokio::join!(
            send_content_once(&mut link, ID, Uuid::new_v4(), &p, &cfg),
            old_peer(peer)
        );
        assert_eq!(
            r.map_err(image_label),
            Err("device does not support images")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn send_error_without_reply_is_no_reply() {
        let (inner, mut peer) = pair();
        let mut link = Breaking {
            inner,
            sends_left: 2,
        };
        let p = png(200, 200);
        let cfg = Config::default();
        let peer_side = async {
            peer.greet().await;
            peer.next().await;
            peer
        };
        let (r, _peer) = tokio::join!(
            send_content_once(&mut link, ID, Uuid::new_v4(), &p, &cfg),
            peer_side
        );
        let e = r.unwrap_err();
        assert_eq!((e.sent, e.error), (true, TransportError::Closed));
        assert_eq!(image_label(e), "no reply from device");
    }

    #[tokio::test(start_paused = true)]
    async fn silent_receiver_times_out() {
        let (mut link, mut peer) = pair();
        let p = png(2, 2);
        let cfg = Config::default();
        let peer_side = async {
            peer.greet().await;
            peer.next().await;
            peer
        };
        let (r, _peer) = tokio::join!(
            send_content_once(&mut link, ID, Uuid::new_v4(), &p, &cfg),
            peer_side
        );
        assert_eq!(r.map_err(image_label), Err("no reply from device"));
    }

    #[tokio::test(start_paused = true)]
    async fn ack_for_other_id_is_unexpected() {
        let (mut link, mut peer) = pair();
        let p = png(2, 2);
        let cfg = Config::default();
        let peer_side = async {
            peer.greet().await;
            peer.next().await;
            peer.reply(Body::Ack {
                message_id: Uuid::new_v4(),
            });
            peer
        };
        let (r, _peer) = tokio::join!(
            send_content_once(&mut link, ID, Uuid::new_v4(), &p, &cfg),
            peer_side
        );
        assert_eq!(r.unwrap_err().error, TransportError::Unexpected);
    }

    #[test]
    fn image_labels() {
        let e = |sent, error| SendError { sent, error };
        let r = TransportError::Rejected;
        assert_eq!(
            image_label(e(true, r(Reason::TooLarge))),
            "device has no room for the image"
        );
        assert_eq!(
            image_label(e(true, r(Reason::UnsupportedMime))),
            "unsupported image"
        );
        assert_eq!(
            image_label(e(true, r(Reason::Malformed))),
            "unsupported image"
        );
        assert_eq!(
            image_label(e(true, r(Reason::UnsupportedType))),
            "device does not support images"
        );
        assert_eq!(image_label(e(false, TransportError::Io)), "device offline");
        assert_eq!(
            image_label(e(false, TransportError::Untrusted)),
            "device not trusted"
        );
    }

    const MIB: u64 = 1024 * 1024;

    pub(super) fn fp(n: u8) -> Fingerprint {
        Fingerprint([n; 32])
    }

    fn put(images: &Images, peer: u8, from: &str, picture: Picture) {
        images.push(fp(peer), from.into(), picture, fresh(1).unwrap());
    }

    pub(super) fn hold(images: &Images, budget: &Arc<Budget>, peer: u8, size: u64) {
        let charge = budget.charge(fp(peer), size).unwrap();
        images.push(fp(peer), "PC".into(), png(1, 1), charge);
    }

    #[test]
    fn one_peers_images_never_evict_anothers() {
        let images = Images::new(IMAGE_CAP);
        put(&images, 1, "PC-1", png(1, 1));
        for _ in 0..IMAGE_CAP + 1 {
            put(&images, 2, "PC-2", png(1, 1));
        }
        assert_eq!(info_ids(&images), [7, 6, 5, 4, 3, 1]);
    }

    #[test]
    fn reserve_evicts_own_oldest_when_share_is_full() {
        let (images, budget) = (Images::new(IMAGE_CAP), Arc::new(Budget::default()));
        hold(&images, &budget, 2, MIB);
        hold(&images, &budget, 1, 10 * MIB);
        hold(&images, &budget, 1, 10 * MIB);
        assert!(
            images
                .reserve(&budget, fp(1), Mime::Png, 10 * MIB)
                .is_some()
        );
        assert_eq!(info_ids(&images), [3, 1]);
    }

    #[test]
    fn reserve_keeps_own_images_when_eviction_cannot_help() {
        let (images, budget) = (Images::new(IMAGE_CAP), Arc::new(Budget::default()));
        let _others = [
            budget.charge(fp(2), PEER_BYTES).unwrap(),
            budget.charge(fp(3), PEER_BYTES).unwrap(),
            budget.charge(fp(4), 20 * MIB).unwrap(),
        ];
        hold(&images, &budget, 1, MIB);
        assert!(
            images
                .reserve(&budget, fp(1), Mime::Png, 10 * MIB)
                .is_none()
        );
        assert_eq!(info_ids(&images), [1]);
    }

    #[test]
    fn clear_and_remove_return_charges() {
        let (images, budget) = (Images::new(IMAGE_CAP), Arc::new(Budget::default()));
        hold(&images, &budget, 1, PEER_BYTES);
        assert!(budget.charge(fp(1), 1).is_none());
        images.remove(1).unwrap();
        hold(&images, &budget, 1, PEER_BYTES);
        images.clear();
        assert!(budget.charge(fp(1), PEER_BYTES).is_some());
    }

    fn info_ids(images: &Images) -> Vec<u64> {
        images.list().iter().map(|i| i.id).collect()
    }

    #[test]
    fn images_cap_drops_oldest() {
        let images = Images::new(IMAGE_CAP);
        for _ in 0..IMAGE_CAP + 1 {
            put(&images, 1, "PC", png(1, 1));
        }
        assert_eq!(info_ids(&images), [6, 5, 4, 3, 2]);
        assert_eq!(images.get(1), Err(NO_ITEM));
        assert_eq!(images.get(6).unwrap(), png(1, 1));
    }

    #[test]
    fn images_list_carries_metadata_newest_first() {
        let images = Images::new(IMAGE_CAP);
        put(&images, 1, "PC-1", png(3, 2));
        put(&images, 1, "PC-2", png(1, 1));
        let list = images.list();
        assert_eq!(list[0].from, "PC-2");
        let p = png(3, 2);
        assert_eq!(
            list[1],
            ImageInfo {
                id: 1,
                from: "PC-1".into(),
                mime: Mime::Png,
                size: p.bytes.len() as u64,
                width: 3,
                height: 2,
            }
        );
        let s = format!("{:?}", list[1]);
        assert!(!s.contains("PC-1"));
    }

    #[test]
    fn images_remove_and_clear() {
        let images = Images::new(IMAGE_CAP);
        put(&images, 1, "PC", png(1, 1));
        put(&images, 1, "PC", png(1, 1));
        assert_eq!(images.remove(1), Ok(()));
        assert_eq!(images.remove(1), Err(NO_ITEM));
        assert_eq!(info_ids(&images), [2]);
        images.clear();
        assert!(images.list().is_empty());
        put(&images, 1, "PC", png(1, 1));
        assert_eq!(info_ids(&images), [3]);
    }

    #[test]
    fn image_never_reaches_writer_or_autosync() {
        let (sink, writes) = recording(true);
        let id = Uuid::new_v4();
        let charge = sink.budget.charge(fp(1), 7).unwrap();
        sink.accept_image(fp(1), "PC-A", id, png(2, 2), charge);
        let charge = sink.budget.charge(fp(1), 7).unwrap();
        sink.accept_image(fp(1), "PC-A", id, png(2, 2), charge);
        assert!(writes.lock().unwrap().is_empty());
        assert!(sink.inbox.list().is_empty());
        assert_eq!(sink.images.list().len(), 1);
        assert_eq!(sink.budget.short(fp(1), PEER_BYTES), 7);
        sink.accept("PC-A", PEER_ID, Uuid::new_v4(), "x".into());
        assert_eq!(*writes.lock().unwrap(), ["x"]);
    }

    pub(super) async fn serving(a: &Identity, b: &Identity) -> (SocketAddr, Arc<Sink>) {
        let sink = Arc::new(recording(true).0);
        let pb = peers_with(a, "PC-A");
        let listener = Listener::bind("127.0.0.1:0".parse().unwrap(), &Tls::pinned(b, pb.clone()))
            .await
            .unwrap();
        let addr = listener.local_addr();
        let store = Arc::clone(&sink);
        tokio::spawn(serve(listener, b.device_id(), pb, store, Config::default()));
        (addr, sink)
    }

    async fn stored(sink: &Sink, count: usize) {
        let full = async {
            while sink.images.list().len() != count {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        };
        let waited = tokio::time::timeout(std::time::Duration::from_secs(2), full).await;
        waited.expect("image not stored");
    }

    #[tokio::test]
    async fn received_images_use_the_sinks_budget() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (addr, sink) = serving(&a, &b).await;
        let (p, own) = (png(5, 5), a.fingerprint());
        assert_eq!(send_pic(&a, &b, addr, &p).await, Ok(()));
        stored(&sink, 1).await;
        assert_eq!(sink.budget.short(own, PEER_BYTES), p.bytes.len() as u64);
        sink.images.clear();
        let _share = sink.budget.charge(own, PEER_BYTES).unwrap();
        assert_eq!(
            send_pic(&a, &b, addr, &p).await,
            Err("device has no room for the image")
        );
    }

    #[tokio::test]
    async fn resent_image_is_acknowledged_without_evicting() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (addr, sink) = serving(&a, &b).await;
        let (p, id) = (png(5, 5), Uuid::new_v4());
        assert_eq!(send_pic_as(id, &a, &b, addr, &p).await, Ok(()));
        stored(&sink, 1).await;
        let rest = PEER_BYTES - p.bytes.len() as u64;
        let _rest = sink.budget.charge(a.fingerprint(), rest).unwrap();
        assert_eq!(send_pic_as(id, &a, &b, addr, &p).await, Ok(()));
        assert_eq!(info_ids(&sink.images), [1]);
    }

    #[tokio::test]
    async fn serve_stores_image_in_memory_only() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let (sink, writes) = recording(true);
        let sink = Arc::new(sink);
        let pb = peers_with(&a, "PC-A");
        let listener = Listener::bind("127.0.0.1:0".parse().unwrap(), &Tls::pinned(&b, pb.clone()))
            .await
            .unwrap();
        let addr = listener.local_addr();
        tokio::spawn(serve(
            listener,
            b.device_id(),
            pb,
            Arc::clone(&sink),
            Config::default(),
        ));
        assert_eq!(send_pic(&a, &b, addr, &png(5, 5)).await, Ok(()));
        for _ in 0..100 {
            if !sink.images.list().is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let list = sink.images.list();
        assert_eq!((list.len(), list[0].from.as_str()), (1, "PC-A"));
        assert!(writes.lock().unwrap().is_empty());
        assert!(sink.inbox.list().is_empty());
    }

    fn doc(text: &str) -> Doc {
        let run = |text: &str, href| pastevia_rich::Run {
            text: text.to_owned(),
            href,
            ..Default::default()
        };
        let runs = vec![
            run(text, None),
            run("", Some("https://example.com/".into())),
        ];
        let block = pastevia_rich::Block {
            kind: pastevia_rich::Kind::P,
            runs,
        };
        pastevia_rich::parse(&pastevia_rich::encode(vec![block]).unwrap()).unwrap()
    }

    fn give(sink: &Sink, peer: u8, text: &str) {
        let id = Uuid::new_v4();
        let Space::Charged(charge) = sink.space(fp(peer), id, Mime::Rich, RICH_CHARGE) else {
            panic!("no space");
        };
        sink.accept_rich(fp(peer), "PC", id, doc(text), charge);
    }

    #[test]
    fn plain_and_rich_text_from_one_device_share_one_part_of_the_list() {
        let (sink, _) = recording(false);
        for n in 0..INBOX_CAP / 2 {
            let text = format!("mine {n}");
            sink.accept("PC", &fp(2).device_id(), Uuid::new_v4(), text);
        }
        for n in 0..INBOX_CAP {
            let text = format!("flood {n}");
            sink.accept("PC", &fp(1).device_id(), Uuid::new_v4(), text);
            give(&sink, 1, "flood");
        }
        let list = sink.inbox.list();
        let mine = list.iter().filter(|i| i.text.starts_with("mine")).count();
        assert_eq!((mine, list.len()), (INBOX_CAP / 2, INBOX_CAP));
    }

    fn formatted(sink: &Sink) -> Vec<u64> {
        let list = sink.inbox.list();
        let kept = list.iter().filter(|i| i.links.is_some());
        kept.map(|i| i.id).collect()
    }

    pub(super) fn used(sink: &Sink, peer: u8) -> u64 {
        sink.budget.short(fp(peer), PEER_BYTES)
    }

    #[test]
    fn rich_item_lists_text_and_links() {
        let (sink, _) = recording(false);
        let long = "a".repeat(100_000);
        give(&sink, 1, &long);
        sink.inbox.push("pc", "PC".into(), "plain".into());
        let list = sink.inbox.list();
        assert_eq!(list[0].links, None);
        assert_eq!(list[1].text, long);
        let links = ["https://example.com/".to_owned()];
        assert_eq!(list[1].links.as_deref(), Some(&links[..]));
        let rich = sink.inbox.rich(1).unwrap().unwrap();
        assert_eq!(rich.html, Some(format!("<p>{long}</p>")));
        assert!(sink.inbox.rich(2).unwrap().is_none());
        assert!(matches!(sink.inbox.rich(3), Err(NO_ITEM)));
    }

    #[test]
    fn html_past_1_mib_is_held_without_html() {
        let (sink, _) = recording(false);
        give(&sink, 1, &"'".repeat(250_000));
        assert_eq!(sink.inbox.rich(1).unwrap().unwrap().html, None);
        assert_eq!(formatted(&sink), [1]);
    }

    #[test]
    fn sixth_rich_item_turns_the_oldest_into_plain_text() {
        let (sink, _) = recording(false);
        give(&sink, 2, "other");
        for n in 0..5 {
            give(&sink, 1, &n.to_string());
        }
        assert_eq!(formatted(&sink), [6, 5, 4, 3, 2, 1]);
        give(&sink, 1, "5");
        assert_eq!(formatted(&sink), [7, 6, 5, 4, 3, 1]);
        assert_eq!(sink.inbox.list()[5].text, "0");
        assert_eq!(used(&sink, 1), 5 * RICH_CHARGE);
    }

    #[test]
    fn oldest_item_goes_first_across_images_and_rich() {
        let (sink, _) = recording(false);
        give(&sink, 1, "old");
        hold(&sink.images, &sink.budget, 1, 10 * MIB);
        give(&sink, 1, "new");
        hold(&sink.images, &sink.budget, 1, 9 * MIB);
        assert!(
            sink.images
                .reserve(&sink.budget, fp(1), Mime::Png, 3 * MIB)
                .is_some()
        );
        assert_eq!(formatted(&sink), [2]);
        assert_eq!(info_ids(&sink.images), [2, 1]);
        assert!(
            sink.images
                .reserve(&sink.budget, fp(1), Mime::Png, 10 * MIB)
                .is_some()
        );
        assert_eq!(formatted(&sink), [2]);
        assert_eq!(info_ids(&sink.images), [2]);
    }

    #[test]
    fn images_and_rich_items_are_counted_apart() {
        let (sink, _) = recording(false);
        for _ in 0..5 {
            give(&sink, 1, "a");
            hold(&sink.images, &sink.budget, 1, 1);
        }
        hold(&sink.images, &sink.budget, 1, 1);
        assert_eq!(formatted(&sink).len(), 5);
        assert_eq!(info_ids(&sink.images), [6, 5, 4, 3, 2]);
    }

    #[test]
    fn removing_or_clearing_returns_the_charge() {
        let (sink, _) = recording(false);
        give(&sink, 1, "a");
        assert_eq!(used(&sink, 1), RICH_CHARGE);
        sink.inbox.remove(1).unwrap();
        assert_eq!(used(&sink, 1), 0);
        give(&sink, 1, "b");
        sink.inbox.clear().unwrap();
        assert_eq!(used(&sink, 1), 0);
        for _ in 0..INBOX_CAP + 1 {
            give(&sink, 1, "c");
            sink.inbox.clear().unwrap();
        }
        assert!(sink.images.items().1.len() <= 1);
    }

    #[test]
    fn evicted_item_keeps_64_kib_on_a_character_boundary() {
        let (sink, _) = recording(false);
        give(&sink, 1, &format!("a{}", "ก".repeat(30_000)));
        for _ in 0..5 {
            give(&sink, 1, "x");
        }
        let kept = sink.inbox.list().pop().unwrap();
        assert_eq!((kept.links, kept.text.len()), (None, 65_536));
        assert_eq!(kept.text, format!("a{}", "ก".repeat(21_845)));
        assert!(sink.inbox.rich(1).unwrap().is_none());
    }

    #[test]
    fn history_gets_plain_text_cut_to_64_kib() {
        let dir = std::env::temp_dir().join(format!("pastevia-rich-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let open = || History::open(&dir.join("h.db"), [1; 32], 7).unwrap();
        let (sink, _) = recording(false);
        sink.inbox.attach(open(), true);
        give(&sink, 1, &"a".repeat(70_000));
        let again = Inbox::new(INBOX_CAP);
        again.attach(open(), true);
        let list = again.list();
        assert_eq!((list[0].text.len(), &list[0].links), (65_536, &None));
    }

    #[test]
    fn rich_item_is_not_written_by_auto_sync() {
        let (sink, writes) = recording(true);
        give(&sink, 1, "a");
        assert_eq!(sink.inbox.list().len(), 1);
        sink.accept("PC", PEER_ID, Uuid::new_v4(), "x".into());
        assert_eq!(*writes.lock().unwrap(), ["x"]);
    }

    #[test]
    fn resent_rich_item_is_acknowledged_once() {
        let (sink, _) = recording(false);
        let id = Uuid::new_v4();
        for _ in 0..2 {
            let charge = sink.budget.charge(fp(1), RICH_CHARGE).unwrap();
            sink.accept_rich(fp(1), "PC", id, doc("a"), charge);
        }
        assert_eq!(sink.inbox.list().len(), 1);
        assert_eq!(used(&sink, 1), RICH_CHARGE);
        assert!(matches!(
            sink.space(fp(1), id, Mime::Rich, RICH_CHARGE),
            Space::Duplicate
        ));
    }

    #[test]
    fn rich_rejections_map_to_fixed_labels() {
        let refused = |reason| {
            rich_label(SendError {
                sent: true,
                error: TransportError::Rejected(reason),
            })
        };
        let labels = [
            (Reason::TooLarge, "device has no room for the text"),
            (Reason::Malformed, "formatted text refused"),
            (
                Reason::UnsupportedMime,
                "device does not support formatted text",
            ),
            (
                Reason::UnsupportedType,
                "device does not support formatted text",
            ),
        ];
        for (reason, label) in labels {
            assert_eq!(refused(reason), label);
            assert!(crate::commands::FINAL.contains(&label));
        }
        let offline = SendError {
            sent: false,
            error: TransportError::Io,
        };
        assert_eq!(rich_label(offline), "device offline");
    }

    fn sample() -> Vec<u8> {
        let run = pastevia_rich::Run {
            text: "a".into(),
            href: Some("https://example.com/".into()),
            ..Default::default()
        };
        let kind = pastevia_rich::Kind::P;
        pastevia_rich::encode(vec![pastevia_rich::Block {
            kind,
            runs: vec![run],
        }])
        .unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn old_peer_answers_unsupported_mime() {
        let (mut link, mut peer) = pair();
        let (bytes, cfg) = (sample(), Config::default());
        let content = Content {
            mime: Mime::Rich,
            bytes: &bytes,
        };
        let old = async {
            peer.greet().await;
            let first = peer.next().await;
            assert!(matches!(first.body, Body::ClipboardChunk { index: 0, .. }));
            peer.reply(Body::Reject {
                message_id: Some(first.message_id),
                reason: Reason::UnsupportedMime,
            });
        };
        let (r, ()) = tokio::join!(
            send_content_once(&mut link, ID, Uuid::new_v4(), content, &cfg),
            old
        );
        let label = r.map_err(rich_label).unwrap_err();
        assert_eq!(label, "device does not support formatted text");
        let mut tries = 0;
        let lan = |_| {
            tries += 1;
            async move { Err(label) }
        };
        let relay = Some(|| async { panic!("retried over the relay") });
        let addrs = ["10.0.0.1:1".parse().unwrap(), "10.0.0.2:1".parse().unwrap()];
        let limit = std::time::Duration::from_secs(5);
        let sent = crate::commands::send_hybrid(&addrs, limit, lan, relay).await;
        assert_eq!(sent, Err(label.to_owned()));
        assert_eq!(tries, 1);
    }

    #[tokio::test]
    async fn rich_text_crosses_lan_and_relay() {
        let (bytes, cfg) = (sample(), Config::default());
        let content = Content {
            mime: Mime::Rich,
            bytes: &bytes,
        };
        let (a, b) = (Identity::generate(), Identity::generate());
        let (addr, sink) = serving(&a, &b).await;
        let tls = Tls::pinned(&a, peers_with(&b, "PC-B"));
        let (own, id) = (a.device_id(), Uuid::new_v4());
        let sent = send_content_to(addr, b.fingerprint(), &own, &tls, id, content, &cfg).await;
        assert_eq!(sent, Ok(()));
        for _ in 0..200 {
            if !sink.inbox.list().is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        let links = ["https://example.com/".to_owned()];
        assert_eq!(sink.inbox.list()[0].links.as_deref(), Some(&links[..]));

        use crate::transport::relay::tests::pair_nodes;
        let (a, mut b, _w) = pair_nodes(cfg).await;
        let (own, to) = (a.id.device_id(), b.id.fingerprint());
        let sent = send_content_relay(&a.links, to, &own, &a.tls, id, content, &cfg).await;
        assert_eq!(sent, Ok(()));
        let Some(Delivery::Rich { doc, .. }) = b.got.recv().await else {
            panic!("no rich text");
        };
        assert_eq!(doc.links(), links);
    }

    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "reads and overwrites the real clipboard; copy formatted text first"]
    async fn clipboard_round_trip() {
        use crate::clipboard::Clipboard;
        use crate::commands::{CONVERT_LIMIT, Outgoing, copy_item, read_outgoing};
        let mut cb = crate::clipboard::SystemClipboard::new().unwrap();
        let start = std::time::Instant::now();
        let Ok(Outgoing::Rich(bytes)) = read_outgoing(&mut cb, CONVERT_LIMIT) else {
            panic!("the clipboard holds no formatted text that can be kept");
        };
        println!("converted {} bytes in {:?}", bytes.len(), start.elapsed());
        let (a, b) = (Identity::generate(), Identity::generate());
        let (addr, sink) = serving(&a, &b).await;
        let tls = Tls::pinned(&a, peers_with(&b, "PC-B"));
        let (own, cfg) = (a.device_id(), Config::default());
        let content = Content {
            mime: Mime::Rich,
            bytes: &bytes,
        };
        let id = Uuid::new_v4();
        let sent = send_content_to(addr, b.fingerprint(), &own, &tls, id, content, &cfg).await;
        assert_eq!(sent, Ok(()));
        while sink.inbox.list().is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        copy_item(&mut cb, &sink.inbox, 1).unwrap();
        let html = cb.read_html().unwrap();
        for tag in ["<b>", "<a ", "<li>", "<table>", "<td>"] {
            println!("{tag} {}", html.matches(tag).count());
        }
        println!("text {} bytes", cb.read_text().unwrap().len());
    }
}

#[cfg(test)]
mod file_tests {
    use super::image_tests::{fp, hold, used};
    #[cfg(windows)]
    use super::image_tests::{peers_with, serving};
    use super::*;
    use crate::budget::PEER_BYTES;
    use crate::files::{ReceivedFile, pack};
    #[cfg(windows)]
    use crate::transport::Identity;
    use crate::transport::tests::{ID, pair};

    const MIB: u64 = 1024 * 1024;

    fn give(sink: &Sink, peer: u8, size: u64) {
        let charge = sink
            .images
            .reserve(&sink.budget, fp(peer), Mime::File, size)
            .unwrap();
        let file = ReceivedFile::unpack(pack("a.txt", b"hello")).unwrap();
        sink.accept_file(fp(peer), "PC", Uuid::new_v4(), file, charge);
    }

    fn room(sink: &Sink, peer: u8, mime: Mime, size: u64) -> bool {
        let images = &sink.images;
        images.reserve(&sink.budget, fp(peer), mime, size).is_some()
    }

    #[tokio::test]
    async fn file_is_listed_by_name_size_and_sender() {
        let (sink, _) = recording(true);
        give(&sink, 1, MIB);
        let shown = serde_json::to_value(sink.images.files()).unwrap();
        let want = serde_json::json!([{"id": 1, "from": "PC", "name": "a.txt", "size": 5}]);
        assert_eq!(shown, want);
        assert!(sink.images.list().is_empty());
        assert!(sink.inbox.list().is_empty());
        let debug = format!("{:?}", sink.images.files());
        assert!(!debug.contains("a.txt"), "{debug}");
    }

    #[tokio::test]
    async fn second_file_is_refused_without_eviction() {
        let (sink, _) = recording(false);
        hold(&sink.images, &sink.budget, 1, 10 * MIB);
        give(&sink, 1, MIB);
        assert!(!room(&sink, 1, Mime::File, 20 * MIB));
        assert!(!room(&sink, 1, Mime::File, 1));
        assert_eq!(sink.images.list().len(), 1);
        assert!(room(&sink, 2, Mime::File, 1));
    }

    #[test]
    fn a_file_still_arriving_counts() {
        let (sink, _) = recording(false);
        let images = &sink.images;
        let arriving = images.reserve(&sink.budget, fp(1), Mime::File, 1);
        assert!(!room(&sink, 1, Mime::File, 1));
        drop(arriving);
        assert!(room(&sink, 1, Mime::File, 1));
    }

    #[tokio::test]
    async fn files_are_never_evicted() {
        let (sink, _) = recording(false);
        give(&sink, 1, 20 * MIB);
        hold(&sink.images, &sink.budget, 1, 2 * MIB);
        assert!(!room(&sink, 1, Mime::Png, 6 * MIB));
        assert_eq!(sink.images.list().len(), 1);
        assert!(room(&sink, 1, Mime::Png, 5 * MIB));
        assert!(sink.images.list().is_empty());
        assert_eq!(sink.images.files().len(), 1);
        assert!(room(&sink, 2, Mime::Png, 6 * MIB));
    }

    #[tokio::test]
    async fn file_evicts_own_images_only() {
        let (sink, _) = recording(false);
        hold(&sink.images, &sink.budget, 1, MIB);
        hold(&sink.images, &sink.budget, 2, MIB);
        give(&sink, 1, PEER_BYTES);
        assert_eq!(sink.images.list().len(), 1);
        assert_eq!(used(&sink, 2), MIB);
    }

    #[tokio::test(start_paused = true)]
    async fn file_expires_after_ten_minutes() {
        let (sink, _) = recording(false);
        give(&sink, 1, MIB);
        let wait = std::time::Duration::from_secs;
        tokio::time::sleep(wait(599)).await;
        assert_eq!(sink.images.files().len(), 1);
        tokio::time::sleep(wait(2)).await;
        assert!(sink.images.files().is_empty());
        assert_eq!(used(&sink, 1), 0);
    }

    #[tokio::test]
    async fn open_dialog_delays_every_drop() {
        let drops: [fn(&Images); 3] = [
            |i| i.expire(1),
            |i| i.remove_file(1).unwrap(),
            |i| i.clear(),
        ];
        for drop_it in drops {
            let (sink, _) = recording(false);
            give(&sink, 1, MIB);
            let saving = sink.images.begin_save(1).unwrap();
            drop_it(&sink.images);
            assert!(sink.images.files().is_empty());
            assert_eq!(sink.images.remove_file(1), Err(NO_ITEM));
            assert_eq!(used(&sink, 1), MIB);
            assert_eq!((saving.name(), saving.content()), ("a.txt", &b"hello"[..]));
            drop(saving);
            assert_eq!(used(&sink, 1), 0);
        }
    }

    #[tokio::test]
    async fn clear_and_remove_return_the_charge() {
        let (sink, _) = recording(false);
        give(&sink, 1, MIB);
        sink.images.clear();
        assert_eq!(used(&sink, 1), 0);
        give(&sink, 1, MIB);
        assert_eq!(sink.images.remove_file(2), Ok(()));
        assert_eq!(used(&sink, 1), 0);
        assert_eq!(sink.images.remove_file(2), Err(NO_ITEM));
    }

    #[tokio::test]
    async fn cancelled_save_keeps_the_file() {
        let (sink, _) = recording(false);
        give(&sink, 1, MIB);
        drop(sink.images.begin_save(1).unwrap());
        assert_eq!(sink.images.files().len(), 1);
        assert_eq!(used(&sink, 1), MIB);
    }

    #[tokio::test]
    async fn done_returns_the_charge() {
        let (sink, _) = recording(false);
        give(&sink, 1, MIB);
        sink.images.begin_save(1).unwrap().done();
        assert!(sink.images.files().is_empty());
        assert_eq!(used(&sink, 1), 0);
        assert_eq!(sink.images.begin_save(1).err(), Some(NO_ITEM));
    }

    #[tokio::test]
    async fn second_dialog_is_busy() {
        let (sink, _) = recording(false);
        give(&sink, 1, MIB);
        give(&sink, 2, MIB);
        let open = sink.images.begin_save(1).unwrap();
        for id in [1, 2] {
            assert_eq!(sink.images.begin_save(id).err(), Some(SAVE_BUSY));
        }
        drop(open);
        assert!(sink.images.begin_save(2).is_ok());
    }

    #[tokio::test]
    async fn resent_file_is_kept_once() {
        let (sink, _) = recording(false);
        let id = Uuid::new_v4();
        for _ in 0..2 {
            let charge = sink.budget.charge(fp(1), MIB).unwrap();
            let file = ReceivedFile::unpack(pack("a.txt", b"hello")).unwrap();
            sink.accept_file(fp(1), "PC", id, file, charge);
        }
        assert_eq!(sink.images.files().len(), 1);
        assert_eq!(used(&sink, 1), MIB);
    }

    #[cfg(windows)]
    #[tokio::test(start_paused = true)]
    async fn resend_takes_over_a_dead_transfer() {
        use crate::protocol::chunks;
        use crate::transport::tests::PEER;
        let (sink, _) = recording(false);
        let (bytes, cfg) = (pack("a.bin", &[7; 60_000]), Config::default());
        let (t, reserve) = (Uuid::new_v4(), |id, mime, size| {
            sink.space(fp(1), id, mime, size)
        });
        let (dead, mut old) = pair();
        let (live, mut new) = pair();
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        let list = chunks(PEER, 1, t, Mime::File, &bytes);
        let peers = async {
            old.greet().await;
            old.send(list[0].clone());
            while used(&sink, 1) == 0 {
                tokio::task::yield_now().await;
            }
            new.greet().await;
            for e in &list {
                new.send(e.clone());
            }
            assert_eq!(new.next().await.body, Body::Ack { message_id: t });
            assert_eq!(used(&sink, 1), bytes.len() as u64);
            old.send(list[1].clone());
            let refused = old.next().await.body;
            assert!(matches!(refused, Body::Reject { .. }), "{refused:?}");
        };
        tokio::select! {
            () = peers => {}
            _ = async {
                tokio::join!(
                    crate::transport::run_receiver(dead, ID, &cfg, reserve, tx.clone()),
                    crate::transport::run_receiver(live, ID, &cfg, reserve, tx.clone()),
                )
            } => panic!("receivers ended"),
        }
        assert!(matches!(rx.try_recv(), Ok(Delivery::File { .. })));
        assert!(rx.try_recv().is_err());
        assert_eq!(used(&sink, 1), 0);
    }

    #[test]
    fn only_windows_takes_files() {
        let (sink, _) = recording(false);
        let space = sink.space(fp(1), Uuid::new_v4(), Mime::File, MIB);
        if cfg!(windows) {
            assert!(matches!(space, Space::Charged(_)));
        } else {
            assert!(matches!(space, Space::Unsupported));
        }
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn file_crosses_lan_and_relay() {
        let content = vec![7; 100_000];
        let (bytes, cfg) = (pack("a.bin", &content), Config::default());
        let sent = Content {
            mime: Mime::File,
            bytes: &bytes,
        };
        let (a, b) = (Identity::generate(), Identity::generate());
        let (addr, sink) = serving(&a, &b).await;
        let tls = Tls::pinned(&a, peers_with(&b, "PC-B"));
        let (own, id) = (a.device_id(), Uuid::new_v4());
        let to = b.fingerprint();
        let first = send_content_to(addr, to, &own, &tls, id, sent, &cfg).await;
        assert_eq!(first, Ok(()));
        arrived(&sink).await;
        assert_eq!(sink.images.begin_save(1).unwrap().content(), content);
        let again = Uuid::new_v4();
        let second = send_content_to(addr, to, &own, &tls, again, sent, &cfg).await;
        assert_eq!(second, Err("device has no room for the file"));

        use crate::transport::relay::tests::pair_nodes;
        let (a, mut b, _w) = pair_nodes(cfg).await;
        let (own, to) = (a.id.device_id(), b.id.fingerprint());
        let relayed = send_content_relay(&a.links, to, &own, &a.tls, id, sent, &cfg).await;
        assert_eq!(relayed, Ok(()));
        let Some(Delivery::File { file, .. }) = b.got.recv().await else {
            panic!("no file");
        };
        assert_eq!(
            (file.name.as_str(), file.content()),
            ("a.bin", &content[..])
        );
    }

    #[test]
    fn file_rejections_map_to_fixed_labels() {
        let refused = |reason| {
            file_label(SendError {
                sent: true,
                error: TransportError::Rejected(reason),
            })
        };
        for (reason, label) in [
            (Reason::TooLarge, "device has no room for the file"),
            (Reason::Malformed, "file refused"),
            (Reason::UnsupportedMime, "device does not support files"),
            (Reason::UnsupportedType, "device does not support files"),
        ] {
            assert_eq!(refused(reason), label);
            assert!(crate::commands::FINAL.contains(&label));
        }
        let offline = SendError {
            sent: false,
            error: TransportError::Io,
        };
        assert_eq!(file_label(offline), "device offline");
    }

    #[tokio::test(start_paused = true)]
    async fn old_peer_refuses_a_file() {
        let (mut link, mut peer) = pair();
        let (bytes, cfg) = (crate::files::pack("a.txt", b"a"), Config::default());
        let content = Content {
            mime: Mime::File,
            bytes: &bytes,
        };
        let old = async {
            peer.greet().await;
            let first = peer.next().await;
            peer.reply(Body::Reject {
                message_id: Some(first.message_id),
                reason: Reason::UnsupportedMime,
            });
        };
        let (r, ()) = tokio::join!(
            send_content_once(&mut link, ID, Uuid::new_v4(), content, &cfg),
            old
        );
        let label = content.label();
        assert_eq!(r.map_err(label), Err("device does not support files"));
    }

    #[cfg(windows)]
    pub(super) fn largest() -> Vec<u8> {
        let room = pastevia_proto::MAX_FILE_BYTES - 1 - "a.bin".len();
        let content: Vec<u8> = (0..room as u32)
            .map(|i| i.wrapping_mul(0x9e37_79b9).to_be_bytes()[0])
            .collect();
        pack("a.bin", &content)
    }

    #[cfg(windows)]
    pub(super) async fn arrived(sink: &Sink) {
        let found = async {
            while sink.images.files().is_empty() {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        };
        let limit = std::time::Duration::from_secs(5);
        timeout(limit, found).await.unwrap();
    }

    #[cfg(windows)]
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "sends 25 MiB over loopback; run in release"]
    async fn largest_file_over_loopback() {
        let (bytes, cfg) = (largest(), Config::default());
        assert_eq!(bytes.len(), 26_214_400);
        let sent = Content {
            mime: Mime::File,
            bytes: &bytes,
        };
        let (a, b) = (Identity::generate(), Identity::generate());
        let (addr, sink) = serving(&a, &b).await;
        let tls = Tls::pinned(&a, peers_with(&b, "PC-B"));
        let (own, to, id) = (a.device_id(), b.fingerprint(), Uuid::new_v4());
        let start = std::time::Instant::now();
        let result = send_content_to(addr, to, &own, &tls, id, sent, &cfg).await;
        println!("loopback: {} bytes in {:?}", bytes.len(), start.elapsed());
        assert_eq!(result, Ok(()));
        assert!(start.elapsed() < crate::commands::IMAGE_SEND_LIMIT);
        arrived(&sink).await;
        let held = sink.images.begin_save(1).unwrap();
        assert!(held.content() == &bytes[bytes.len() - held.content().len()..]);
    }

    #[cfg(windows)]
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "reads a file from the real clipboard and opens the real save dialog"]
    async fn copied_file_is_saved_with_the_dialog() {
        use crate::commands::{read_file_from, save_with};
        let mut cb = crate::clipboard::SystemClipboard::new().unwrap();
        let bytes = read_file_from(&mut cb).unwrap();
        let copied = ReceivedFile::unpack(bytes.clone()).unwrap();
        let sent = Content {
            mime: Mime::File,
            bytes: &bytes,
        };
        let (a, b) = (Identity::generate(), Identity::generate());
        let (addr, sink) = serving(&a, &b).await;
        let tls = Tls::pinned(&a, peers_with(&b, "PC-B"));
        let (own, to, cfg) = (a.device_id(), b.fingerprint(), Config::default());
        let id = Uuid::new_v4();
        let result = send_content_to(addr, to, &own, &tls, id, sent, &cfg).await;
        assert_eq!(result, Ok(()));
        arrived(&sink).await;
        let images = Arc::clone(&sink.images);
        let dialog = tokio::task::spawn_blocking(move || {
            let mut chosen = None;
            let saved = save_with(&images, 1, |name| {
                chosen = rfd::FileDialog::new().set_file_name(name).save_file();
                chosen.clone()
            });
            (saved, chosen)
        });
        let (saved, chosen) = dialog.await.unwrap();
        assert_eq!(saved, Ok(true));
        let chosen = chosen.unwrap();
        assert!(std::fs::read(&chosen).unwrap() == copied.content());
        let zone = std::fs::read_to_string(format!("{}:Zone.Identifier", chosen.display()));
        println!("saved {} bytes, stream {zone:?}", copied.content().len());
        assert_eq!(zone.unwrap(), "[ZoneTransfer]\r\nZoneId=3\r\n");
        assert!(sink.images.files().is_empty());
    }
}
