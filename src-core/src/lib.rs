pub mod clipboard;
pub mod commands;
pub mod discovery;
pub mod keystore;
pub mod protocol;
pub mod transport;
pub mod watcher;

use clipboard::SystemClipboard;
use discovery::{Device, Discovery};
use tauri::{Manager, RunEvent, State};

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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let path = app.path().app_data_dir().ok().map(|d| d.join("device-id"));
            app.manage(Discovery::new(discovery::id_or_ephemeral(path.as_deref())));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            read_clipboard,
            write_clipboard,
            list_devices,
            add_device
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
