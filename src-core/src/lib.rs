pub mod account;
pub mod autosync;
pub mod budget;
pub mod clipboard;
pub mod commands;
pub mod discovery;
pub mod files;
pub mod history;
#[cfg(windows)]
pub mod html;
pub mod i18n;
pub mod keystore;
pub mod pair_link;
pub mod pairing_session;
pub mod picture;
pub mod protocol;
pub mod settings;
pub mod status;
pub mod sync;
pub mod transport;
#[cfg(desktop)]
mod updates;
pub mod watcher;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
#[cfg(desktop)]
use std::time::Duration;

use account::Account;
use account::desk::Answer;
use autosync::AutoSync;
#[cfg(desktop)]
use clipboard::SystemClipboard;
use commands::{AutoSyncState, LastGood, PairedDevice, Trust};
use discovery::{DEFAULT_PORT, Device, Discovery};
use history::History;
use i18n::Lang;
use keystore::SecretStore;
use pairing_session::{PAIR_PORT, PairingSession, Status};
use picture::Mime;
#[cfg(not(target_os = "ios"))]
use protocol::Members;
use settings::SettingsStore;
#[cfg(desktop)]
use status::StatusInput;
use sync::{
    Content, FileInfo, HISTORY_FAILED, IMAGE_CAP, INBOX_CAP, ImageInfo, Images, Inbox, Incoming,
    Sink,
};
#[cfg(desktop)]
use tauri::WindowEvent;
#[cfg(desktop)]
use tauri::menu::{CheckMenuItem, Menu, MenuItem};
#[cfg(desktop)]
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent, State};
use tokio::sync::watch;
#[cfg(not(target_os = "ios"))]
use transport::approval::{Limits, Net};
use transport::{Config, Listener, RelayControl, RelayLinks, Tls, run_relay};

struct TrustState(Result<Trust, String>);

struct Accounts(Option<Arc<Account>>);

struct DeviceName(Mutex<String>);

struct Language(Mutex<Lang>);

struct Server(Mutex<Option<tauri::async_runtime::JoinHandle<()>>>);

#[cfg(desktop)]
const TRAY: &str = "main";

#[cfg(desktop)]
const STATUS_EVERY: Duration = Duration::from_secs(2);

struct Receiver(Mutex<Result<(), String>>);

const RECEIVER_UNAVAILABLE: &str = "receiver unavailable";
const AUTO_SYNC_UNAVAILABLE: &str = "auto sync unavailable";

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
struct Watcher(Mutex<Option<watcher::PlatformWatcher>>);

type Outgoing = Arc<watch::Sender<Option<String>>>;

#[cfg(target_os = "linux")]
struct ClipboardOwner {
    _clipboard: Mutex<Option<SystemClipboard>>,
}

fn trusted(state: &TrustState) -> Result<&Trust, String> {
    state.0.as_ref().map_err(Clone::clone)
}

fn current_lang(lang: &Language) -> Lang {
    *lang.0.lock().unwrap_or_else(PoisonError::into_inner)
}

