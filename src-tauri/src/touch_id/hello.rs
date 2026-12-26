//! The Passport provider holds an authentication-required wrapping key for each vault
//! enrollment. Only the wrapped content key and authenticated ciphertext go to disk.
use std::mem::{align_of, size_of};
use std::sync::atomic::{AtomicBool, Ordering};

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use sha2::{Digest, Sha256};
use uuid::Uuid;
use windows::Security::Credentials::UI::{UserConsentVerifier, UserConsentVerifierAvailability};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_CANCELLED, HANDLE, HLOCAL, LocalFree, NTE_BAD_DATA, NTE_BAD_KEY_STATE,
    NTE_BAD_KEYSET, NTE_DEVICE_NOT_READY, NTE_NO_KEY, NTE_NOT_FOUND, NTE_NOT_SUPPORTED,
    NTE_USER_CANCELLED,
};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::Cryptography::{
    BCRYPT_OAEP_PADDING_INFO, BCRYPT_RSA_ALGORITHM, BCRYPT_SHA256_ALGORITHM, CERT_KEY_SPEC,
    MS_NGC_KEY_STORAGE_PROVIDER, NCRYPT_ALLOW_DECRYPT_FLAG, NCRYPT_ALLOW_KEY_IMPORT_FLAG,
    NCRYPT_EXPORT_POLICY_PROPERTY, NCRYPT_FLAGS, NCRYPT_HANDLE, NCRYPT_KEY_HANDLE,
    NCRYPT_KEY_USAGE_PROPERTY, NCRYPT_LENGTH_PROPERTY, NCRYPT_PAD_OAEP_FLAG, NCRYPT_PROV_HANDLE,
    NCRYPT_SILENT_FLAG, NCRYPT_USE_CONTEXT_PROPERTY, NCRYPT_WINDOW_HANDLE_PROPERTY,
    NCryptCreatePersistedKey, NCryptDecrypt, NCryptDeleteKey, NCryptEncrypt, NCryptFinalizeKey,
    NCryptFreeObject, NCryptGetProperty, NCryptOpenKey, NCryptOpenStorageProvider,
    NCryptSetProperty,
};
use windows::Win32::Security::{
    GetTokenInformation, OBJECT_SECURITY_INFORMATION, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
use windows::core::{Error, HSTRING, PCWSTR, PWSTR, Result as WinResult, w};
use zeroize::Zeroizing;

use super::{Provider, cancelled, invalidated, unavailable};
use crate::error::{AppError, AppResult};

const MAGIC: &[u8; 4] = b"PMH1";
const KEY_ID_LEN: usize = 16;
const RSA_BITS: u32 = 2048;
const RSA_LEN: usize = RSA_BITS as usize / 8;
const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 24;
const TAG_LEN: usize = 16;
const CACHE_TYPE: PCWSTR = w!("NgcCacheType");
const LEGACY_CACHE_TYPE: PCWSTR = w!("NgcCacheTypeProperty");
const AUTH_MANDATORY: u32 = 1;
const REQUIRE_GESTURE: PCWSTR = w!("PinCacheIsGestureRequired");

fn failed() -> AppError {
    AppError::new(
        "touch_id_failed",
        "Не удалось выполнить операцию Windows Hello.",
    )
}

fn missing_key(error: &Error) -> bool {
    matches!(error.code(), NTE_NO_KEY | NTE_BAD_KEYSET | NTE_NOT_FOUND)
}

fn key_error(error: Error) -> AppError {
    match error.code() {
        code if code == NTE_USER_CANCELLED || code == ERROR_CANCELLED.to_hresult() => cancelled(),
        NTE_DEVICE_NOT_READY | NTE_NOT_SUPPORTED => unavailable(),
        NTE_BAD_DATA | NTE_BAD_KEY_STATE => invalidated(),
        _ if missing_key(&error) => invalidated(),
        _ => failed(),
    }
}

struct Store(NCRYPT_PROV_HANDLE);

impl Drop for Store {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns the provider handle returned by CNG.
        let _ = unsafe { NCryptFreeObject(NCRYPT_HANDLE(self.0.0)) };
    }
}

