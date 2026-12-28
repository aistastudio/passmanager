//! Per-user Chromium registrations. Installed only after explicit desktop opt-in.
use super::EXTENSION;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const NAME: &str = "dev.passmanager.browser";
const FILE: &str = "dev.passmanager.browser.json";
const DESCRIPTION: &str = "Passmanager Desktop";

fn manifest(exe: &Path) -> io::Result<Vec<u8>> {
    let path = exe.to_str().ok_or(io::ErrorKind::InvalidData)?;
    serde_json::to_vec_pretty(&serde_json::json!({
        "name": NAME, "description": DESCRIPTION, "path": path,
        "type":"stdio", "allowed_origins":[EXTENSION]
    }))
    .map_err(io::Error::other)
}

fn owned(path: &Path) -> io::Result<bool> {
    let meta = match path.symlink_metadata() {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    if meta.is_file() && meta.len() < 32768 {
        let value: serde_json::Value = serde_json::from_slice(&fs::read(path)?).unwrap_or_default();
        if value["name"] == NAME
            && value["description"] == DESCRIPTION
            && value["allowed_origins"] == serde_json::json!([EXTENSION])
        {
            return Ok(true);
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

#[cfg(not(windows))]
fn files(base: &Path) -> Vec<PathBuf> {
    [
        "Google/Chrome",
        "Microsoft Edge",
        "BraveSoftware/Brave-Browser",
    ]
    .map(|vendor| base.join(vendor).join("NativeMessagingHosts").join(FILE))
    .to_vec()
}

#[cfg(windows)]
fn files(base: &Path) -> Vec<PathBuf> {
    vec![base.join("dev.passmanager.app").join(FILE)]
}

#[cfg(windows)]
fn registry_paths() -> [String; 3] {
    [
        r"Google\Chrome",
        r"Microsoft\Edge",
        r"BraveSoftware\Brave-Browser",
    ]
    .map(|vendor| format!(r"Software\{vendor}\NativeMessagingHosts\{NAME}"))
}

#[cfg(windows)]
fn register_windows(path: &Path, install: bool) -> io::Result<()> {
    use windows_registry::CURRENT_USER;
    let value = path.to_str().ok_or(io::ErrorKind::InvalidData)?;
    for registry in registry_paths() {
        if install {
            let key = CURRENT_USER.create(&registry).map_err(io::Error::other)?;
            if key.get_string("").is_ok_and(|v| v != value) {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            key.set_string("", value).map_err(io::Error::other)?;
        } else if let Ok(key) = CURRENT_USER.options().read().write().open(&registry)
            && key.get_string("").as_deref() == Ok(value)
        {
            key.remove_value("").map_err(io::Error::other)?;
        }
    }
    Ok(())
}

fn install_files(paths: &[PathBuf], exe: &Path) -> io::Result<()> {
    let json = manifest(exe)?;
    for path in paths {
        owned(path)?;
    }
    for path in paths {
        fs::create_dir_all(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
        if owned(path)? {
            crate::fsutil::write_atomic(path, &json)
        } else {
            crate::fsutil::write_new(path, &json)
        }
        .map_err(|_| io::ErrorKind::PermissionDenied)?;
    }
    Ok(())
}

fn remove_files(paths: &[PathBuf]) -> io::Result<()> {
    let mut result = Ok(());
    for path in paths {
        let removed =
            owned(path).and_then(|ours| if ours { fs::remove_file(path) } else { Ok(()) });
        result = result.and(removed);
    }
    result
}

fn paths() -> io::Result<(Vec<PathBuf>, PathBuf)> {
    let base = dirs::config_dir().ok_or(io::ErrorKind::NotFound)?;
    Ok((
        files(&base),
        base.join("dev.passmanager.app").join("browser-enabled-v1"),
    ))
}

fn opted_in(marker: &Path) -> bool {
    marker
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() == 1)
        && fs::read(marker).is_ok_and(|v| v == b"1")
}

fn set_opt_in(marker: &Path, enabled: bool) -> io::Result<()> {
    if enabled {
        fs::create_dir_all(marker.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
        crate::fsutil::write_atomic(marker, b"1")
            .map_err(|_| io::ErrorKind::PermissionDenied.into())
    } else {
        match fs::remove_file(marker) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}

pub(super) fn needs_cleanup() -> bool {
    paths().is_ok_and(|(paths, marker)| {
        opted_in(&marker) || paths.iter().any(|p| owned(p).unwrap_or(false))
    })
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Registration {
    Disabled,
    Ready,
    Repair,
    Cleanup,
}

fn inspect(paths: &[PathBuf], marker: &Path, exe: &Path) -> Registration {
    if !opted_in(marker) {
        return if paths.iter().any(|p| owned(p).unwrap_or(false)) {
            Registration::Cleanup
        } else {
            Registration::Disabled
        };
    }
    // A previous installation can still own the manifests. Never silently
    // redirect the browser or start a listener for a different executable.
    if manifest(exe).is_ok_and(|json| {
        paths
            .iter()
            .all(|p| owned(p).unwrap_or(false) && fs::read(p).is_ok_and(|bytes| bytes == json))
    }) {
        Registration::Ready
    } else {
        Registration::Repair
    }
}

pub(super) fn status() -> Registration {
    let Ok((paths, marker)) = paths() else {
        return Registration::Disabled;
    };
    let Ok(exe) = std::env::current_exe() else {
        return Registration::Disabled;
    };
    let state = inspect(&paths, &marker, &exe);
    #[cfg(windows)]
    if state == Registration::Ready
        && !registry_paths().iter().all(|key| {
            windows_registry::CURRENT_USER
                .open(key)
                .and_then(|k| k.get_string(""))
                .is_ok_and(|s| Path::new(&s) == paths[0])
        })
    {
        return Registration::Repair;
    }
    state
}

pub(super) fn set(install: bool) -> io::Result<()> {
    let (paths, marker) = paths()?;
    // Remove persisted permission before any operation that can fail partway.
    let disabled = set_opt_in(&marker, false);
    if install {
        disabled?;
        install_files(&paths, &std::env::current_exe()?)?;
        #[cfg(windows)]
        register_windows(&paths[0], true)?;
        set_opt_in(&marker, true)
    } else {
        #[cfg(windows)]
        let disabled = disabled.and(register_windows(&paths[0], false));
        disabled.and(remove_files(&paths))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moved_installation_needs_explicit_repair_without_removing_existing_settings() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("enabled");
        let paths = files(dir.path());
        let old = dir.path().join("local-build");
        let installed = dir.path().join("installed");
        assert_eq!(inspect(&paths, &marker, &installed), Registration::Disabled);
        install_files(&paths, &old).unwrap();
        set_opt_in(&marker, true).unwrap();
        assert_eq!(inspect(&paths, &marker, &old), Registration::Ready);
        assert_eq!(inspect(&paths, &marker, &installed), Registration::Repair);
        assert_eq!(fs::read(&paths[0]).unwrap(), manifest(&old).unwrap());
        install_files(&paths, &installed).unwrap();
        assert_eq!(inspect(&paths, &marker, &installed), Registration::Ready);
        fs::remove_file(&paths[0]).unwrap();
        assert_eq!(inspect(&paths, &marker, &installed), Registration::Repair);
        install_files(&paths, &installed).unwrap();
        set_opt_in(&marker, false).unwrap();
        assert_eq!(inspect(&paths, &marker, &installed), Registration::Cleanup);
    }

    #[test]
    fn opt_in_is_separate_from_browser_files_and_removed_first() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("enabled");
        let paths = files(dir.path());
        install_files(&paths, &dir.path().join("desktop")).unwrap();
        assert!(!opted_in(&marker));
        set_opt_in(&marker, true).unwrap();
        assert!(opted_in(&marker));
        set_opt_in(&marker, false).unwrap();
        assert!(paths.iter().all(|p| p.exists()));
        assert!(!opted_in(&marker));
    }

    #[test]
    fn only_own_manifests_are_registered_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let paths = files(dir.path());
        let exe = dir.path().join("Passmanager Desktop");
        install_files(&paths, &exe).unwrap();
        for path in &paths {
            let value: serde_json::Value =
                serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            assert_eq!(value["path"], exe.to_str().unwrap());
            assert_eq!(value["allowed_origins"], serde_json::json!([EXTENSION]));
        }
        remove_files(&paths).unwrap();
        assert!(paths.iter().all(|p| !p.exists()));
        fs::write(&paths[0], b"unrelated").unwrap();
        assert!(install_files(&paths, &exe).is_err());
        assert!(remove_files(&paths).is_err());
        assert_eq!(fs::read(&paths[0]).unwrap(), b"unrelated");
    }
}
