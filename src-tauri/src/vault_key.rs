use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use keepass::{DatabaseKey, DatabaseVersion};
use quick_xml::{Reader, events::Event, name::QName};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::error::{AppError, AppResult};

const MAX_KEY_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// Shared, zeroized on lock once the last operation using the key finishes.
#[derive(Clone)]
pub struct VaultKey(Arc<Factors>);

struct Factors {
    password: Option<Zeroizing<String>>,
    key_file: Option<Zeroizing<Vec<u8>>>,
}

impl VaultKey {
    pub(crate) fn new(password: &str) -> Self {
        Self::from_secret(Zeroizing::new(password.to_owned()))
    }

    pub(crate) fn from_secret(password: Zeroizing<String>) -> Self {
        Self(Arc::new(Factors {
            password: Some(password),
            key_file: None,
        }))
    }

    pub fn from_factors(
        password: Option<Zeroizing<String>>,
        key_file: Option<&Path>,
    ) -> AppResult<Self> {
        Self::read_factors(password, key_file, None, None)
    }

    pub(crate) fn for_vault(
        password: Option<Zeroizing<String>>,
        key_file: Option<&Path>,
        vault: &Path,
    ) -> AppResult<Self> {
        Self::read_factors(password, key_file, Some(vault), None)
    }

    pub(crate) fn for_new_credentials(
        password: Option<Zeroizing<String>>,
        key_file: Option<&Path>,
        vault: &Path,
        managed_paths: &[PathBuf],
    ) -> AppResult<Self> {
        Self::read_factors(password, key_file, Some(vault), Some(managed_paths))
    }

    pub(crate) fn check_selected_file(
        &self,
        key_file: Option<&Path>,
        vault: &Path,
        managed_paths: &[PathBuf],
    ) -> AppResult<()> {
        if let Some(path) = key_file {
            let current = read_key_file(path, Some(vault), Some(managed_paths))?;
            if self.0.key_file.as_deref() != Some(&*current) {
                return Err(AppError::new(
                    "key_file_changed",
                    "Файл ключа изменился. Выберите его заново.",
                ));
            }
        }
        Ok(())
    }

    fn read_factors(
        password: Option<Zeroizing<String>>,
        key_file: Option<&Path>,
        vault: Option<&Path>,
        managed_paths: Option<&[PathBuf]>,
    ) -> AppResult<Self> {
        if password.is_none() && key_file.is_none() {
            return Err(AppError::invalid(
                "Введите мастер-пароль или выберите файл ключа.",
            ));
        }
        Ok(Self(Arc::new(Factors {
            password,
            key_file: key_file
                .map(|path| read_key_file(path, vault, managed_paths))
                .transpose()?,
        })))
    }

    pub fn uses_key_file(&self) -> bool {
        self.0.key_file.is_some()
    }

    pub(crate) fn password_for_biometric(&self) -> Option<&str> {
        if self.uses_key_file() {
            return None;
        }
        self.0.password.as_ref().map(|secret| secret.as_str())
    }

    pub fn database_key(&self) -> DatabaseKey {
        let mut key = DatabaseKey::new();
        if let Some(password) = &self.0.password {
            key = key.with_password(password.as_str());
        }
        if let Some(key_file) = &self.0.key_file {
            key = key
                .with_keyfile(&mut key_file.as_slice())
                .expect("reading a key from a byte slice cannot fail");
        }
        key
    }
}

fn key_file_read_error() -> AppError {
    AppError::new("key_file_read", "Не удалось прочитать файл ключа.")
}

pub(crate) fn check_managed_location(path: &Path, managed_paths: &[PathBuf]) -> AppResult<()> {
    let is_backup = path.components().any(|component| {
        component
            .as_os_str()
            .to_str()
            .is_some_and(|name| name.eq_ignore_ascii_case(crate::backups::BACKUP_DIRECTORY))
    });
    if is_backup
        || managed_paths.iter().any(|managed| {
            let managed = fs::canonicalize(managed).unwrap_or_else(|_| managed.clone());
            path.starts_with(managed)
        })
    {
        return Err(AppError::new(
            "key_file_managed",
            "Выберите место для файла ключа вне папок, которыми управляет Passmanager.",
        ));
    }
    Ok(())
}