impl Store {
    fn open() -> WinResult<Self> {
        let mut handle = NCRYPT_PROV_HANDLE::default();
        // SAFETY: a valid out pointer and a Windows-provided, NUL-terminated provider name.
        unsafe { NCryptOpenStorageProvider(&mut handle, MS_NGC_KEY_STORAGE_PROVIDER, 0) }?;
        Ok(Self(handle))
    }

    fn create(&self, name: &HSTRING) -> WinResult<PassportKey> {
        let mut handle = NCRYPT_KEY_HANDLE::default();
        // SAFETY: the provider is alive and the name and out pointer are valid for the call.
        unsafe {
            NCryptCreatePersistedKey(
                self.0,
                &mut handle,
                BCRYPT_RSA_ALGORITHM,
                name,
                CERT_KEY_SPEC(0),
                NCRYPT_FLAGS(0),
            )
        }?;
        Ok(PassportKey {
            handle,
            discard: true,
        })
    }

    fn key(&self, name: &HSTRING) -> WinResult<PassportKey> {
        let mut handle = NCRYPT_KEY_HANDLE::default();
        // SAFETY: the provider is alive and the name and out pointer are valid for the call.
        unsafe {
            NCryptOpenKey(
                self.0,
                &mut handle,
                name,
                CERT_KEY_SPEC(0),
                NCRYPT_SILENT_FLAG,
            )
        }?;
        Ok(PassportKey {
            handle,
            discard: false,
        })
    }
}

struct PassportKey {
    handle: NCRYPT_KEY_HANDLE,
    discard: bool,
}

impl Drop for PassportKey {
    fn drop(&mut self) {
        // SAFETY: this wrapper is the sole owner. Successful deletion also frees the handle.
        unsafe {
            if self.discard && NCryptDeleteKey(self.handle, NCRYPT_SILENT_FLAG.0).is_ok() {
                return;
            }
            let _ = NCryptFreeObject(NCRYPT_HANDLE(self.handle.0));
        }
    }
}

impl PassportKey {
    fn set(&self, property: PCWSTR, bytes: &[u8]) -> WinResult<()> {
        // SAFETY: the key, NUL-terminated property name and input slice are valid.
        unsafe {
            NCryptSetProperty(
                NCRYPT_HANDLE(self.handle.0),
                property,
                bytes,
                NCRYPT_FLAGS(0),
            )
        }
    }

    fn value(&self, property: PCWSTR) -> Option<u32> {
        let mut bytes = [0; size_of::<u32>()];
        let mut len = 0;
        // SAFETY: the key, NUL-terminated property name and output buffers are valid.
        unsafe {
            NCryptGetProperty(
                NCRYPT_HANDLE(self.handle.0),
                property,
                Some(&mut bytes),
                &mut len,
                OBJECT_SECURITY_INFORMATION(0),
            )
        }
        .ok()?;
        (len as usize == bytes.len()).then(|| u32::from_ne_bytes(bytes))
    }

    fn require_authentication(&self) -> WinResult<()> {
        let mandatory = AUTH_MANDATORY.to_ne_bytes();
        self.set(CACHE_TYPE, &mandatory)
            .or_else(|_| self.set(LEGACY_CACHE_TYPE, &mandatory))
    }

    fn verify_policy(&self) -> AppResult<()> {
        // Reject replacement or imported keys and provider configurations that cannot enforce the prompt.
        let usage = self
            .value(NCRYPT_KEY_USAGE_PROPERTY)
            .ok_or_else(invalidated)?;
        let cache = self
            .value(CACHE_TYPE)
            .or_else(|| self.value(LEGACY_CACHE_TYPE));
        if usage & NCRYPT_ALLOW_DECRYPT_FLAG == 0
            || usage & NCRYPT_ALLOW_KEY_IMPORT_FLAG != 0
            || cache != Some(AUTH_MANDATORY)
            || self.value(NCRYPT_EXPORT_POLICY_PROPERTY) != Some(0)
        {
            return Err(invalidated());
        }
        Ok(())
    }

