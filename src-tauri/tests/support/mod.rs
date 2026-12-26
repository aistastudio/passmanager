/// Match the local origin used by Tauri's WebView on each platform.
pub fn local_origin() -> tauri::Url {
    if cfg!(any(windows, target_os = "android")) {
        "http://tauri.localhost"
    } else {
        "tauri://localhost"
    }
    .parse()
    .expect("local Tauri URL")
}