fn read_key_file(
    path: &Path,
    vault: Option<&Path>,
    managed_paths: Option<&[PathBuf]>,
) -> AppResult<Zeroizing<Vec<u8>>> {
    let path = fs::canonicalize(path).map_err(|_| key_file_read_error())?;
    if let Some(managed_paths) = managed_paths {
        check_managed_location(&path, managed_paths)?;
    }
    #[cfg(unix)]
    let file: File = {
        use rustix::fs::{Mode, OFlags, open};
        open(
            &path,
            OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|_| key_file_read_error())?
        .into()
    };
    #[cfg(not(unix))]
    let file = {
        // Check before opening paths that might refer to special files.
        if !fs::metadata(&path).is_ok_and(|metadata| metadata.is_file()) {
            return Err(key_file_read_error());
        }
        File::open(&path).map_err(|_| key_file_read_error())?
    };
    let metadata = file.metadata().map_err(|_| key_file_read_error())?;
    if !metadata.is_file() || metadata.len() > MAX_KEY_FILE_BYTES {
        return Err(key_file_read_error());
    }
    if let Some(vault) = vault
        && same_file(&path, &metadata, vault)
    {
        return Err(AppError::new(
            "key_file_same_as_vault",
            "Выберите файл ключа отдельно от файла базы.",
        ));
    }
    let mut bytes = Zeroizing::new(Vec::new());
    file.take(MAX_KEY_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| key_file_read_error())?;
    if bytes.is_empty() || bytes.len() as u64 > MAX_KEY_FILE_BYTES {
        return Err(key_file_read_error());
    }
    if managed_paths.is_some() && DatabaseVersion::parse(&bytes).is_ok() {
        return Err(AppError::new(
            "key_file_database",
            "Выберите файл ключа вместо базы KeePass.",
        ));
    }
    if let Some(key) = read_xml_key_file(&bytes)? {
        // The library recognizes the 64-hex-digit form as the exact key bytes.
        return Ok(Zeroizing::new(hex::encode_upper(&key[..]).into_bytes()));
    }
    Ok(bytes)
}

fn invalid_xml_key_file() -> AppError {
    AppError::new("key_file_invalid", "Некорректный файл ключа KeePass.")
}

