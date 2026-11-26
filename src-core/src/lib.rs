pub mod clipboard;
pub mod commands;
pub mod watcher;

use clipboard::SystemClipboard;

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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![read_clipboard, write_clipboard])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
