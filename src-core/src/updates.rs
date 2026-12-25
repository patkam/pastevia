use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use tauri::async_runtime::Mutex;
use tauri::ipc::Channel;
use tauri::utils::config::BundleType;
use tauri::utils::platform::bundle_type;
use tauri::{AppHandle, State};
use tauri_plugin_updater::{Update, UpdaterExt};

const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
const NO_UPDATE: &str = "no update was found";
#[cfg(target_os = "macos")]
const OPEN_ONCE_CLOSED: &str = r#"
for try in $(seq 300); do
  kill -0 "$1" 2>/dev/null || break
  sleep 0.1
done
exec /usr/bin/open "$2"
"#;

#[derive(Default)]
pub struct Updates(Mutex<Option<Update>>);

#[derive(Clone, Serialize)]
pub struct Downloaded {
    received: u64,
    total: Option<u64>,
}

fn is_installed_on_mac(program: &Path) -> bool {
    let path = program.to_string_lossy();
    path.contains(".app/Contents/MacOS/")
        && !path.contains("/AppTranslocation/")
        && !path.starts_with("/Volumes/")
}

fn updates_itself(bundle: Option<BundleType>, program: &Path) -> bool {
    match bundle {
        Some(BundleType::Nsis) => true,
        Some(BundleType::App) => is_installed_on_mac(program),
        _ => false,
    }
}

#[tauri::command]
pub fn can_update() -> bool {
    std::env::current_exe().is_ok_and(|program| updates_itself(bundle_type(), &program))
}

#[tauri::command]
pub async fn find_update(
    app: AppHandle,
    updates: State<'_, Updates>,
) -> Result<Option<String>, String> {
    let mut kept = updates
        .0
        .try_lock()
        .map_err(|_| "an update is being installed")?;
    let hiding = app.clone();
    let found = app
        .updater_builder()
        .timeout(CHECK_TIMEOUT)
        .on_before_exit(move || show_tray(&hiding, false))
        .build()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?;
    let version = found.as_ref().map(|update| update.version.clone());
    *kept = found;
    Ok(version)
}

#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    updates: State<'_, Updates>,
    progress: Channel<Downloaded>,
) -> Result<(), String> {
    let kept = updates.0.lock().await;
    let update = kept.clone().ok_or(NO_UPDATE)?;
    let mut received = 0;
    let installer = update
        .download(
            |size, total| {
                received += size as u64;
                let _ = progress.send(Downloaded { received, total });
            },
            || {},
        )
        .await
        .map_err(|e| e.to_string())?;
    let installed = tauri::async_runtime::spawn_blocking(move || update.install(installer))
        .await
        .map_err(|e| e.to_string())?;
    if let Err(e) = installed {
        show_tray(&app, true);
        return Err(e.to_string());
    }
    open_new_version(&app);
    Ok(())
}

fn show_tray(app: &AppHandle, visible: bool) {
    if let Some(tray) = app.tray_by_id(crate::TRAY) {
        let _ = tray.set_visible(visible);
    }
}

#[cfg(not(target_os = "macos"))]
fn open_new_version(app: &AppHandle) {
    app.request_restart();
}

#[cfg(target_os = "macos")]
fn open_new_version(app: &AppHandle) {
    match open_once_closed() {
        Ok(_) => app.exit(0),
        Err(_) => app.request_restart(),
    }
}

#[cfg(target_os = "macos")]
fn open_once_closed() -> std::io::Result<std::process::Child> {
    use std::os::unix::process::CommandExt;

    let program = std::env::current_exe()?;
    let bundle = program.ancestors().nth(3).unwrap_or(&program);
    std::process::Command::new("/bin/sh")
        .args(["-c", OPEN_ONCE_CLOSED, "open-pastevia"])
        .arg(std::process::id().to_string())
        .arg(bundle)
        .process_group(0)
        .spawn()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROGRAM: &str = "Pastevia.app/Contents/MacOS/pastevia";

    fn on_mac(folder: &str) -> bool {
        updates_itself(Some(BundleType::App), &Path::new(folder).join(PROGRAM))
    }

    #[test]
    fn a_mac_app_updates_only_from_a_folder_it_was_moved_to() {
        assert!(on_mac("/Applications"));
        assert!(on_mac("/Users/someone/Applications"));
        assert!(!on_mac("/Volumes/Pastevia"));
        assert!(!on_mac("/private/var/folders/x/AppTranslocation/1/d"));
        let built = Path::new("/src/target/debug/pastevia");
        assert!(!updates_itself(Some(BundleType::App), built));
    }

    #[test]
    fn only_the_windows_installer_and_the_mac_app_update_themselves() {
        let program = Path::new("pastevia");
        assert!(updates_itself(Some(BundleType::Nsis), program));
        for other in [None, Some(BundleType::Deb), Some(BundleType::AppImage)] {
            assert!(!updates_itself(other, program));
        }
        assert!(!can_update());
    }
}
