fn main() {
    // Only these app commands get permissions; capabilities grant them explicitly.
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&["read_clipboard", "write_clipboard"]),
    ))
    .expect("failed to run tauri-build");
}