    fn wrap(&self, key: &[u8; KEY_LEN]) -> AppResult<[u8; RSA_LEN]> {
        let mut wrapped = [0; RSA_LEN];
        let mut len = 0;
        // SAFETY: padding parameters and the input and output buffers outlive this call.
        unsafe {
            NCryptEncrypt(
                self.handle,
                Some(key),
                Some((&padding() as *const BCRYPT_OAEP_PADDING_INFO).cast()),
                Some(&mut wrapped),
                &mut len,
                NCRYPT_PAD_OAEP_FLAG | NCRYPT_SILENT_FLAG,
            )
        }
        .map_err(key_error)?;
        if len as usize != wrapped.len() {
            return Err(failed());
        }
        Ok(wrapped)
    }

    fn unwrap(&self, wrapped: &[u8; RSA_LEN]) -> AppResult<Zeroizing<[u8; RSA_LEN]>> {
        let mut key = Zeroizing::new([0; RSA_LEN]);
        let mut len = 0;
        self.set(REQUIRE_GESTURE, &1u32.to_ne_bytes())
            .map_err(key_error)?;
        // SAFETY: padding parameters and the input and output buffers outlive this call.
        // A full RSA block of output space avoids a second private operation to query its size.
        unsafe {
            NCryptDecrypt(
                self.handle,
                Some(wrapped),
                Some((&padding() as *const BCRYPT_OAEP_PADDING_INFO).cast()),
                Some(key.as_mut()),
                &mut len,
                NCRYPT_PAD_OAEP_FLAG,
            )
        }
        .map_err(key_error)?;
        if len as usize != KEY_LEN {
            return Err(invalidated());
        }
        Ok(key)
    }
}

fn padding() -> BCRYPT_OAEP_PADDING_INFO {
    BCRYPT_OAEP_PADDING_INFO {
        pszAlgId: BCRYPT_SHA256_ALGORITHM,
        ..Default::default()
    }
}

struct Token(HANDLE);

impl Drop for Token {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns a process token handle returned by Windows.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn current_sid() -> WinResult<String> {
    let mut handle = HANDLE::default();
    let mut len = 0;
    // SAFETY: the process pseudohandle and the out pointer are valid.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut handle) }?;
    let token = Token(handle);
    // SAFETY: Windows writes the necessary allocation size even when no buffer is supplied.
    let _ = unsafe { GetTokenInformation(token.0, TokenUser, None, 0, &mut len) };
    if (len as usize) < size_of::<TOKEN_USER>() {
        return Err(Error::from_thread());
    }
    // usize elements supply TOKEN_USER's native alignment.
    const _: () = assert!(align_of::<usize>() >= align_of::<TOKEN_USER>());
    let mut user = vec![0usize; (len as usize).div_ceil(size_of::<usize>())];
    let mut sid = PWSTR::null();
    // SAFETY: the suitably aligned buffer has at least len bytes. The returned SID pointer refers
    // to this allocation. ConvertSidToStringSidW produces a local allocation we release below.
    unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(user.as_mut_ptr().cast()),
            len,
            &mut len,
        )?;
        let info = &*user.as_ptr().cast::<TOKEN_USER>();
        ConvertSidToStringSidW(info.User.Sid, &mut sid)?;
        let string = sid.to_string();
        let _ = LocalFree(Some(HLOCAL(sid.0.cast())));
        Ok(string?)
    }
}

fn key_name(binding: &[u8], id: &[u8; KEY_ID_LEN]) -> AppResult<HSTRING> {
    let sid = current_sid().map_err(|_| unavailable())?;
    let vault = hex::encode(Sha256::digest(binding));
    let id = Uuid::from_bytes(*id).simple();
    Ok(HSTRING::from(format!(
        "{sid}//dev.passmanager.app/vault/{vault}-{id}"
    )))
}

fn available() -> WinResult<bool> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: balances the successful call to RoInitialize on this thread.
            unsafe { RoUninitialize() };
        }
    }
    // SAFETY: this command calls WinRT from a Rust worker thread and balances initialization.
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }?;
    let _apartment = Apartment;
    Ok(UserConsentVerifier::CheckAvailabilityAsync()?.join()?
        == UserConsentVerifierAvailability::Available)
}

