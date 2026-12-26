//! User-initiated desktop updates. No account data, vault data, custom server
//! settings, URLs or verification keys are accepted from the webview.
use crate::{
    AppState,
    error::{AppError, AppResult},
    vault::Registry,
};
use reqwest::{Client, Url, redirect::Policy};
use std::time::Duration;
use tauri::{AppHandle, Runtime, State};
use tauri_plugin_updater::{Update, UpdaterExt};

const FEED: &str = "https://github.com/aistastudio/passmanager/releases/latest/download/latest.json";
const MAX_MANIFEST: usize = 128 * 1024;
const MAX_PACKAGE: usize = 256 * 1024 * 1024;

fn public_key() -> Option<&'static str> {
    if !cfg!(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64")
    )) {
        return None;
    }
    option_env!("PASSMANAGER_UPDATER_PUBLIC_KEY")
        .map(str::trim)
        .filter(|key| !key.is_empty())
}

#[derive(serde::Serialize)]
pub(crate) struct UpdateInfo {
    current: &'static str,
    enabled: bool,
}

#[tauri::command]
pub(crate) fn update_info() -> UpdateInfo {
    UpdateInfo {
        current: env!("CARGO_PKG_VERSION"),
        enabled: public_key().is_some(),
    }
}

fn failed() -> AppError {
    AppError::new("update_failed", "Не удалось получить или проверить обновление.")
}

fn redirect_allowed(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && match url.host_str() {
            Some("github.com") => url.path().starts_with("/aistastudio/passmanager/releases/download/"),
            Some("release-assets.githubusercontent.com") => true,
            _ => false,
        }
}

