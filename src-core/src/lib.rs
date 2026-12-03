pub mod autosync;
pub mod clipboard;
pub mod commands;
pub mod discovery;
pub mod keystore;
pub mod pairing_session;
pub mod protocol;
pub mod settings;
pub mod status;
pub mod sync;
pub mod transport;
pub mod watcher;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use autosync::AutoSync;
use clipboard::SystemClipboard;
use commands::{AutoSyncState, PairedDevice, Trust};
use discovery::{DEFAULT_PORT, Device, Discovery};
use pairing_session::{PAIR_PORT, PairingSession, Status};
use settings::SettingsStore;
use status::StatusInput;
use sync::{INBOX_CAP, Inbox, Incoming, Sink};
use tauri::menu::{CheckMenuItem, Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent, State, WindowEvent};
use tokio::sync::watch;
use transport::{Config, Listener, Tls};

/// The identity and paired devices, or why they could not be loaded.
struct TrustState(Result<Trust, String>);

/// The name other devices see while pairing.
struct DeviceName(Mutex<String>);

/// The incoming-text listener task; taken and aborted on quit.
struct Server(Mutex<Option<tauri::async_runtime::JoinHandle<()>>>);

const STATUS_EVERY: Duration = Duration::from_secs(2);

/// Whether the incoming-text listener is running.
struct Receiver(Result<(), String>);

const RECEIVER_UNAVAILABLE: &str = "receiver unavailable";
const AUTO_SYNC_UNAVAILABLE: &str = "auto sync unavailable";

/// The clipboard watcher, running only while auto sync is on.
#[cfg(windows)]
struct Watcher(Mutex<Option<watcher::WindowsWatcher>>);

/// Feeds user copies to the auto-sync sender task (latest wins).
struct Outgoing(Arc<watch::Sender<Option<String>>>);

fn trusted(state: &TrustState) -> Result<&Trust, String> {
    state.0.as_ref().map_err(Clone::clone)
}