fn read_xml_key_file(bytes: &[u8]) -> AppResult<Option<Zeroizing<[u8; 32]>>> {
    let prefix = bytes
        .strip_prefix(b"\xef\xbb\xbf")
        .unwrap_or(bytes)
        .trim_ascii_start();
    if !prefix.starts_with(b"<") {
        return Ok(None);
    }
    let mut reader = Reader::from_reader(bytes);
    let mut path = Vec::new();
    let mut recognized = false;
    let mut version = None;
    let mut data = None;
    let mut checksum = None;
    loop {
        match reader.read_event() {
            Ok(Event::Start(element)) if path.is_empty() => {
                if recognized {
                    return Err(invalid_xml_key_file());
                }
                if element.name() != QName("KeyFile") {
                    return Ok(None);
                }
                recognized = true;
                path.push("KeyFile");
            }
            Ok(Event::Start(element)) => {
                let name = element.name();
                if path == ["KeyFile", "Meta"] && name == QName("Version") {
                    if version.is_some() {
                        return Err(invalid_xml_key_file());
                    }
                    version = Some(reader.read_text(name).map_err(|_| invalid_xml_key_file())?);
                } else if path == ["KeyFile", "Key"] && name == QName("Data") {
                    if data.is_some() {
                        return Err(invalid_xml_key_file());
                    }
                    if let Some(hash) = element
                        .try_get_attribute("Hash")
                        .map_err(|_| invalid_xml_key_file())?
                    {
                        let mut decoded = [0; 4];
                        hex::decode_to_slice(hash.value.as_bytes(), &mut decoded)
                            .map_err(|_| invalid_xml_key_file())?;
                        checksum = Some(decoded);
                    }
                    data = Some(reader.read_text(name).map_err(|_| invalid_xml_key_file())?);
                } else {
                    if path.len() >= 16 {
                        return Err(invalid_xml_key_file());
                    }
                    path.push(match name.into_inner() {
                        "Key" => "Key",
                        "Meta" => "Meta",
                        _ => "",
                    });
                }
            }
            Ok(Event::Empty(element)) if path.is_empty() => {
                if recognized || element.name() == QName("KeyFile") {
                    return Err(invalid_xml_key_file());
                }
                return Ok(None);
            }
            Ok(Event::End(_)) => {
                path.pop();
            }
            Ok(Event::Text(text)) if path.is_empty() && !text.trim_ascii().is_empty() => {
                if recognized {
                    return Err(invalid_xml_key_file());
                }
                return Ok(None);
            }
            Ok(Event::Eof) => break,
            Err(_) => {
                if recognized
                    || prefix
                        .windows(b"<KeyFile".len())
                        .any(|tag| tag == b"<KeyFile")
                {
                    return Err(invalid_xml_key_file());
                }
                return Ok(None);
            }
            _ => {}
        }
    }
    if !recognized {
        return Ok(None);
    }
    if !path.is_empty() {
        return Err(invalid_xml_key_file());
    }

    let version = version.ok_or_else(invalid_xml_key_file)?;
    let data = data.ok_or_else(invalid_xml_key_file)?;
    let compact = Zeroizing::new(
        data.bytes()
            .filter(|byte| !byte.is_ascii_whitespace())
            .collect::<Vec<_>>(),
    );
    let mut key = Zeroizing::new([0u8; 32]);
    match version.trim_ascii().split_once('.') {
        Some(("1", minor))
            if minor.starts_with('0') && minor.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            let decoded = Zeroizing::new(
                STANDARD
                    .decode(&*compact)
                    .map_err(|_| invalid_xml_key_file())?,
            );
            if decoded.len() != key.len() {
                return Err(invalid_xml_key_file());
            }
            key.copy_from_slice(&decoded);
        }
        Some(("2", "0")) => {
            hex::decode_to_slice(&*compact, key.as_mut()).map_err(|_| invalid_xml_key_file())?;
            if checksum != Some(key_checksum(&key)) {
                return Err(invalid_xml_key_file());
            }
        }
        _ => return Err(invalid_xml_key_file()),
    }
    Ok(Some(key))
}

fn key_checksum(key: &[u8; 32]) -> [u8; 4] {
    let digest = Zeroizing::new(<[u8; 32]>::from(Sha256::digest(key)));
    [digest[0], digest[1], digest[2], digest[3]]
}

fn same_file(key_file: &Path, key_metadata: &fs::Metadata, vault: &Path) -> bool {
    let vault = fs::canonicalize(vault).unwrap_or_else(|_| vault.to_owned());
    if key_file == vault {
        return true;
    }
    #[cfg(unix)]
    if let Ok(vault_metadata) = fs::metadata(&vault) {
        use std::os::unix::fs::MetadataExt;
        return key_metadata.dev() == vault_metadata.dev()
            && key_metadata.ino() == vault_metadata.ino();
    }
    #[cfg(not(unix))]
    let _ = key_metadata;
    false
}