fn current_name(name: &DeviceName) -> String {
    name.0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

#[cfg(target_os = "linux")]
fn computer_name() -> String {
    commands::display_name(std::fs::read_to_string("/proc/sys/kernel/hostname").ok())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn computer_name() -> String {
    commands::display_name(std::env::var("COMPUTERNAME").ok())
}

#[cfg(target_os = "macos")]
fn computer_name() -> String {
    commands::display_name(
        std::process::Command::new("/usr/sbin/scutil")
            .args(["--get", "ComputerName"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8(o.stdout).ok()),
    )
}

#[cfg(desktop)]
#[tauri::command]
fn read_clipboard() -> Result<String, String> {
    commands::read_from(&mut SystemClipboard::new().map_err(|e| e.to_string())?)
}

#[cfg(desktop)]
#[tauri::command]
fn write_clipboard(text: String) -> Result<(), String> {
    commands::write_to(
        &mut SystemClipboard::new().map_err(|e| e.to_string())?,
        &text,
    )
}

#[cfg(mobile)]
#[tauri::command]
async fn read_clipboard(app: AppHandle) -> Result<String, String> {
    commands::read_from(&mut clipboard::MobileClipboard(
        app.state::<Bridge>().0.clone(),
    ))
}

#[cfg(mobile)]
#[tauri::command]
async fn write_clipboard(app: AppHandle, text: String) -> Result<(), String> {
    commands::write_to(
        &mut clipboard::MobileClipboard(app.state::<Bridge>().0.clone()),
        &text,
    )
}

#[cfg(desktop)]
#[tauri::command]
fn take_shared() -> Result<String, String> {
    Ok(String::new())
}

#[cfg(mobile)]
#[tauri::command]
async fn take_shared(app: AppHandle) -> Result<String, String> {
    commands::shared_from(
        app.state::<Bridge>()
            .0
            .run_mobile_plugin::<serde_json::Value>("takeShared", ())
            .map_err(|_| "share unavailable".to_owned())?,
    )
}

#[tauri::command]
fn list_devices(state: State<Discovery>) -> Vec<Device> {
    commands::list_from(&state.list)
}

#[tauri::command]
fn add_device(
    state: State<Discovery>,
    store: State<SettingsStore>,
    addr: String,
) -> Result<(), String> {
    commands::add_manual(&state.list, &store, &addr)
}

#[tauri::command]
fn remove_device(
    state: State<Discovery>,
    store: State<SettingsStore>,
    addr: String,
) -> Result<(), String> {
    commands::remove_manual(&state.list, &store, &addr)
}

#[tauri::command]
async fn pairing_wait(
    trust: State<'_, TrustState>,
    session: State<'_, PairingSession>,
    name: State<'_, DeviceName>,
) -> Result<(), String> {
    let t = trusted(&trust)?;
    let (identity, peers) = (t.identity.clone(), t.peers.clone());
    session
        .start_wait(identity, peers, current_name(&name), lan_hosts())
        .await
}

fn lan_hosts() -> Vec<Ipv4Addr> {
    let addrs = if_addrs::get_if_addrs().unwrap_or_default();
    pair_link::lan_hosts(addrs.into_iter().filter_map(|i| match i.ip() {
        std::net::IpAddr::V4(v4) => Some(v4),
        std::net::IpAddr::V6(_) => None,
    }))
}

#[tauri::command]
fn pairing_qr(session: State<PairingSession>) -> Option<commands::QrImage> {
    session
        .qr_link()
        .and_then(|link| commands::qr_image(&link.to_uri()))
}

#[tauri::command]
async fn pairing_connect(
    trust: State<'_, TrustState>,
    session: State<'_, PairingSession>,
    name: State<'_, DeviceName>,
    addr: String,
) -> Result<(), String> {
    let t = trusted(&trust)?;
    let ip = commands::pairing_ip(&addr)?;
    session.start_connect(ip, t.identity.clone(), t.peers.clone(), current_name(&name))
}

#[cfg(desktop)]
#[tauri::command]
fn pairing_web(
    trust: State<'_, TrustState>,
    session: State<'_, PairingSession>,
    name: State<'_, DeviceName>,
    links: State<'_, Arc<RelayLinks>>,
) -> Result<(), String> {
    let t = trusted(&trust)?;
    session.start_web(
        Arc::clone(&links),
        t.identity.clone(),
        t.peers.clone(),
        current_name(&name),
    )
}

#[cfg(mobile)]
#[tauri::command]
fn pairing_web() -> Result<(), String> {
    Err("web pairing unavailable".to_owned())
}

#[tauri::command]
fn pairing_status(session: State<PairingSession>) -> Status {
    session.status()
}

#[tauri::command]
fn pairing_answer(session: State<PairingSession>, accept: bool) -> Result<(), String> {
    session.answer(accept)
}

#[tauri::command]
fn pairing_cancel(session: State<PairingSession>) -> Result<(), String> {
    session.cancel()
}

#[tauri::command]
fn list_paired(
    trust: State<TrustState>,
    accounts: State<Accounts>,
) -> Result<Vec<PairedDevice>, String> {
    let member = |id: &str| accounts.0.as_ref().is_some_and(|a| a.is_member(id));
    Ok(commands::list_paired_from(&trusted(&trust)?.peers, member))
}

#[tauri::command]
fn revoke_device(
    trust: State<TrustState>,
    last_good: State<LastGood>,
    relay: State<Arc<RelayControl>>,
    accounts: State<Accounts>,
    id: String,
) -> Result<(), String> {
    if accounts.0.as_ref().is_some_and(|a| a.is_member(&id)) {
        return Err("device is in the account".to_owned());
    }
    commands::revoke_from(&trusted(&trust)?.peers, &id)?;
    last_good.forget(&id);
    relay.restart();
    Ok(())
}

#[tauri::command]
async fn send_text(
    trust: State<'_, TrustState>,
    discovery: State<'_, Discovery>,
    last_good: State<'_, LastGood>,
    relay: State<'_, Arc<RelayControl>>,
    links: State<'_, Arc<RelayLinks>>,
    id: String,
    text: String,
) -> Result<(), String> {
    let t = trusted(&trust)?;
    let devices = commands::list_from(&discovery.list);
    let relay_on = relay.current().is_some();
    let (fp, addrs) =
        commands::send_candidates(&t.peers, &devices, &id, last_good.get(&id), relay_on)?;
    let tls = Tls::pinned(&t.identity, t.peers.clone());
    let own_id = t.identity.device_id();
    let (lan_cfg, cfg) = (commands::lan_config(relay_on), Config::default());
    let msg = uuid::Uuid::new_v4();
    let route = commands::send_hybrid(
        &addrs,
        commands::SEND_LIMIT,
        |a| sync::send_to(a, fp, &own_id, &tls, msg, text.clone(), &lan_cfg),
        relay_on.then_some(|| sync::send_relay(&links, fp, &own_id, &tls, msg, text.clone(), &cfg)),
    )
    .await?;
    remember(&last_good, &id, route);
    Ok(())
}

fn remember(last_good: &LastGood, id: &str, route: commands::Route) {
    if let commands::Route::Lan(addr) = route {
        last_good.set(id, addr);
    }
}

#[cfg(desktop)]
fn image_clipboard(_app: &AppHandle) -> Result<SystemClipboard, String> {
    SystemClipboard::new().map_err(|e| e.to_string())
}

#[cfg(mobile)]
fn image_clipboard(app: &AppHandle) -> Result<clipboard::MobileClipboard, String> {
    Ok(clipboard::MobileClipboard(app.state::<Bridge>().0.clone()))
}

async fn send_content(app: &AppHandle, id: &str, content: Content<'_>) -> Result<(), String> {
    let trust = app.state::<TrustState>();
    let t = trusted(&trust)?;
    let last_good = app.state::<LastGood>();
    let links = app.state::<Arc<RelayLinks>>();
    let devices = commands::list_from(&app.state::<Discovery>().list);
    let relay_on = app.state::<Arc<RelayControl>>().current().is_some();
    let (fp, addrs) =
        commands::send_candidates(&t.peers, &devices, id, last_good.get(id), relay_on)?;
    let tls = Tls::pinned(&t.identity, t.peers.clone());
    let own_id = t.identity.device_id();
    let (lan_cfg, cfg) = (commands::lan_config(relay_on), Config::default());
    let msg = uuid::Uuid::new_v4();
    let route = commands::send_hybrid(
        &addrs,
        commands::IMAGE_SEND_LIMIT,
        |a| sync::send_content_to(a, fp, &own_id, &tls, msg, content, &lan_cfg),
        relay_on
            .then_some(|| sync::send_content_relay(&links, fp, &own_id, &tls, msg, content, &cfg)),
    )
    .await?;
    remember(&last_good, id, route);
    Ok(())
}

#[tauri::command]
async fn send_image(app: AppHandle, id: String) -> Result<(), String> {
    commands::image_target(&trusted(&app.state::<TrustState>())?.peers, &id)?;
    let reader = app.clone();
    let picture = tauri::async_runtime::spawn_blocking(move || {
        commands::read_image_from(&mut image_clipboard(&reader)?)
    })
    .await
    .map_err(|e| e.to_string())??;
    send_content(&app, &id, Content::from(&picture)).await
}

#[tauri::command]
async fn send_rich(app: AppHandle, id: String) -> Result<bool, String> {
    commands::rich_target(&trusted(&app.state::<TrustState>())?.peers, &id)?;
    let reader = app.clone();
    let outgoing = tauri::async_runtime::spawn_blocking(move || {
        commands::read_outgoing(&mut image_clipboard(&reader)?, commands::CONVERT_LIMIT)
    })
    .await
    .map_err(|e| e.to_string())??;
    match outgoing {
        commands::Outgoing::Rich(bytes) => {
            let (mime, bytes) = (Mime::Rich, bytes.as_slice());
            send_content(&app, &id, Content { mime, bytes }).await?;
            Ok(true)
        }
        commands::Outgoing::Plain(text) => {
            send_text(
                app.state(),
                app.state(),
                app.state(),
                app.state(),
                app.state(),
                id,
                text,
            )
            .await?;
            Ok(false)
        }
    }
}

#[tauri::command]
async fn copy_incoming(
    app: AppHandle,
    inbox: State<'_, Arc<Inbox>>,
    id: u64,
) -> Result<(), String> {
    let inbox = Arc::clone(&inbox);
    tauri::async_runtime::spawn_blocking(move || {
        commands::copy_item(&mut image_clipboard(&app)?, &inbox, id)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn send_file(app: AppHandle, id: String) -> Result<(), String> {
    commands::file_target(&trusted(&app.state::<TrustState>())?.peers, &id)?;
    let reader = app.clone();
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        commands::read_file_from(&mut image_clipboard(&reader)?)
    })
    .await
    .map_err(|e| e.to_string())??;
    let (mime, bytes) = (Mime::File, bytes.as_slice());
    send_content(&app, &id, Content { mime, bytes }).await
}

#[tauri::command]
fn list_files(images: State<Arc<Images>>) -> Vec<FileInfo> {
    images.files()
}

#[cfg(windows)]
#[tauri::command]
async fn save_file(
    window: tauri::WebviewWindow,
    images: State<'_, Arc<Images>>,
    id: u64,
) -> Result<bool, String> {
    let images = Arc::clone(&images);
    tauri::async_runtime::spawn_blocking(move || {
        commands::save_with(&images, id, |name| {
            rfd::FileDialog::new()
                .set_file_name(name)
                .set_parent(&window)
                .save_file()
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(not(windows))]
#[tauri::command]
fn save_file() -> Result<bool, String> {
    Err(files::NO_FILES_HERE.to_owned())
}

#[tauri::command]
fn remove_file(images: State<Arc<Images>>, id: u64) -> Result<(), String> {
    images.remove_file(id).map_err(str::to_owned)
}

#[tauri::command]
fn list_images(images: State<Arc<Images>>) -> Vec<ImageInfo> {
    images.list()
}

#[tauri::command]
fn image_preview(images: State<Arc<Images>>, id: u64) -> Result<String, String> {
    commands::preview_of(&images, id)
}

#[tauri::command]
async fn copy_image(app: AppHandle, images: State<'_, Arc<Images>>, id: u64) -> Result<(), String> {
    let images = Arc::clone(&images);
    tauri::async_runtime::spawn_blocking(move || {
        commands::write_image_to(&mut image_clipboard(&app)?, &images, id)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn remove_image(images: State<Arc<Images>>, id: u64) -> Result<(), String> {
    images.remove(id).map_err(str::to_owned)
}

#[tauri::command]
fn list_incoming(
    receiver: State<Receiver>,
    inbox: State<Arc<Inbox>>,
) -> Result<Vec<Incoming>, String> {
    receiver
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .map(|()| inbox.list())
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
fn switch_auto_sync(app: &AppHandle, on: bool) -> Result<(), String> {
    let autosync = app.state::<Arc<AutoSync>>();
    let store = app.state::<SettingsStore>();
    let watcher = app.state::<Watcher>();
    let mut running = watcher.0.lock().unwrap_or_else(PoisonError::into_inner);
    if !on {
        autosync.set_on(false);
        autosync.set_start_failed(false);
        if let Some(w) = running.take() {
            w.stop();
        }
        return store.update(|s| s.auto_sync = false);
    }
    if app.state::<TrustState>().0.is_err() {
        autosync.set_start_failed(true);
        return Err(AUTO_SYNC_UNAVAILABLE.to_owned());
    }
    let started = running.is_none();
    if started {
        let (a, tx) = (
            Arc::clone(&autosync),
            Arc::clone(app.state::<Outgoing>().inner()),
        );
        match watcher::PlatformWatcher::start(move |text| {
            if a.outgoing(&text) {
                tx.send_replace(Some(text));
            }
        }) {
            Ok(w) => *running = Some(w),
            Err(e) => {
                autosync.set_start_failed(true);
                return Err(watcher::start_error(&e).to_owned());
            }
        }
    }
    if let Err(e) = store.update(|s| s.auto_sync = true) {
        if started && let Some(w) = running.take() {
            w.stop();
        }
        return Err(e);
    }
    autosync.set_on(true);
    autosync.set_start_failed(false);
    Ok(())
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn switch_auto_sync(app: &AppHandle, on: bool) -> Result<(), String> {
    let autosync = app.state::<Arc<AutoSync>>();
    if on && app.state::<TrustState>().0.is_err() {
        autosync.set_on(false);
        autosync.set_start_failed(true);
        return Err(AUTO_SYNC_UNAVAILABLE.to_owned());
    }
    app.state::<SettingsStore>().update(|s| s.auto_sync = on)?;
    autosync.set_on(on);
    autosync.set_start_failed(false);
    Ok(())
}

#[tauri::command]
fn set_auto_sync(app: AppHandle, on: bool) -> Result<(), String> {
    switch_auto_sync(&app, on)
}

#[tauri::command]
fn history_enabled(inbox: State<Arc<Inbox>>) -> bool {
    inbox.history_on()
}

#[tauri::command]
fn set_history(
    store: State<SettingsStore>,
    inbox: State<Arc<Inbox>>,
    on: bool,
) -> Result<(), String> {
    store.update(|s| s.history_off = !on)?;
    inbox.set_history(on).map_err(|_| HISTORY_FAILED.to_owned())
}

#[tauri::command]
fn history_days(store: State<SettingsStore>) -> u8 {
    store.get().history_days
}

#[tauri::command]
fn set_history_days(
    store: State<SettingsStore>,
    inbox: State<Arc<Inbox>>,
    days: u8,
) -> Result<(), String> {
    let days = history::days_input(days)?;
    store.update(|s| s.history_days = days)?;
    inbox
        .set_history_days(days)
        .map_err(|_| HISTORY_FAILED.to_owned())
}

#[tauri::command]
fn update_checks(store: State<SettingsStore>) -> bool {
    store.get().check_updates
}

#[tauri::command]
fn set_update_checks(store: State<SettingsStore>, on: bool) -> Result<(), String> {
    store.update(|s| s.check_updates = on)
}

#[tauri::command]
fn relay_config(store: State<SettingsStore>) -> Option<settings::Relay> {
    store.get().relay
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RelayArgs {
    addr: String,
    pin: String,
}

#[tauri::command]
fn set_relay(
    store: State<SettingsStore>,
    control: State<Arc<RelayControl>>,
    accounts: State<Accounts>,
    relay: Option<RelayArgs>,
) -> Result<(), String> {
    let relay = relay
        .map(|r| settings::relay_input(&r.addr, &r.pin))
        .transpose()?;
    store.update(|s| s.relay = relay.clone())?;
    control.set(relay.or_else(|| accounts.0.as_ref().and_then(|a| a.relay())));
    Ok(())
}

const NO_ACCOUNTS: &str = "accounts unavailable";

fn account_of(accounts: &Accounts) -> Result<&Arc<Account>, String> {
    accounts.0.as_ref().ok_or_else(|| NO_ACCOUNTS.to_owned())
}

#[tauri::command]
fn account_status(accounts: State<Accounts>) -> account::Status {
    accounts
        .0
        .as_ref()
        .map_or_else(account::off, |a| a.status())
}

#[tauri::command]
async fn account_sign_in(accounts: State<'_, Accounts>) -> Result<(), String> {
    account_of(&accounts)?.sign_in().await
}

#[tauri::command]
fn account_cancel(accounts: State<Accounts>) -> Result<(), String> {
    account_of(&accounts)?.cancel();
    Ok(())
}

#[tauri::command]
async fn account_sign_out(accounts: State<'_, Accounts>) -> Result<(), String> {
    account_of(&accounts)?.sign_out().await
}

#[tauri::command]
async fn account_delete(accounts: State<'_, Accounts>) -> Result<(), String> {
    account_of(&accounts)?.delete().await
}

#[tauri::command]
fn account_refresh(accounts: State<Accounts>) -> Result<(), String> {
    account_of(&accounts)?.hurry();
    Ok(())
}

#[tauri::command]
async fn account_wait(accounts: State<'_, Accounts>) -> Result<(), String> {
    account_of(&accounts)?.wait()
}

#[tauri::command]
async fn account_add(accounts: State<'_, Accounts>, id: String) -> Result<(), String> {
    account_of(&accounts)?.add(&id)
}

#[tauri::command]
fn account_join(accounts: State<Accounts>, id: String) -> Result<(), String> {
    account_of(&accounts)?.join_paired(&id)
}

#[tauri::command]
fn account_start(accounts: State<Accounts>) -> Result<(), String> {
    account_of(&accounts)?.start_over()
}

#[tauri::command]
fn account_code(accounts: State<Accounts>, code: String) -> Result<(), String> {
    account_of(&accounts)?.desk().answer(Answer::Code(code))
}

#[tauri::command]
fn account_accept(accounts: State<Accounts>, accept: bool) -> Result<(), String> {
    account_of(&accounts)?.desk().answer(Answer::Accept(accept))
}

#[tauri::command]
fn account_stop(accounts: State<Accounts>) -> Result<(), String> {
    account_of(&accounts)?.desk().cancel();
    Ok(())
}

#[tauri::command]
async fn account_remove(accounts: State<'_, Accounts>, id: String) -> Result<(), String> {
    account_of(&accounts)?.remove(&id).await
}

#[cfg(not(target_os = "ios"))]
#[tauri::command]
async fn account_reset(app: AppHandle) -> Result<(), String> {
    account_of(&app.state::<Accounts>())?.forget().await?;
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        commands::reset_identity(
            identity_store(&handle)?.as_ref(),
            &trusted(&handle.state::<TrustState>())?.peers,
            &handle.state::<Arc<Inbox>>(),
        )
    })
    .await
    .map_err(|e| e.to_string())??;
    restart(&app)
}

#[cfg(desktop)]
fn restart(app: &AppHandle) -> Result<(), String> {
    app.restart()
}

#[cfg(target_os = "android")]
fn restart(app: &AppHandle) -> Result<(), String> {
    app.state::<Bridge>()
        .0
        .run_mobile_plugin::<serde_json::Value>("restart", ())
        .map(|_| ())
        .map_err(|_| "restart the app".to_owned())
}

#[cfg(target_os = "ios")]
#[tauri::command]
fn account_reset() -> Result<(), String> {
    Err(NO_ACCOUNTS.to_owned())
}

#[cfg(not(target_os = "ios"))]
async fn send_members(app: AppHandle, fp: transport::Fingerprint, msg: Members) -> bool {
    let trust = app.state::<TrustState>();
    let Ok(t) = trust.0.as_ref() else {
        return false;
    };
    let id = fp.device_id();
    let last_good = app.state::<LastGood>();
    let links = app.state::<Arc<RelayLinks>>();
    let devices = commands::list_from(&app.state::<Discovery>().list);
    let relay_on = app.state::<Arc<RelayControl>>().current().is_some();
    let candidates =
        commands::send_candidates(&t.peers, &devices, &id, last_good.get(&id), relay_on);
    let Ok((fp, addrs)) = candidates else {
        return false;
    };
    let tls = Tls::pinned(&t.identity, t.peers.clone());
    let own_id = t.identity.device_id();
    let (lan_cfg, cfg) = (commands::lan_config(relay_on), Config::default());
    let sent = commands::send_hybrid(
        &addrs,
        commands::SEND_LIMIT,
        |a| sync::send_members_to(a, fp, &own_id, &tls, msg.clone(), &lan_cfg),
        relay_on
            .then_some(|| sync::send_members_relay(&links, fp, &own_id, &tls, msg.clone(), &cfg)),
    )
    .await;
    if let Ok(route) = sent {
        remember(&last_good, &id, route);
    }
    sent.is_ok()
}

#[cfg(not(target_os = "ios"))]
const ACCOUNT_SERVER: Option<&str> = option_env!("PASTEVIA_ACCOUNT_SERVER");

#[cfg(desktop)]
fn web_roots() -> Option<Arc<dyn rustls::client::danger::ServerCertVerifier>> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let roots = rustls_platform_verifier::Verifier::new(provider).ok()?;
    Some(Arc::new(roots))
}

#[cfg(target_os = "android")]
fn web_roots() -> Option<Arc<dyn rustls::client::danger::ServerCertVerifier>> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let roots = rustls::client::WebPkiServerVerifier::builder_with_provider(roots.into(), provider);
    Some(roots.build().ok()?)
}

#[cfg(desktop)]
fn open_browser(_app: &AppHandle, url: &str) -> bool {
    open::that_detached(url).is_ok()
}

#[cfg(target_os = "android")]
fn open_browser(app: &AppHandle, url: &str) -> bool {
    app.state::<Bridge>()
        .0
        .run_mobile_plugin::<serde_json::Value>("openUrl", serde_json::json!({ "url": url }))
        .is_ok()
}

#[cfg(not(target_os = "ios"))]
fn start_account(app: &AppHandle, data_dir: Option<&Path>) -> Option<Arc<Account>> {
    let trust = app.state::<TrustState>();
    let t = trust.0.as_ref().ok()?;
    let client = account::client::Client::new(ACCOUNT_SERVER?, &t.identity, web_roots()?)?;
    let opening = app.clone();
    let (named, relayed, sending, trusting) = (app.clone(), app.clone(), app.clone(), app.clone());
    let hooks = account::Hooks {
        open: Box::new(move |url| open_browser(&opening, url)),
        name: Box::new(move || current_name(&named.state::<DeviceName>())),
        relay: Box::new(move |relay| {
            if relayed.state::<SettingsStore>().get().relay.is_none() {
                relayed.state::<Arc<RelayControl>>().set(relay);
            }
        }),
        send: Box::new(move |fp, msg| Box::pin(send_members(sending.clone(), fp, msg))),
        trust: Box::new(move || trusting.state::<Arc<RelayControl>>().relist()),
    };
    let net = Net {
        links: Arc::clone(&app.state::<Arc<RelayLinks>>()),
        control: Arc::clone(&app.state::<Arc<RelayControl>>()),
        identity: Arc::clone(&t.identity),
        limits: Limits::default(),
    };
    let account = Arc::new(Account::new(
        client,
        net,
        t.peers.clone(),
        data_dir?.join("account.json"),
        hooks,
        account::Timing::default(),
    ));
    let running = Arc::clone(&account);
    tauri::async_runtime::spawn(async move { running.run().await });
    Some(account)
}

#[cfg(target_os = "ios")]
fn start_account(_app: &AppHandle, _data_dir: Option<&Path>) -> Option<Arc<Account>> {
    None
}

fn spawn_relay(t: &Trust, control: &Arc<RelayControl>, links: &Arc<RelayLinks>, sink: &Arc<Sink>) {
    let identity = Arc::new(t.identity.clone());
    let peers = t.peers.clone();
    let cfg = Config::default();
    let accept = sync::relay_acceptor(
        t.identity.device_id(),
        Arc::new(Tls::pinned(&t.identity, peers.clone())),
        peers.clone(),
        Arc::clone(sink),
        cfg,
    );
    let (control, links) = (Arc::clone(control), Arc::clone(links));
    tauri::async_runtime::spawn(async move {
        let connect = move |relay: settings::Relay, fps: Vec<transport::Fingerprint>| {
            let identity = Arc::clone(&identity);
            async move { transport::relay::connect(&relay, &identity, &fps, &cfg).await }
        };
        run_relay(&control, peers, connect, links, accept, cfg).await;
    });
}

#[tauri::command]
fn clear_incoming(inbox: State<Arc<Inbox>>, images: State<Arc<Images>>) -> Result<(), String> {
    images.clear();
    inbox.clear().map_err(|_| HISTORY_FAILED.to_owned())
}

#[tauri::command]
fn remove_incoming(inbox: State<Arc<Inbox>>, id: u64) -> Result<(), String> {
    inbox.remove(id).map_err(str::to_owned)
}

#[tauri::command]
fn favorite_incoming(inbox: State<Arc<Inbox>>, id: u64, on: bool) -> Result<(), String> {
    inbox.favorite(id, on).map_err(str::to_owned)
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
fn sync_clipboard_now() -> Result<(), String> {
    Ok(())
}

#[cfg(target_os = "android")]
#[tauri::command]
async fn sync_clipboard_now(app: AppHandle) -> Result<(), String> {
    let queued = commands::queue_outgoing(&app.state::<Arc<AutoSync>>(), || {
        clipboard::MobileClipboard(app.state::<Bridge>().0.clone())
            .read_for_sync()
            .map_err(|e| e.to_string())
    })?;
    if let Some(text) = queued {
        app.state::<Outgoing>().send_replace(Some(text));
    }
    Ok(())
}

#[tauri::command]
fn set_paused(
    trust: State<TrustState>,
    autosync: State<Arc<AutoSync>>,
    store: State<SettingsStore>,
    id: String,
    paused: bool,
) -> Result<(), String> {
    commands::paired_id(&trusted(&trust)?.peers, &id)?;
    store.update(|s| {
        s.paused.retain(|p| *p != id);
        if paused {
            s.paused.push(id.clone());
            s.paused.sort();
        }
    })?;
    autosync.set_paused(&id, paused);
    Ok(())
}

#[tauri::command]
fn device_name(name: State<DeviceName>) -> String {
    current_name(&name)
}

#[tauri::command]
fn set_device_name(
    store: State<SettingsStore>,
    current: State<DeviceName>,
    name: String,
) -> Result<(), String> {
    let saved = settings::name_input(&name)?;
    store.update(|s| s.name.clone_from(&saved))?;
    *current.0.lock().unwrap_or_else(PoisonError::into_inner) = saved.unwrap_or_else(computer_name);
    Ok(())
}

#[tauri::command]
fn language(lang: State<Language>) -> &'static str {
    current_lang(&lang).code()
}

#[tauri::command]
fn set_language(
    store: State<SettingsStore>,
    current: State<Language>,
    lang: String,
) -> Result<(), String> {
    let next = Lang::parse(&lang)?;
    store.update(|s| s.language = Some(next))?;
    *current.0.lock().unwrap_or_else(PoisonError::into_inner) = next;
    Ok(())
}

#[tauri::command]
fn auto_sync_state(autosync: State<Arc<AutoSync>>) -> AutoSyncState {
    AutoSyncState {
        on: autosync.is_on(),
        paused: autosync.paused(),
    }
}

async fn send_auto(app: AppHandle, text: String) {
    let (identity, peers, devices, autosync) = {
        let trust = app.state::<TrustState>();
        let Ok(t) = trust.0.as_ref() else {
            return;
        };
        (
            t.identity.clone(),
            t.peers.clone(),
            commands::list_from(&app.state::<Discovery>().list),
            Arc::clone(app.state::<Arc<AutoSync>>().inner()),
        )
    };
    let last_good = app.state::<LastGood>();
    let links = app.state::<Arc<RelayLinks>>();
    let relay_on = app.state::<Arc<RelayControl>>().current().is_some();
    let tls = Tls::pinned(&identity, peers.clone());
    let own_id = identity.device_id();
    let (lan_cfg, cfg) = (commands::lan_config(relay_on), Config::default());
    autosync::send_all(
        &autosync,
        &peers,
        &devices,
        &last_good,
        relay_on,
        text,
        |fp, addrs, text| {
            let (tls, own_id, a, last_good) = (&tls, &own_id, &autosync, &last_good);
            let (lan_cfg, cfg, links) = (&lan_cfg, &cfg, &links);
            async move {
                let id = fp.device_id();
                let msg = uuid::Uuid::new_v4();
                let sent = commands::send_hybrid(
                    &addrs,
                    commands::SEND_LIMIT,
                    |addr| sync::send_to(addr, fp, own_id, tls, msg, text.clone(), lan_cfg),
                    relay_on.then_some(|| {
                        sync::send_relay(links, fp, own_id, tls, msg, text.clone(), cfg)
                    }),
                )
                .await;
                if let Ok(route) = sent {
                    remember(last_good, &id, route);
                }
                a.record_send(&id, sent.is_ok());
            }
        },
    )
    .await;
}

#[cfg(desktop)]
fn synced_writer(_app: &AppHandle) -> impl Fn(&str) + Send + 'static {
    |text: &str| {
        if let Ok(mut cb) = SystemClipboard::new() {
            let _ = cb.write_text_no_cloud(text);
        }
    }
}

#[cfg(mobile)]
fn synced_writer(app: &AppHandle) -> impl Fn(&str) + Send + 'static {
    let app = app.clone();
    move |text: &str| {
        if let Some(bridge) = app.try_state::<Bridge>() {
            let _ = commands::write_to(&mut clipboard::MobileClipboard(bridge.0.clone()), text);
        }
    }
}

fn start_receiver(
    trust: &Result<Trust, String>,
    sink: &Arc<Sink>,
) -> Result<tauri::async_runtime::JoinHandle<()>, String> {
    let t = trust.as_ref().map_err(|_| RECEIVER_UNAVAILABLE)?;
    let tls = Tls::pinned(&t.identity, t.peers.clone());
    let addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, DEFAULT_PORT));
    let listener = tauri::async_runtime::block_on(Listener::bind(addr, &tls))
        .map_err(|_| RECEIVER_UNAVAILABLE)?;
    Ok(tauri::async_runtime::spawn(sync::serve(
        listener,
        t.identity.device_id(),
        t.peers.clone(),
        Arc::clone(sink),
        Config::default(),
    )))
}

#[cfg(target_os = "ios")]
fn restart_receiver(app: &AppHandle, sink: &Arc<Sink>) {
    let state = app.state::<Server>();
    let mut server = state.0.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(h) = server.take() else {
        return;
    };
    h.abort();
    let _ = tauri::async_runtime::block_on(h);
    let started = start_receiver(&app.state::<TrustState>().0, sink);
    *app.state::<Receiver>()
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner) =
        started.as_ref().map(|_| ()).map_err(Clone::clone);
    *server = started.ok();
}

#[cfg(desktop)]
fn tray_status(app: &AppHandle) -> String {
    let autosync = app.state::<Arc<AutoSync>>();
    let peers = app
        .state::<TrustState>()
        .0
        .as_ref()
        .map(|t| t.peers.list())
        .unwrap_or_default();
    let devices = commands::list_from(&app.state::<Discovery>().list);
    let failed = autosync.failed();
    status::status_text(
        &StatusInput {
            receiver_ok: app
                .state::<Receiver>()
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_ok(),
            auto_on: autosync.is_on(),
            start_failed: autosync.start_failed(),
            save_failed: app.state::<SettingsStore>().save_failed(),
            online: peers
                .iter()
                .filter(|p| commands::mdns_addr(&devices, &p.fingerprint.device_id()).is_some())
                .count(),
            paired: peers.len(),
            paused: autosync.paused().len(),
            failed_names: peers
                .iter()
                .filter(|p| failed.contains(&p.fingerprint.device_id()))
                .map(|p| p.name.clone())
                .collect(),
        },
        current_lang(&app.state::<Language>()),
    )
}

#[cfg(desktop)]
fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn shutdown(app: &AppHandle) {
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    if let Some(w) = app
        .state::<Watcher>()
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
    {
        w.stop();
    }
    app.state::<Arc<AutoSync>>().set_on(false);
    let server = app
        .state::<Server>()
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    if let Some(h) = server {
        h.abort();
        let _ = tauri::async_runtime::block_on(h);
    }
    let _ = app.state::<PairingSession>().cancel();
    app.state::<Discovery>().stop();
}

#[cfg(desktop)]
fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    let status = MenuItem::with_id(app, "status", "", false, None::<&str>)?;
    let auto = CheckMenuItem::with_id(app, "auto", "Auto Sync", true, false, None::<&str>)?;
    let lang = current_lang(&app.state::<Language>());
    let show = MenuItem::with_id(app, "show", lang.show_window(), true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", lang.quit(), true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&status, &auto, &show, &quit])?;
    let auto_item = auto.clone();
    let mut builder = TrayIconBuilder::with_id(TRAY)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, e| match e.id().as_ref() {
            "auto" => {
                let on = !app.state::<Arc<AutoSync>>().is_on();
                let _ = switch_auto_sync(app, on);
                let _ = auto_item.set_checked(app.state::<Arc<AutoSync>>().is_on());
            }
            "show" => show_main(app),
            "quit" => {
                shutdown(app);
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    let tray = builder.build(app)?;
    let handle = app.handle().clone();
    std::thread::spawn(move || {
        loop {
            let lang = current_lang(&handle.state::<Language>());
            let _ = show.set_text(lang.show_window());
            let _ = quit.set_text(lang.quit());
            let text = tray_status(&handle);
            let _ = status.set_text(&text);
            let _ = tray.set_tooltip(Some(&text));
            let _ = auto.set_checked(handle.state::<Arc<AutoSync>>().is_on());
            std::thread::sleep(STATUS_EVERY);
        }
    });
    Ok(())
}

fn load_trust(app: &AppHandle, data_dir: Option<&Path>) -> Result<Trust, String> {
    let dir = data_dir.ok_or("paired-device list unavailable")?;
    std::fs::create_dir_all(dir).map_err(|_| "paired-device list unavailable")?;
    commands::load_trust(identity_store(app)?.as_ref(), dir.join("peers.json"))
}

#[cfg(windows)]
fn identity_store(_app: &AppHandle) -> Result<Box<dyn SecretStore>, String> {
    use keystore::credential::{CredentialStore, IDENTITY_TARGET};
    Ok(Box::new(CredentialStore::new(IDENTITY_TARGET)))
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn identity_store(_app: &AppHandle) -> Result<Box<dyn SecretStore>, String> {
    use keystore::keychain::{IDENTITY_ACCOUNT, IDENTITY_SERVICE, KeychainStore};
    Ok(Box::new(KeychainStore::new(
        IDENTITY_SERVICE,
        IDENTITY_ACCOUNT,
    )))
}

#[cfg(target_os = "linux")]
fn identity_store(_app: &AppHandle) -> Result<Box<dyn SecretStore>, String> {
    use keystore::secret_service::{IDENTITY_ACCOUNT, IDENTITY_SERVICE, SecretServiceStore};
    Ok(Box::new(SecretServiceStore::new(
        IDENTITY_SERVICE,
        IDENTITY_ACCOUNT,
    )))
}

#[cfg(target_os = "android")]
fn identity_store(app: &AppHandle) -> Result<Box<dyn SecretStore>, String> {
    use keystore::android::AndroidStore;
    Ok(Box::new(AndroidStore(app.state::<Bridge>().0.clone())))
}

#[cfg(not(any(
    windows,
    target_os = "macos",
    target_os = "linux",
    target_os = "android",
    target_os = "ios"
)))]
fn identity_store(_app: &AppHandle) -> Result<Box<dyn SecretStore>, String> {
    Err("key store unavailable".to_owned())
}

#[cfg(mobile)]
struct Bridge(tauri::plugin::PluginHandle<tauri::Wry>);

#[cfg(target_os = "ios")]
use tauri_plugin_pastevia_ios as _;

#[cfg(target_os = "ios")]
tauri::ios_plugin_binding!(init_plugin_pastevia);

#[cfg(mobile)]
fn mobile_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri::plugin::Builder::new("pastevia")
        .setup(|app, api| {
            #[cfg(target_os = "android")]
            let handle = api.register_android_plugin("com.pastevia.app", "PasteviaPlugin")?;
            #[cfg(target_os = "ios")]
            let handle = api.register_ios_plugin(init_plugin_pastevia)?;
            app.manage(Bridge(handle));
            Ok(())
        })
        .build()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
        show_main(app)
    }));
    #[cfg(desktop)]
    let builder = builder
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updates::Updates::default());
    #[cfg(mobile)]
    let builder = builder.plugin(mobile_plugin());
    builder
        .setup(|app| {
            let data = app.path().app_data_dir().ok();
            let trust = load_trust(app.handle(), data.as_deref());
            let own_id = match &trust {
                Ok(t) => t.identity.device_id(),
                Err(_) => {
                    let path = data.as_ref().map(|d| d.join("device-id"));
                    discovery::id_or_ephemeral(path.as_deref())
                }
            };
            app.manage(Discovery::new(own_id));
            let settings_path = data.as_ref().map(|d| d.join("settings.json"));
            let mut saved = settings_path
                .as_deref()
                .map(settings::load)
                .unwrap_or_default();
            commands::restore_manual(&app.state::<Discovery>().list, &saved.manual);
            if let Ok(t) = &trust {
                saved.paused = settings::paired_only(saved.paused, &t.peers);
            }
            let inbox = Arc::new(Inbox::new(INBOX_CAP));
            if let (Ok(t), Some(d)) = (&trust, &data)
                && let Ok(h) = History::open(
                    &d.join("history.db"),
                    history::history_key(&t.identity.to_bytes()),
                    saved.history_days,
                )
            {
                inbox.attach(h, !saved.history_off);
            }
            tauri::async_runtime::spawn(sync::prune_history(Arc::clone(&inbox)));
            let autosync = Arc::new(AutoSync::new());
            for id in &saved.paused {
                autosync.set_paused(id, true);
            }
            let images = Arc::new(Images::new(IMAGE_CAP));
            app.manage(Arc::clone(&images));
            let current = Arc::clone(&autosync);
            let peers = trust.as_ref().ok().map(|t| t.peers.clone());
            let claim = move |id: &str, text: &str| {
                let paired = peers
                    .as_ref()
                    .is_some_and(|p| commands::paired_id(p, id).is_ok());
                if !paired {
                    current.forget(id);
                }
                current.claim(id, text)
            };
            let sink = Arc::new(Sink::new(
                Arc::clone(&inbox),
                images,
                Arc::clone(&autosync),
                sync::serial_writer(claim, synced_writer(app.handle())),
            ));
            let sink_members = Arc::clone(&sink);
            let relay_control = Arc::new(RelayControl::new(saved.relay.clone()));
            let relay_links = Arc::new(RelayLinks::default());
            if let Ok(t) = &trust {
                spawn_relay(t, &relay_control, &relay_links, &sink);
            }
            app.manage(Arc::clone(&relay_control));
            app.manage(relay_links);
            let server = start_receiver(&trust, &sink);
            app.manage(Receiver(Mutex::new(
                server.as_ref().map(|_| ()).map_err(Clone::clone),
            )));
            app.manage(Server(Mutex::new(server.ok())));
            let (tx, rx) = watch::channel(None);
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(autosync::run_sender(rx, move |text| {
                send_auto(handle.clone(), text)
            }));
            app.manage::<Outgoing>(Arc::new(tx));
            app.manage(autosync);
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            app.manage(Watcher(Mutex::new(None)));
            #[cfg(target_os = "linux")]
            app.manage(ClipboardOwner {
                _clipboard: Mutex::new(SystemClipboard::new().ok()),
            });
            app.manage(inbox);
            app.manage(LastGood::default());
            app.manage(TrustState(trust));
            #[cfg(not(target_os = "ios"))]
            let pairing = PairingSession::new(PAIR_PORT).on_paired(move || relay_control.restart());
            #[cfg(target_os = "ios")]
            let pairing = {
                let handle = app.handle().clone();
                let rebound = std::sync::atomic::AtomicBool::new(false);
                PairingSession::new(PAIR_PORT).on_paired(move || {
                    relay_control.restart();
                    if rebound.swap(true, std::sync::atomic::Ordering::SeqCst) {
                        return;
                    }
                    let (handle, sink) = (handle.clone(), Arc::clone(&sink));
                    std::thread::spawn(move || restart_receiver(&handle, &sink));
                })
            };
            app.manage(pairing);
            let name = saved.name.clone().unwrap_or_else(computer_name);
            app.manage(DeviceName(Mutex::new(name)));
            let lang = saved.language.unwrap_or_else(Lang::system);
            app.manage(Language(Mutex::new(lang)));
            let restore = saved.auto_sync;
            app.manage(SettingsStore::new(settings_path, saved));
            let account = start_account(app.handle(), data.as_deref());
            if let Some(account) = account.clone() {
                sink_members.on_members(Box::new(move |from, msg| {
                    let account = Arc::clone(&account);
                    tauri::async_runtime::spawn(async move { account.receive(from, msg).await });
                }));
            }
            app.manage(Accounts(account));
            if restore {
                let _ = switch_auto_sync(app.handle(), true);
            }
            #[cfg(desktop)]
            build_tray(app)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            read_clipboard,
            write_clipboard,
            list_devices,
            add_device,
            remove_device,
            pairing_wait,
            pairing_connect,
            pairing_status,
            pairing_answer,
            pairing_cancel,
            pairing_qr,
            pairing_web,
            list_paired,
            revoke_device,
            send_text,
            list_incoming,
            history_enabled,
            set_history,
            history_days,
            set_history_days,
            update_checks,
            set_update_checks,
            #[cfg(desktop)]
            updates::can_update,
            #[cfg(desktop)]
            updates::find_update,
            #[cfg(desktop)]
            updates::install_update,
            relay_config,
            set_relay,
            account_status,
            account_sign_in,
            account_cancel,
            account_sign_out,
            account_delete,
            account_refresh,
            account_wait,
            account_add,
            account_join,
            account_start,
            account_code,
            account_accept,
            account_stop,
            account_remove,
            account_reset,
            clear_incoming,
            remove_incoming,
            favorite_incoming,
            set_auto_sync,
            sync_clipboard_now,
            set_paused,
            auto_sync_state,
            device_name,
            set_device_name,
            language,
            set_language,
            take_shared,
            send_image,
            list_images,
            image_preview,
            copy_image,
            remove_image,
            send_rich,
            copy_incoming,
            send_file,
            list_files,
            save_file,
            remove_file
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            #[cfg(desktop)]
            if let RunEvent::WindowEvent {
                label,
                event: WindowEvent::CloseRequested { api, .. },
                ..
            } = &event
            {
                api.prevent_close();
                if let Some(w) = app.get_webview_window(label) {
                    let _ = w.hide();
                }
            }
            #[cfg(target_os = "macos")]
            if let RunEvent::Reopen { .. } = event {
                show_main(app);
            }
            if let RunEvent::Exit = event {
                shutdown(app);
            }
        });
}