fn current_name(name: &DeviceName) -> String {
    name.0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

fn computer_name() -> String {
    commands::display_name(std::env::var("COMPUTERNAME").ok())
}

#[tauri::command]
fn read_clipboard() -> Result<String, String> {
    commands::read_from(&mut SystemClipboard::new().map_err(|e| e.to_string())?)
}

#[tauri::command]
fn write_clipboard(text: String) -> Result<(), String> {
    commands::write_to(
        &mut SystemClipboard::new().map_err(|e| e.to_string())?,
        &text,
    )
}

#[tauri::command]
fn list_devices(state: State<Discovery>) -> Vec<Device> {
    commands::list_from(&state.list)
}

#[tauri::command]
fn add_device(state: State<Discovery>, addr: String) -> Result<(), String> {
    commands::add_to(&state.list, &addr)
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
        .start_wait(identity, peers, current_name(&name))
        .await
}

// Async so it runs on the runtime the pairing task is spawned on.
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
fn list_paired(trust: State<TrustState>) -> Result<Vec<PairedDevice>, String> {
    Ok(commands::list_paired_from(&trusted(&trust)?.peers))
}

#[tauri::command]
fn revoke_device(trust: State<TrustState>, id: String) -> Result<(), String> {
    commands::revoke_from(&trusted(&trust)?.peers, &id)
}

#[tauri::command]
async fn send_text(
    trust: State<'_, TrustState>,
    discovery: State<'_, Discovery>,
    id: String,
    text: String,
) -> Result<(), String> {
    let t = trusted(&trust)?;
    let devices = commands::list_from(&discovery.list);
    let (fp, addr) = commands::send_target(&t.peers, &devices, &id)?;
    let tls = Tls::pinned(&t.identity, t.peers.clone());
    sync::send_to(
        addr,
        fp,
        &t.identity.device_id(),
        &tls,
        text,
        &Config::default(),
    )
    .await
    .map_err(str::to_owned)
}

#[tauri::command]
fn list_incoming(
    receiver: State<Receiver>,
    inbox: State<Arc<Inbox>>,
) -> Result<Vec<Incoming>, String> {
    receiver.0.clone().map(|()| inbox.list())
}

/// The one Auto Sync switch, for the command and the tray. On: start the
/// watcher, save, then turn on, so any failure leaves auto sync off. Off:
/// stop the watcher first, even when the save then fails, so the clipboard
/// is not read once the user said off.
#[cfg(windows)]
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
    // Without an identity nothing can be sent: do not watch the clipboard.
    if app.state::<TrustState>().0.is_err() {
        autosync.set_start_failed(true);
        return Err(AUTO_SYNC_UNAVAILABLE.to_owned());
    }
    let started = running.is_none();
    if started {
        let (a, tx) = (
            Arc::clone(&autosync),
            Arc::clone(&app.state::<Outgoing>().0),
        );
        let Ok(w) = watcher::WindowsWatcher::start(move |text| {
            if a.outgoing(&text) {
                tx.send_replace(Some(text));
            }
        }) else {
            autosync.set_start_failed(true);
            return Err(AUTO_SYNC_UNAVAILABLE.to_owned());
        };
        *running = Some(w);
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

#[cfg(not(windows))]
fn switch_auto_sync(app: &AppHandle, on: bool) -> Result<(), String> {
    app.state::<Arc<AutoSync>>().set_on(false);
    if on {
        Err(AUTO_SYNC_UNAVAILABLE.to_owned())
    } else {
        app.state::<SettingsStore>().update(|s| s.auto_sync = false)
    }
}

#[tauri::command]
fn set_auto_sync(app: AppHandle, on: bool) -> Result<(), String> {
    switch_auto_sync(&app, on)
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

/// An empty name goes back to the computer name.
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
fn auto_sync_state(autosync: State<Arc<AutoSync>>) -> AutoSyncState {
    AutoSyncState {
        on: autosync.is_on(),
        paused: autosync.paused(),
    }
}

/// Sends one auto-sync text to every current target; failures are dropped.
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
    let tls = Tls::pinned(&identity, peers.clone());
    let own_id = identity.device_id();
    let cfg = Config::default();
    autosync::send_all(&autosync, &peers, &devices, text, |fp, addr, text| {
        let (tls, own_id, cfg, a) = (&tls, &own_id, &cfg, &autosync);
        async move {
            let id = fp.device_id();
            let ok = sync::send_to(addr, fp, own_id, tls, text, cfg)
                .await
                .is_ok();
            a.record_send(&id, ok);
        }
    })
    .await;
}

/// Writes a received text to the clipboard, kept out of Cloud Clipboard.
/// Runs on the serial writer thread.
fn write_synced(text: &str) {
    if let Ok(mut cb) = SystemClipboard::new() {
        let _ = cb.write_text_no_cloud(text);
    }
}

/// Binds the pinned listener and serves it, or says why it cannot.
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

/// The tray line: connection, pause and errors (FR-07).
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
    status::status_text(&StatusInput {
        receiver_ok: app.state::<Receiver>().0.is_ok(),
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
    })
}

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Stops everything that uses the network or the clipboard before the
/// process ends. Every step takes its handle, so a second call is a no-op.
fn shutdown(app: &AppHandle) {
    #[cfg(windows)]
    if let Some(w) = app
        .state::<Watcher>()
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
    {
        w.stop();
    }
    // Memory only: the saved switch is the user's choice for the next start.
    app.state::<Arc<AutoSync>>().set_on(false);
    let server = app
        .state::<Server>()
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    if let Some(h) = server {
        h.abort();
        // Waits until the task is dropped, so the port is closed.
        let _ = tauri::async_runtime::block_on(h);
    }
    let _ = app.state::<PairingSession>().cancel();
    app.state::<Discovery>().stop();
}

/// Status line, Auto Sync switch, show window, quit.
fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    let status = MenuItem::with_id(app, "status", "", false, None::<&str>)?;
    let auto = CheckMenuItem::with_id(app, "auto", "Auto Sync", true, false, None::<&str>)?;
    let show = MenuItem::with_id(app, "show", "เปิดหน้าต่าง", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "ออก", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&status, &auto, &show, &quit])?;
    let auto_item = auto.clone();
    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, e| match e.id().as_ref() {
            "auto" => {
                let on = !app.state::<Arc<AutoSync>>().is_on();
                let _ = switch_auto_sync(app, on);
                // The click toggled the check mark itself; show the real state.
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
    // Menu and tray setters wait for the main thread: keep them off the
    // async runtime, which `shutdown` blocks on from the main thread.
    std::thread::spawn(move || {
        loop {
            let text = tray_status(&handle);
            let _ = status.set_text(&text);
            let _ = tray.set_tooltip(Some(&text));
            let _ = auto.set_checked(handle.state::<Arc<AutoSync>>().is_on());
            std::thread::sleep(STATUS_EVERY);
        }
    });
    Ok(())
}

/// Identity from the Windows Credential Manager, paired devices from app
/// data. A failure disables pairing; nothing is regenerated.
fn load_trust(data_dir: Option<&Path>) -> Result<Trust, String> {
    let dir = data_dir.ok_or("paired-device list unavailable")?;
    std::fs::create_dir_all(dir).map_err(|_| "paired-device list unavailable")?;
    #[cfg(windows)]
    {
        use keystore::credential::{CredentialStore, IDENTITY_TARGET};
        commands::load_trust(
            &CredentialStore::new(IDENTITY_TARGET),
            dir.join("peers.json"),
        )
    }
    #[cfg(not(windows))]
    Err("key store unavailable".to_owned())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            // A second launch exits; this copy shows its window instead.
            show_main(app)
        }))
        .setup(|app| {
            let data = app.path().app_data_dir().ok();
            let trust = load_trust(data.as_deref());
            // The announced id is the one bound to the certificate; without
            // an identity, discovery still runs on the old stored id.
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
            // Without trust the paired list is unknown: keep every pause.
            if let Ok(t) = &trust {
                saved.paused = settings::paired_only(saved.paused, &t.peers);
            }
            let inbox = Arc::new(Inbox::new(INBOX_CAP));
            let autosync = Arc::new(AutoSync::new());
            for id in &saved.paused {
                autosync.set_paused(id, true);
            }
            let sink = Arc::new(Sink::new(
                Arc::clone(&inbox),
                Arc::clone(&autosync),
                sync::serial_writer(write_synced),
            ));
            let server = start_receiver(&trust, &sink);
            app.manage(Receiver(server.as_ref().map(|_| ()).map_err(Clone::clone)));
            app.manage(Server(Mutex::new(server.ok())));
            let (tx, rx) = watch::channel(None);
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(autosync::run_sender(rx, move |text| {
                send_auto(handle.clone(), text)
            }));
            app.manage(Outgoing(Arc::new(tx)));
            app.manage(autosync);
            #[cfg(windows)]
            app.manage(Watcher(Mutex::new(None)));
            app.manage(inbox);
            app.manage(TrustState(trust));
            app.manage(PairingSession::new(PAIR_PORT));
            let name = saved.name.clone().unwrap_or_else(computer_name);
            app.manage(DeviceName(Mutex::new(name)));
            let restore = saved.auto_sync;
            app.manage(SettingsStore::new(settings_path, saved));
            // A failure keeps it off for this run; the tray shows why.
            if restore {
                let _ = switch_auto_sync(app.handle(), true);
            }
            build_tray(app)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            read_clipboard,
            write_clipboard,
            list_devices,
            add_device,
            pairing_wait,
            pairing_connect,
            pairing_status,
            pairing_answer,
            pairing_cancel,
            list_paired,
            revoke_device,
            send_text,
            list_incoming,
            set_auto_sync,
            set_paused,
            auto_sync_state,
            device_name,
            set_device_name
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            // Closing the window keeps the app running in the tray. Handled
            // here, not in on_window_event: its listener is registered
            // asynchronously and misses a close right after launch.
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
            // Tauri exits the process without dropping state: stop the
            // network now (a no-op after the tray's quit already did).
            if let RunEvent::Exit = event {
                shutdown(app);
            }
        });
}

