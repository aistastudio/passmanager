use super::Provider;
use crate::error::{AppError, AppResult};
use std::{ptr, slice, str};
use zeroize::Zeroizing;

unsafe extern "C" {
    fn pm_touch_id_prepare(english: i32);
    fn pm_touch_id_cancel();
    fn pm_touch_id_available() -> i32;
    fn pm_touch_id_seal(
        binding: *const u8,
        binding_len: usize,
        password: *const u8,
        password_len: usize,
        output: *mut *mut u8,
        output_len: *mut usize,
    ) -> i32;
    fn pm_touch_id_free_sealed(buffer: *mut u8);
    fn pm_touch_id_open(
        binding: *const u8,
        binding_len: usize,
        blob: *const u8,
        blob_len: usize,
        output: *mut u8,
        output_capacity: usize,
        output_len: *mut usize,
    ) -> i32;
}

fn check_status(status: i32) -> AppResult<()> {
    let error = match status {
        0 => return Ok(()),
        1 => AppError::new("touch_id_unavailable", "Touch ID недоступен"),
        2 => AppError::new("touch_id_cancelled", "Запрос Touch ID отменён"),
        3 => AppError::new(
            "touch_id_invalidated",
            "Ключ Touch ID повреждён или недействителен. Войдите с мастер-паролем",
        ),
        _ => AppError::new("touch_id_failed", "Не удалось выполнить операцию Touch ID"),
    };
    Err(error)
}

pub(super) struct Native;

impl Provider for Native {
    fn prepare(&self, english: bool) {
        unsafe { pm_touch_id_prepare(i32::from(english)) };
    }

    fn cancel(&self) {
        unsafe { pm_touch_id_cancel() };
    }

    fn available(&self) -> AppResult<()> {
        check_status(unsafe { pm_touch_id_available() })
    }

    fn seal(&self, binding: &[u8], password: &str) -> AppResult<Vec<u8>> {
        let mut output = ptr::null_mut();
        let mut output_len = 0;
        // Swift owns the allocated envelope until pm_touch_id_free_sealed. The input
        // slices and result pointers are valid throughout the synchronous call.
        check_status(unsafe {
            pm_touch_id_seal(
                binding.as_ptr(),
                binding.len(),
                password.as_ptr(),
                password.len(),
                &mut output,
                &mut output_len,
            )
        })?;
        if output.is_null() {
            return Err(AppError::new("touch_id_failed", "Не удалось создать ключ Touch ID"));
        }
        let sealed = unsafe { slice::from_raw_parts(output, output_len) }.to_vec();
        unsafe { pm_touch_id_free_sealed(output) };
        Ok(sealed)
    }

    fn open(&self, binding: &[u8], blob: &[u8]) -> AppResult<Zeroizing<String>> {
        // A decoded password cannot exceed the length of its encrypted envelope.
        // The entire output buffer is zeroized even if Swift returns an error.
        let mut password = Zeroizing::new(vec![0u8; blob.len()]);
        let mut password_len = 0;
        check_status(unsafe {
            pm_touch_id_open(
                binding.as_ptr(),
                binding.len(),
                blob.as_ptr(),
                blob.len(),
                password.as_mut_ptr(),
                password.len(),
                &mut password_len,
            )
        })?;
        let password = password
            .get(..password_len)
            .and_then(|bytes| str::from_utf8(bytes).ok())
            .ok_or_else(|| AppError::new("touch_id_invalidated", "Некорректный ключ Touch ID"))?;
        Ok(Zeroizing::new(password.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_envelope_and_cancelled_operations_without_prompting() {
        let provider = Native;
        provider.prepare(false);
        assert_eq!(
            provider.open(b"binding", b"invalid").unwrap_err().code,
            "touch_id_invalidated"
        );
        provider.cancel();
        assert_eq!(
            provider.open(b"binding", b"invalid").unwrap_err().code,
            "touch_id_cancelled"
        );
        assert_eq!(
            provider.seal(b"binding", "password").unwrap_err().code,
            "touch_id_cancelled"
        );
        provider.prepare(false);
    }
}