#[cfg(test)]
fn run_code() -> String {
    let src = include_str!("lib.rs");
    let body = src
        .split("\npub fn run() {")
        .nth(1)
        .expect("`pub fn run() {` not found at column 0 in lib.rs");
    let body = body
        .split("\n#[cfg(test)]")
        .next()
        .expect("split always yields a first part");
    body.lines()
        .map(|l| l.split("//").next().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod capability_tests {
    use std::path::Path;

    fn plugin_grants(dir: &Path) -> (usize, Vec<String>) {
        let mut seen = 0;
        let mut grants = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let file: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            for p in file["permissions"].as_array().unwrap() {
                seen += 1;
                let name = p
                    .as_str()
                    .or_else(|| p["identifier"].as_str())
                    .unwrap_or_default();
                if name.starts_with("pastevia:") {
                    grants.push(name.to_owned());
                }
            }
        }
        (seen, grants)
    }

    #[test]
    fn capability_grants_no_native_plugin_command() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities");
        let (seen, grants) = plugin_grants(&dir);
        assert!(seen > 0);
        assert_eq!(grants, Vec::<String>::new());
    }

    #[test]
    fn plugin_grants_reads_every_file_and_object_entries() {
        let dir = std::env::temp_dir().join(format!("pastevia-cap-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("default.json"),
            r#"{"permissions":["core:default"]}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("mobile.json"),
            r#"{"permissions":["pastevia:default",{"identifier":"pastevia:allow-read-text"}]}"#,
        )
        .unwrap();
        let (seen, mut grants) = plugin_grants(&dir);
        grants.sort();
        assert_eq!(seen, 3);
        assert_eq!(grants, ["pastevia:allow-read-text", "pastevia:default"]);
    }
}

#[cfg(test)]
mod close_to_tray_tests {
    use super::run_code;

    #[test]
    fn close_is_kept_in_the_run_callback() {
        let run = run_code();
        let callback = run
            .split(".run(|app, event|")
            .nth(1)
            .expect("run() has no `.run(|app, event|` callback");
        assert!(callback.contains("WindowEvent::CloseRequested"));
        assert!(callback.contains("prevent_close()"));
        assert!(!run.contains(".on_window_event("));
    }

    #[test]
    fn the_dock_brings_the_window_back() {
        let run: String = run_code().split_whitespace().collect();
        assert!(run.contains(
            "#[cfg(target_os=\"macos\")]ifletRunEvent::Reopen{..}=event{show_main(app);}"
        ));
    }

    #[test]
    fn run_code_drops_comments() {
        let run = run_code();
        assert!(!run.contains("Closing the window keeps the app running"));
        assert!(run.contains("api.prevent_close();"));
    }
}

#[cfg(test)]
mod ios_auto_send_tests {
    fn compact(src: &str) -> String {
        src.chars().filter(|c| !c.is_whitespace()).collect()
    }

    #[test]
    fn only_android_reads_the_clipboard_without_a_tap() {
        let lib = compact(include_str!("lib.rs"));
        let mobile = compact(include_str!("clipboard/mobile.rs"));
        let reader = "asyncfnsync_clipboard_now(app:AppHandle)";
        let android = "#[cfg(target_os=\"android\")]";
        assert_eq!(lib.matches(&format!("{reader}->")).count(), 1);
        assert!(lib.contains(&format!("{android}#[tauri::command]{reader}->")));
        assert!(mobile.contains(&format!("{android}pubfnread_for_sync(")));
    }
}

#[cfg(test)]
mod single_instance_tests {
    use super::run_code;

    #[test]
    fn single_instance_is_the_first_plugin() {
        let run = run_code();
        let chain = run
            .split("tauri::Builder::default()")
            .nth(1)
            .expect("run() does not build with tauri::Builder::default()");
        assert!(
            first_builder_call_is_single_instance(chain),
            "first builder call is not the single-instance plugin"
        );
    }

    fn first_builder_call_is_single_instance(chain: &str) -> bool {
        let compact: String = chain.chars().filter(|c| !c.is_whitespace()).collect();
        compact.starts_with(
            ";#[cfg(desktop)]letbuilder=builder.plugin(tauri_plugin_single_instance::init(",
        )
    }

    #[test]
    fn a_call_before_single_instance_is_caught() {
        let ok = ";\n    #[cfg(desktop)]\n    let builder = builder.plugin(tauri_plugin_single_instance::init(|a, _, _| {";
        assert!(first_builder_call_is_single_instance(ok));
        let setup_first = ";\n    let builder = builder.setup(|_| Ok(()));\n    #[cfg(desktop)]\n    let builder = builder.plugin(tauri_plugin_single_instance::init(";
        assert!(!first_builder_call_is_single_instance(setup_first));
        let chained =
            "\n        .setup(|_| Ok(()))\n        .plugin(tauri_plugin_single_instance::init(";
        assert!(!first_builder_call_is_single_instance(chained));
    }
}

#[cfg(test)]
mod installer_tests {
    use crate::{discovery::DEFAULT_PORT, pairing_session::PAIR_PORT};

    const HOOKS: &str = include_str!("../windows/hooks.nsh");

    fn conf() -> serde_json::Value {
        serde_json::from_str(include_str!("../tauri.conf.json")).unwrap()
    }

    #[test]
    fn versions_agree() {
        let package: serde_json::Value =
            serde_json::from_str(include_str!("../../package.json")).unwrap();
        assert_eq!(package["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(conf()["version"], env!("CARGO_PKG_VERSION"));
    }

    const RELEASE: &str = include_str!("../../.github/workflows/release.yml");

    #[test]
    fn release_uses_only_known_actions_pinned_by_commit() {
        let names: Vec<&str> = RELEASE
            .lines()
            .filter_map(|l| l.trim().trim_start_matches("- ").strip_prefix("uses: "))
            .map(|r| {
                let (name, commit) = r.split_once('@').unwrap();
                assert!(
                    commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()),
                    "not a commit: {r}"
                );
                name
            })
            .collect();
        let setup = [
            "actions/checkout",
            "pnpm/action-setup",
            "actions/setup-node",
        ];
        let (rust, keep) = ("dtolnay/rust-toolchain", "actions/upload-artifact");
        let fetch = "actions/download-artifact";
        let known = [
            &setup[..],
            &[rust, keep],
            &setup,
            &[rust, keep],
            &setup,
            &[fetch, keep],
            &[fetch, "actions/attest"],
        ]
        .concat();
        assert_eq!(names, known);
    }

    #[test]
    fn release_stays_a_draft() {
        let calls: Vec<&str> = RELEASE
            .lines()
            .filter(|l| l.contains("gh "))
            .map(str::trim)
            .collect();
        let create = r##"run: gh release create "$GITHUB_REF_NAME" release/*.exe release/*.dmg release/*.app.tar.gz release/latest.json release/SHA256SUMS.txt --repo "$GITHUB_REPOSITORY" --draft --verify-tag --title "Pastevia ${GITHUB_REF_NAME#v}" --notes-file release/notes.md"##;
        assert_eq!(calls, [create]);
    }

    #[test]
    fn release_checks_tag_and_notes_before_installing() {
        let first = RELEASE.split("pnpm install").next().unwrap();
        for check in [
            r#"run: test "$GITHUB_REF_NAME" = "v$(node -p "require('./package.json').version")""#,
            r##"run: test -s "docs/releases/${GITHUB_REF_NAME#v}.md""##,
        ] {
            assert!(first.lines().any(|l| l.trim() == check), "missing {check}");
        }
    }

    #[test]
    fn only_the_publish_job_can_write() {
        let (build, publish) = RELEASE.split_once("\n  publish:").unwrap();
        assert!(build.contains("\npermissions:\n  contents: read\n"));
        assert_eq!(build.matches("permissions:").count(), 1);
        assert!(!build.contains("write"));
        assert_eq!(publish.matches(": write").count(), 3);
        assert!(!publish.contains("actions/checkout"));
    }

    #[test]
    fn only_the_signing_step_sees_the_update_key() {
        let secret = "secrets.TAURI_SIGNING_PRIVATE_KEY";
        assert_eq!(RELEASE.matches("secrets.").count(), 1);
        let step = RELEASE
            .split("\n      - ")
            .find(|step| step.contains(secret))
            .unwrap();
        assert!(step.starts_with("name: sign the updates\n"));
        let (_, sign) = RELEASE.split_once("\n  sign:").unwrap();
        assert!(sign.contains(secret));
        assert!(sign.contains("pnpm install --frozen-lockfile --ignore-scripts\n"));
    }

    #[test]
    fn updates_come_signed_from_the_latest_release() {
        let updater = &conf()["plugins"]["updater"];
        assert_eq!(
            updater["endpoints"],
            serde_json::json!([
                "https://github.com/patkam/pastevia/releases/latest/download/latest.json"
            ])
        );
        assert_eq!(updater["requireSignedVersion"], true);
        assert!(updater["pubkey"].as_str().unwrap().len() > 100);
        assert!(!conf().to_string().contains("dangerous"));
    }

    type Rule = std::collections::HashMap<String, String>;

    fn parse_rule(line: &str) -> Rule {
        let args = line.split("add rule ").nth(1).unwrap();
        let args = args.trim_end().trim_end_matches('\'');
        let (mut out, mut tok, mut quoted) = (Vec::new(), String::new(), false);
        for c in args.chars() {
            match c {
                '"' => quoted = !quoted,
                ' ' if !quoted => out.push(std::mem::take(&mut tok)),
                _ => tok.push(c),
            }
        }
        out.push(tok);
        out.iter()
            .filter_map(|t| t.split_once('='))
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect()
    }

    fn add_rules() -> Vec<Rule> {
        let post = HOOKS.split("NSIS_HOOK_POSTINSTALL").nth(1).unwrap();
        let post = post.split("!macroend").next().unwrap();
        post.lines()
            .filter(|l| !l.trim_start().starts_with(';') && l.contains("add rule"))
            .map(parse_rule)
            .collect()
    }

    fn loose(r: &Rule) -> Option<String> {
        let want = [
            ("dir", "in"),
            ("action", "allow"),
            ("profile", "private"),
            ("program", r"$INSTDIR\${MAINBINARYNAME}.exe"),
        ];
        want.iter()
            .find(|(k, v)| r.get(*k).map(String::as_str) != Some(*v))
            .map(|(k, v)| format!("{k} must be {v}: {r:?}"))
    }

    #[test]
    fn hook_rules_match_app_ports() {
        let mut got: Vec<_> = add_rules()
            .iter()
            .map(|r| (r["protocol"].clone(), r["localport"].clone()))
            .collect();
        got.sort();
        let mut want = [("TCP", DEFAULT_PORT), ("TCP", PAIR_PORT), ("UDP", 5353)]
            .map(|(p, n)| (p.to_owned(), n.to_string()));
        want.sort();
        assert_eq!(got, want);
    }

    #[test]
    fn every_rule_is_private_and_bound_to_the_app() {
        let rules = add_rules();
        assert_eq!(rules.len(), 3);
        for r in &rules {
            assert_eq!(loose(r), None);
        }
    }

    #[test]
    fn loose_rules_are_rejected() {
        let ok = r#"x 'netsh advfirewall firewall add rule name="P" dir=in action=allow program="$INSTDIR\${MAINBINARYNAME}.exe" protocol=TCP localport=47321 profile=private'"#;
        assert_eq!(loose(&parse_rule(ok)), None);
        let public = ok.replace("profile=private", "profile=private,public");
        assert!(loose(&parse_rule(&public)).is_some());
        let ports = parse_rule(&ok.replace("47321", "47321,1-65535"));
        assert_ne!(ports["localport"], DEFAULT_PORT.to_string());
    }

    #[test]
    fn every_add_rule_checks_its_exit_code() {
        let post = HOOKS.split("NSIS_HOOK_POSTINSTALL").nth(1).unwrap();
        let post = post.split("!macroend").next().unwrap();
        let lines: Vec<&str> = post
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with(';'))
            .collect();
        let adds: Vec<usize> = (0..lines.len())
            .filter(|&i| lines[i].contains("add rule"))
            .collect();
        assert_eq!(adds.len(), 3);
        for i in adds {
            assert_eq!(lines.get(i + 1), Some(&"Pop $0"), "after {}", lines[i]);
            assert_eq!(
                lines.get(i + 2),
                Some(&"${If} $0 != 0"),
                "after {}",
                lines[i]
            );
            let block: Vec<&str> = lines[i + 3..]
                .iter()
                .take_while(|l| **l != "${EndIf}")
                .copied()
                .collect();
            let warn = block.join(" ");
            assert!(
                warn.contains("MessageBox") && warn.contains("/SD IDOK"),
                "no silent-safe warning after {}",
                lines[i]
            );
        }
    }

    #[test]
    fn every_exec_pops_its_result() {
        let lines: Vec<&str> = HOOKS
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with(';'))
            .collect();
        let execs: Vec<usize> = (0..lines.len())
            .filter(|&i| lines[i].starts_with("nsExec::"))
            .collect();
        assert_eq!(
            execs.len(),
            9,
            "3 delete + 3 add on install, 3 delete on uninstall"
        );
        for i in execs {
            assert_eq!(lines.get(i + 1), Some(&"Pop $0"), "after {}", lines[i]);
        }
    }

    #[test]
    fn uninstall_deletes_every_rule() {
        let uninstall = HOOKS.split("NSIS_HOOK_PREUNINSTALL").nth(1).unwrap();
        for r in add_rules() {
            let del = format!("delete rule name=\"{}\"", r["name"]);
            assert!(uninstall.contains(&del), "uninstall lacks {del}");
        }
    }

    #[test]
    fn bundle_is_nsis_per_machine_with_hooks() {
        let b = &conf()["bundle"];
        assert_eq!(b["targets"], serde_json::json!(["nsis"]));
        assert_eq!(b["windows"]["nsis"]["installMode"], "perMachine");
        assert_eq!(b["windows"]["nsis"]["installerHooks"], "windows/hooks.nsh");
    }

    #[test]
    fn csp_is_set_and_strict() {
        let csp = conf()["app"]["security"]["csp"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(csp.contains("default-src 'self'"), "{csp}");
        assert!(!csp.contains("unsafe-eval") && !csp.contains('*'), "{csp}");
    }
}

#[cfg(test)]
mod no_print_tests {
    use std::path::Path;

    fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                rust_files(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    #[test]
    fn product_code_has_no_print_macros() {
        let mut files = Vec::new();
        rust_files(
            Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src")),
            &mut files,
        );
        rust_files(
            Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/proto/src")),
            &mut files,
        );
        assert!(files.len() >= 10, "scanned only {} files", files.len());
        let hits: Vec<_> = files
            .iter()
            .filter(|path| {
                let text = std::fs::read_to_string(path).unwrap();
                let mut parts = text.split("#[cfg(test)]");
                let mut product = parts.next().unwrap_or_default().to_owned();
                for part in parts {
                    let item = part.trim_start();
                    if item.starts_with("mod ") || item.starts_with("pub(crate) mod ") {
                        break;
                    }
                    product.push_str(part);
                }
                ["print!(", "println!(", "eprint!(", "eprintln!(", "dbg!("]
                    .iter()
                    .any(|m| product.contains(m))
            })
            .collect();
        assert!(hits.is_empty(), "{hits:?}");
    }
}

#[cfg(all(test, target_os = "macos"))]
mod mac_name_tests {
    #[test]
    fn computer_name_comes_from_the_system() {
        assert_ne!(super::computer_name(), "Pastevia");
    }
}