struct Envelope<'a> {
    id: &'a [u8; KEY_ID_LEN],
    wrapped_key: &'a [u8; RSA_LEN],
    nonce: &'a [u8; NONCE_LEN],
    ciphertext: &'a [u8],
}

impl<'a> Envelope<'a> {
    fn parse(blob: &'a [u8]) -> AppResult<Self> {
        let record = blob.strip_prefix(MAGIC).ok_or_else(invalidated)?;
        let (id, rest) = record.split_first_chunk().ok_or_else(invalidated)?;
        let (wrapped_key, rest) = rest.split_first_chunk().ok_or_else(invalidated)?;
        let (nonce, ciphertext) = rest.split_first_chunk().ok_or_else(invalidated)?;
        if ciphertext.len() <= TAG_LEN {
            return Err(invalidated());
        }
        Ok(Self {
            id,
            wrapped_key,
            nonce,
            ciphertext,
        })
    }

    fn decrypt(&self, key: &[u8], binding: &[u8]) -> AppResult<Zeroizing<String>> {
        let cipher = XChaCha20Poly1305::new_from_slice(key).map_err(|_| invalidated())?;
        let nonce = XNonce::from(*self.nonce);
        let plaintext = Zeroizing::new(
            cipher
                .decrypt(
                    &nonce,
                    Payload {
                        msg: self.ciphertext,
                        aad: binding,
                    },
                )
                .map_err(|_| invalidated())?,
        );
        let password = std::str::from_utf8(&plaintext).map_err(|_| invalidated())?;
        Ok(Zeroizing::new(password.to_owned()))
    }
}

pub(super) struct Hello {
    window: usize,
    english: AtomicBool,
    cancelled: AtomicBool,
}

impl Hello {
    pub(super) fn new(window: usize) -> Self {
        Self {
            window,
            english: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
        }
    }

    fn check_cancelled(&self) -> AppResult<()> {
        if self.cancelled.load(Ordering::Acquire) {
            Err(cancelled())
        } else {
            Ok(())
        }
    }

    fn set_context(&self, key: &PassportKey, enrolling: bool) -> AppResult<()> {
        let reason = match (self.english.load(Ordering::Acquire), enrolling) {
            (true, true) => "Passmanager: enable Windows Hello for this vault",
            (true, false) => "Passmanager: unlock your vault",
            (false, true) => "Passmanager: включить Windows Hello для базы паролей",
            (false, false) => "Passmanager: открыть базу паролей",
        };
        let message_bytes = reason
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_ne_bytes)
            .collect::<Vec<_>>();
        key.set(NCRYPT_WINDOW_HANDLE_PROPERTY, &self.window.to_ne_bytes())
            .map_err(key_error)?;
        key.set(NCRYPT_USE_CONTEXT_PROPERTY, &message_bytes)
            .map_err(key_error)
    }
}