/// The code of `run()` with `//` comments removed, so a source check
/// cannot pass on comment text. Anchored on the definition at column 0.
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
mod close_to_tray_tests {
    use super::run_code;

    /// Window events from the first moments after launch reach the run
    /// callback but not `on_window_event`; a close handled only there lets an
    /// early close destroy the window and end the app.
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

    /// Comment text does not count as code.
    #[test]
    fn run_code_drops_comments() {
        let run = run_code();
        assert!(!run.contains("Closing the window keeps the app running"));
        assert!(run.contains("api.prevent_close();"));
    }
}

#[cfg(test)]
mod single_instance_tests {
    use super::run_code;

    /// The plugin must come before any other plugin or setup, or a second
    /// copy starts its network before it learns it is the second.
    #[test]
    fn single_instance_is_the_first_plugin() {
        let run = run_code();
        let chain = run
            .split("tauri::Builder::default()")
            .nth(1)
            .expect("run() does not build with tauri::Builder::default()");
        assert!(
            chain
                .trim_start()
                .starts_with(".plugin(tauri_plugin_single_instance::init("),
            "first builder call is not the single-instance plugin"
        );
    }
}

#[cfg(test)]
mod installer_tests {
    use crate::{discovery::DEFAULT_PORT, pairing_session::PAIR_PORT};