async fn fetch(url: Url, limit: usize, timeout: u64) -> AppResult<Vec<u8>> {
    let client = Client::builder()
        .https_only(true)
        .redirect(Policy::custom(|attempt| {
            if attempt.previous().len() < 5 && redirect_allowed(attempt.url()) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .timeout(Duration::from_secs(timeout))
        .user_agent("Passmanager-Updater")
        .build()
        .map_err(|_| failed())?;
    let mut response = client.get(url).send().await.map_err(|_| failed())?;
    if response.status() != reqwest::StatusCode::OK || response.content_length().is_some_and(|size| size > limit as u64)
    {
        return Err(failed());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| failed())? {
        if chunk.len() > limit - bytes.len() {
            return Err(failed());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn asset_url(version: &str, windows: bool) -> String {
    let filename = if windows {
        format!("Passmanager_{version}_x64-setup.exe")
    } else {
        "Passmanager.app.tar.gz".to_owned()
    };
    format!("https://github.com/aistastudio/passmanager/releases/download/v{version}/{filename}")
}

fn updater<R: Runtime>(app: &AppHandle<R>, key: &str) -> AppResult<tauri_plugin_updater::Updater> {
    app.updater_builder()
        .pubkey(key)
        .endpoints(vec![FEED.parse().map_err(|_| failed())?])
        .map_err(|_| failed())?
        .version_comparator(|current, release| {
            release.version > current && release.version.pre.is_empty() && release.version.build.is_empty()
        })
        .build()
        .map_err(|_| failed())
}

async fn latest<R: Runtime>(app: &AppHandle<R>) -> AppResult<Option<Update>> {
    let key = public_key().ok_or_else(failed)?;
    let raw = fetch(FEED.parse().map_err(|_| failed())?, MAX_MANIFEST, 20).await?;
    let manifest = serde_json::from_slice(&raw).map_err(|_| failed())?;
    // restore_update requires the version to be covered by the artifact's signature.
    let update = updater(app, key)?.restore_update(manifest).map_err(|_| failed())?;
    if let Some(item) = &update {
        if item.signature.trim().is_empty() || item.download_url.as_str() != asset_url(&item.version, cfg!(windows)) {
            return Err(failed());
        }
    }
    Ok(update)
}

#[tauri::command]
pub(crate) async fn check_update<R: Runtime>(app: AppHandle<R>) -> AppResult<Option<String>> {
    Ok(latest(&app).await?.map(|item| item.version))
}

fn check_locked(registry: &Registry) -> AppResult<()> {
    if registry.list().iter().any(|vault| !vault.locked || vault.dirty) {
        return Err(AppError::new(
            "update_unlocked",
            "Перед установкой сохраните изменения и заблокируйте все базы.",
        ));
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn install_update<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    version: String,
) -> AppResult<()> {
    let _install = state.install_operation.try_lock().map_err(|_| failed())?;
    check_locked(&state.registry())?;
    let update = latest(&app)
        .await?
        .filter(|item| item.version == version)
        .ok_or_else(failed)?;
    let package = fetch(update.download_url.clone(), MAX_PACKAGE, 180).await?;
    // The Windows installer exits the app. Do not interrupt a new edit or a sync.
    let _sync = state
        .sync_operation
        .try_lock()
        .map_err(|_| AppError::new("busy", "Дождитесь завершения текущей операции"))?;
    let registry = state.registry();
    check_locked(&registry)?;
    // install verifies both the signature and the signed version before executing.
    update.install(package).map_err(|_| failed())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tauri::test::mock_builder;

    #[test]
    fn only_release_redirects_and_canonical_assets_are_used() {
        for url in [
            "http://release-assets.githubusercontent.com/a",
            "https://github.com/other/passmanager/releases/download/a",
            "https://github.com@outside.invalid/aistastudio/passmanager/releases/download/a",
            "https://release-assets.githubusercontent.com:8443/a",
        ] {
            assert!(!redirect_allowed(&url.parse().unwrap()));
        }
        for windows in [false, true] {
            let url = asset_url("1.2.3", windows);
            assert!(redirect_allowed(&url.parse().unwrap()));
            assert!(url.ends_with(if windows {
                "/Passmanager_1.2.3_x64-setup.exe"
            } else {
                "/Passmanager.app.tar.gz"
            }));
        }
        assert!(redirect_allowed(
            &"https://release-assets.githubusercontent.com/github-production-release-asset/a"
                .parse()
                .unwrap()
        ));
    }

    #[test]
    fn update_requires_all_vaults_to_be_clean_and_locked() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/keepassxc31.kdbx");
        let mut reg = Registry::default();
        let id = reg.add(&path).unwrap().id;
        assert!(check_locked(&reg).is_ok());
        reg.install(&id, crate::vault::open_file(&path, "test").unwrap())
            .unwrap();
        assert_eq!(check_locked(&reg).unwrap_err().code, "update_unlocked");
        reg.idle_lock(Some(&id), Some("editor")).unwrap();
        assert!(check_locked(&reg).is_err());
    }

    #[test]
    fn tauri_verifies_package_and_signed_version_and_refuses_downgrades() {
        // Test-only public key and signature. The disposable signing key was discarded.
        const KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDZBNTdDNUI5MkMwNzNBRjYKUldUMk9nY3N1Y1ZYYXNoeTVER0tlZ0t2OVBxZC9LcGp1NVFGOXMxaldreUJrUzEvOHdIbWdHRHUK";
        const SIG: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVUMk9nY3N1Y1ZYYXZmdVJZWWttdW5sZlZpSGd6WUhBNDVkTlNpUzdxTXJ4dUM0VitOZjFFelRhS3c2SldKbVlkR3JxS2Y3N1ZnL09KRmIvbTkyMUN6SmFMbUpLbGxROGdFPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4MzA2NzY0CWZpbGU6dGVzdC5iaW4JdmVyc2lvbjo0Mi4wLjAKbmZSczBySmxvM2VlUmxFcUl1QnRBcFFlNzhSNDFieXlDY0VONWRaM3R6NGNJRTdvUHhzUW54ZGNYUWh2WWxvaG5YZDZpdEl0bzJzOWVqZm5WQ25LQkE9PQo=";
        let mut context = tauri::test::mock_context(tauri::test::noop_assets());
        let config: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(config["plugins"]["updater"]["requireSignedVersion"], true);
        context
            .config_mut()
            .plugins
            .0
            .insert("updater".into(), config["plugins"]["updater"].clone());
        let app = mock_builder()
            .plugin(tauri_plugin_updater::Builder::new().build())
            .build(context)
            .unwrap();
        let updater = updater(app.handle(), KEY).unwrap();
        let release = |version: &str| {
            updater
                .restore_update(json!({
                    "version": version, "url": asset_url(version, false), "signature": SIG
                }))
                .unwrap()
        };
        let original = b"Passmanager updater regression fixture";
        let update = release("42.0.0").unwrap();
        update.verify(original).unwrap();
        assert!(update.verify(b"truncated").is_err());
        assert!(release("42.0.1").unwrap().verify(original).is_err());
        assert!(release("0.0.1").is_none());
        assert!(release("42.0.0-rc.1").is_none());
    }
}
