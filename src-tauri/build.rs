fn main() {
    // Контекст приложения (в нём ACL для тестов) подтягивает frontendDist.
    // Если фронтенд ещё не собран (голый cargo test), достаточно пустой папки.
    let dist = std::path::Path::new("../dist");
    if !dist.exists() {
        let _ = std::fs::create_dir_all(dist);
    }
    tauri_build::build()
}