    const HOOKS: &str = include_str!("../windows/hooks.nsh");

    fn conf() -> serde_json::Value {
        serde_json::from_str(include_str!("../tauri.conf.json")).unwrap()
    }

    type Rule = std::collections::HashMap<String, String>;

    /// The `key=value` arguments of one `netsh ... add rule` line, quotes
    /// removed, so values compare exactly (`profile=private,public` is not
    /// `private`).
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

    /// Add rules in the post-install macro, comment lines skipped.
    fn add_rules() -> Vec<Rule> {
        let post = HOOKS.split("NSIS_HOOK_POSTINSTALL").nth(1).unwrap();
        let post = post.split("!macroend").next().unwrap();
        post.lines()
            .filter(|l| !l.trim_start().starts_with(';') && l.contains("add rule"))
            .map(parse_rule)
            .collect()
    }

    /// Why a rule is looser than Private-only inbound allow for the app.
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

    /// The installer opens exactly the ports the app listens on, one each.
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

    /// No rule may reach Public networks or another program.
    #[test]
    fn every_rule_is_private_and_bound_to_the_app() {
        let rules = add_rules();
        assert_eq!(rules.len(), 3);
        for r in &rules {
            assert_eq!(loose(r), None);
        }
    }

    /// The checks above catch a widened profile or port list.
    #[test]
    fn loose_rules_are_rejected() {
        let ok = r#"x 'netsh advfirewall firewall add rule name="P" dir=in action=allow program="$INSTDIR\${MAINBINARYNAME}.exe" protocol=TCP localport=47321 profile=private'"#;
        assert_eq!(loose(&parse_rule(ok)), None);
        let public = ok.replace("profile=private", "profile=private,public");
        assert!(loose(&parse_rule(&public)).is_some());
        let ports = parse_rule(&ok.replace("47321", "47321,1-65535"));
        assert_ne!(ports["localport"], DEFAULT_PORT.to_string());
    }

    /// A failed `netsh add rule` warns the user instead of passing silently.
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

    /// `nsExec` pushes its exit code; every call pops it at once, so no
    /// stale value is left on the stack for a later `Pop` or check to read.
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

    /// Uninstall removes every rule the install added.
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

    /// The webview loads only the app's own code (no CDN, no eval).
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

    /// Product code must not print: a print can carry clipboard text into a
    /// console or log (NFR-01).
    #[test]
    fn product_code_has_no_print_macros() {
        let mut files = Vec::new();
        rust_files(
            Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src")),
            &mut files,
        );
        assert!(files.len() >= 10, "scanned only {} files", files.len());
        let hits: Vec<_> = files
            .iter()
            .filter(|path| {
                let text = std::fs::read_to_string(path).unwrap();
                // Cut at the first test module, not the first #[cfg(test)]: test-only
                // items inside product code must not hide the code after them.
                // shortcut: product code after a test module is not scanned, upgrade to a syn parse if one appears.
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
