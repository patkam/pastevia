fn main() {
    // Only these app commands get permissions; capabilities grant them explicitly.
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "read_clipboard",
            "write_clipboard",
            "list_devices",
            "add_device",
            "pairing_wait",
            "pairing_connect",
            "pairing_status",
            "pairing_answer",
            "pairing_cancel",
            "list_paired",
            "revoke_device",
            "send_text",
            "list_incoming",
            "set_auto_sync",
            "set_paused",
            "auto_sync_state",
            "device_name",
            "set_device_name",
        ]),
    ))
    .expect("failed to run tauri-build");
}
