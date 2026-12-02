pub mod clipboard;
pub mod commands;
pub mod discovery;
pub mod keystore;
pub mod pairing_session;
pub mod protocol;
pub mod sync;
pub mod transport;
pub mod watcher;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::Arc;

use clipboard::SystemClipboard;
use commands::{PairedDevice, Trust};
use discovery::{DEFAULT_PORT, Device, Discovery};
use pairing_session::{PAIR_PORT, PairingSession, Status};
use sync::{INBOX_CAP, Inbox, Incoming};
use tauri::{Manager, RunEvent, State};
use transport::{Config, Listener, Tls};

/// The identity and paired devices, or why they could not be loaded.
struct TrustState(Result<Trust, String>);

/// The name other devices see while pairing.
struct DeviceName(String);

/// Whether the incoming-text listener is running.
struct Receiver(Result<(), String>);

const RECEIVER_UNAVAILABLE: &str = "receiver unavailable";

fn trusted(state: &TrustState) -> Result<&Trust, String> {
    state.0.as_ref().map_err(Clone::clone)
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
    session.start_wait(identity, peers, name.0.clone()).await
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
    session.start_connect(ip, t.identity.clone(), t.peers.clone(), name.0.clone())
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

/// Binds the pinned listener and serves it, or says why it cannot.
fn start_receiver(trust: &Result<Trust, String>, inbox: &Arc<Inbox>) -> Result<(), String> {
    let t = trust.as_ref().map_err(|_| RECEIVER_UNAVAILABLE)?;
    let tls = Tls::pinned(&t.identity, t.peers.clone());
    let addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, DEFAULT_PORT));
    let listener = tauri::async_runtime::block_on(Listener::bind(addr, &tls))
        .map_err(|_| RECEIVER_UNAVAILABLE)?;
    tauri::async_runtime::spawn(sync::serve(
        listener,
        t.identity.device_id(),
        t.peers.clone(),
        Arc::clone(inbox),
        Config::default(),
    ));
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
            let inbox = Arc::new(Inbox::new(INBOX_CAP));
            app.manage(Receiver(start_receiver(&trust, &inbox)));
            app.manage(inbox);
            app.manage(TrustState(trust));
            app.manage(PairingSession::new(PAIR_PORT));
            let name = commands::display_name(std::env::var("COMPUTERNAME").ok());
            app.manage(DeviceName(name));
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
            list_incoming
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            // Tauri exits the process without dropping state: send the goodbye now.
            if let RunEvent::Exit = event {
                app.state::<Discovery>().stop();
            }
        });
}