impl Provider for Hello {
    fn prepare(&self, english: bool) {
        self.english.store(english, Ordering::Release);
        self.cancelled.store(false, Ordering::Release);
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    fn available(&self) -> AppResult<()> {
        if !matches!(available(), Ok(true)) {
            return Err(unavailable());
        }
        Store::open().map(|_| ()).map_err(|_| unavailable())
    }

    fn seal(&self, binding: &[u8], password: &str) -> AppResult<Vec<u8>> {
        self.check_cancelled()?;
        let id = Uuid::new_v4().into_bytes();
        let name = key_name(binding, &id)?;
        let store = Store::open().map_err(|_| unavailable())?;
        let mut key = store.create(&name).map_err(key_error)?;
        key.set(NCRYPT_LENGTH_PROPERTY, &RSA_BITS.to_ne_bytes())
            .map_err(key_error)?;
        key.set(
            NCRYPT_KEY_USAGE_PROPERTY,
            &NCRYPT_ALLOW_DECRYPT_FLAG.to_ne_bytes(),
        )
        .map_err(key_error)?;
        key.require_authentication().map_err(key_error)?;
        self.set_context(&key, true)?;
        self.check_cancelled()?;
        // SAFETY: this is an owned, newly configured key handle.
        unsafe { NCryptFinalizeKey(key.handle, NCRYPT_FLAGS(0)) }.map_err(key_error)?;
        key.verify_policy()?;
        self.check_cancelled()?;

        let mut content_key = Zeroizing::new([0u8; KEY_LEN]);
        let mut nonce = [0; NONCE_LEN];
        getrandom::fill(content_key.as_mut()).map_err(|_| failed())?;
        getrandom::fill(&mut nonce).map_err(|_| failed())?;
        let wrapped_key = key.wrap(&content_key)?;
        // Validate that Hello can unwrap on this machine before committing the binding.
        if key.unwrap(&wrapped_key)?[..KEY_LEN] != content_key[..] {
            return Err(failed());
        }
        self.check_cancelled()?;
        let ciphertext = XChaCha20Poly1305::new_from_slice(content_key.as_ref())
            .map_err(|_| failed())?
            .encrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: password.as_bytes(),
                    aad: binding,
                },
            )
            .map_err(|_| failed())?;
        let record = [MAGIC.as_slice(), &id, &wrapped_key, &nonce, &ciphertext].concat();
        key.discard = false;
        Ok(record)
    }

    fn open(&self, binding: &[u8], blob: &[u8]) -> AppResult<Zeroizing<String>> {
        self.check_cancelled()?;
        let envelope = Envelope::parse(blob)?;
        let name = key_name(binding, envelope.id)?;
        let store = Store::open().map_err(|_| unavailable())?;
        let key = store.key(&name).map_err(key_error)?;
        key.verify_policy()?;
        self.set_context(&key, false)?;
        self.check_cancelled()?;
        let content_key = key.unwrap(envelope.wrapped_key)?;
        self.check_cancelled()?;
        envelope.decrypt(&content_key[..KEY_LEN], binding)
    }

    fn forget(&self, binding: &[u8], blob: &[u8]) {
        let _ = (|| {
            let envelope = Envelope::parse(blob)?;
            let name = key_name(binding, envelope.id)?;
            let store = Store::open().map_err(|_| unavailable())?;
            let mut key = store.key(&name).map_err(key_error)?;
            key.discard = true;
            // Native deletion is silent and best effort. The encrypted disk record is removed
            // even if the user's Hello configuration was removed or turned off.
            drop(key);
            Ok::<_, AppError>(())
        })();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_bad_envelopes_and_cancellation_before_accessing_hello() {
        let provider = Hello::new(0);
        assert_eq!(
            provider.open(b"vault", b"PMH1").unwrap_err().code,
            "touch_id_invalidated"
        );
        provider.cancel();
        assert_eq!(
            provider.open(b"vault", b"PMH1").unwrap_err().code,
            "touch_id_cancelled"
        );
        assert_eq!(
            provider.seal(b"vault", "password").unwrap_err().code,
            "touch_id_cancelled"
        );
    }

    #[test]
    fn envelope_authenticates_the_vault_binding_and_ciphertext() {
        let key = [42; KEY_LEN];
        let nonce = [12; NONCE_LEN];
        let password = "секрет 🔐";
        let cipher = XChaCha20Poly1305::new_from_slice(&key).unwrap();
        let ciphertext = cipher
            .encrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: password.as_bytes(),
                    aad: b"vault-a",
                },
            )
            .unwrap();
        let mut blob = [
            MAGIC.as_slice(),
            &[0; KEY_ID_LEN],
            &[0; RSA_LEN],
            &nonce,
            &ciphertext,
        ]
        .concat();
        let envelope = Envelope::parse(&blob).unwrap();
        assert_eq!(&*envelope.decrypt(&key, b"vault-a").unwrap(), password);
        assert_eq!(
            envelope.decrypt(&key, b"vault-b").unwrap_err().code,
            "touch_id_invalidated"
        );
        *blob.last_mut().unwrap() ^= 1;
        assert_eq!(
            Envelope::parse(&blob)
                .unwrap()
                .decrypt(&key, b"vault-a")
                .unwrap_err()
                .code,
            "touch_id_invalidated"
        );
    }
}