pub(crate) fn create_file(path: &Path) -> AppResult<()> {
    let error = || AppError::new("key_file_create", "Не удалось создать файл ключа.");
    let mut key = Zeroizing::new([0u8; 32]);
    getrandom::fill(key.as_mut()).map_err(|_| error())?;

    // KeePass XML v2 stores a 32-byte key and the first four bytes of its SHA-256 checksum.
    let checksum = Zeroizing::new(hex::encode_upper(key_checksum(&key)));
    let encoded = Zeroizing::new(hex::encode_upper(&key[..]));
    let xml = Zeroizing::new(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<KeyFile>\n\t<Meta>\n\t\t<Version>2.0</Version>\n\t</Meta>\n\t<Key>\n\t\t<Data Hash=\"{}\">\n\t\t\t{} {} {} {}\n\t\t\t{} {} {} {}\n\t\t</Data>\n\t</Key>\n</KeyFile>\n",
        checksum.as_str(),
        &encoded[0..8],
        &encoded[8..16],
        &encoded[16..24],
        &encoded[24..32],
        &encoded[32..40],
        &encoded[40..48],
        &encoded[48..56],
        &encoded[56..64],
    ));
    crate::fsutil::write_new(path, xml.as_bytes()).map_err(|_| error())?;
    if !crate::fsutil::sync_parent(path) {
        return Err(error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_standard_xml_versions_and_rejects_corruption() {
        let key = [39u8; 32];
        let version_one = format!(
            "<KeyFile><Meta><Version>1.00</Version></Meta><Key><Data>\n{}\n</Data></Key></KeyFile>",
            STANDARD.encode(key)
        );
        assert_eq!(
            *read_xml_key_file(version_one.as_bytes()).unwrap().unwrap(),
            key
        );

        let checksum = hex::encode_upper(key_checksum(&key));
        let version_two = format!(
            "<KeyFile><Meta><Version>2.0</Version></Meta><Key><Data Hash=\"{checksum}\">{}</Data></Key></KeyFile>",
            hex::encode_upper(key)
        );
        assert_eq!(
            *read_xml_key_file(version_two.as_bytes()).unwrap().unwrap(),
            key
        );
        for invalid in [
            version_two.replace(&checksum, "00000000"),
            version_two.replace("2.0", "3.0"),
            version_two.replace("</KeyFile>", ""),
            version_two.replace(&format!(" Hash=\"{checksum}\""), ""),
            "<KeyFile/>".into(),
        ] {
            assert!(
                matches!(read_xml_key_file(invalid.as_bytes()), Err(error) if error.code == "key_file_invalid")
            );
        }
        assert!(
            read_xml_key_file(b"<?xml version=\"1.0\"?><Other>arbitrary key material</Other>")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn existing_databases_can_still_unlock_with_kdbx_bytes_used_as_key_material() {
        let dir = tempfile::tempdir().unwrap();
        let key_path = dir.path().join("old-key");
        let vault_path = dir.path().join("vault.kdbx");
        let old_key = include_bytes!("../tests/fixtures/keepassxc31.kdbx");
        fs::write(&key_path, old_key).unwrap();
        let mut config = crate::vault::new_database_config();
        config.kdf_config = keepass::config::KdfConfig::Aes { rounds: 10 };
        let db = keepass::Database::with_config(config);
        let mut data = Vec::new();
        let key = DatabaseKey::new()
            .with_keyfile(&mut old_key.as_slice())
            .unwrap();
        db.save(&mut data, key).unwrap();
        fs::write(&vault_path, data).unwrap();

        assert!(matches!(
            VaultKey::for_new_credentials(None, Some(&key_path), &vault_path, &[]),
            Err(error) if error.code == "key_file_database"
        ));
        let key = VaultKey::for_vault(None, Some(&key_path), &vault_path).unwrap();
        assert!(crate::vault::open_file_with_key(&vault_path, key).is_ok());
    }

    #[test]
    #[ignore = "requires keepassxc-cli"]
    fn generated_key_file_opens_in_keepassxc() {
        let cli = std::env::var_os("KEEPASSXC_CLI_OVERRIDE").unwrap_or_else(|| {
            let mac = Path::new("/Applications/KeePassXC.app/Contents/MacOS/keepassxc-cli");
            if mac.exists() {
                mac.as_os_str().to_owned()
            } else {
                "keepassxc-cli".into()
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let key_path = dir.path().join("test.keyx");
        let vault_path = dir.path().join("test.kdbx");
        create_file(&key_path).unwrap();
        let key = VaultKey::from_factors(None, Some(&key_path)).unwrap();
        let (_, data) =
            crate::vault::create_database_with_key("Key file interoperability", key).unwrap();
        fs::write(&vault_path, data).unwrap();
        let output = std::process::Command::new(cli)
            .args(["db-info", "--no-password", "--key-file"])
            .arg(key_path)
            .arg(vault_path)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("Key file interoperability"));
    }
}
