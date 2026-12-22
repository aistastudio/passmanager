//! Тот же клиент OPAQUE, что в приложении. Состояние обмена и ключ остаются внутри WebAssembly.
use base64::{Engine, engine::general_purpose::STANDARD};
use passmanager_sync_protocol::{email, meta, opaque};
use wasm_bindgen::prelude::*;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

#[wasm_bindgen]
#[derive(ZeroizeOnDrop)]
pub struct Login {
    state: Vec<u8>,
    key: Option<[u8; 32]>,
}

#[wasm_bindgen]
impl Login {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Login {
        Login {
            state: vec![],
            key: None,
        }
    }

    pub fn register_start(&mut self, password: String) -> Result<String, JsError> {
        let password = Zeroizing::new(password);
        let (request, state) = opaque::client_registration_start(password.as_bytes())?;
        self.state = state;
        Ok(STANDARD.encode(request))
    }

    pub fn register_finish(&mut self, email: &str, password: String, response: &str) -> Result<String, JsError> {
        let password = Zeroizing::new(password);
        let state = Zeroizing::new(std::mem::take(&mut self.state));
        let mut result = opaque::client_registration_finish(
            password.as_bytes(),
            &state,
            &STANDARD.decode(response)?,
            &email::normalize(email)?,
        )?;
        result.export_key.zeroize();
        Ok(STANDARD.encode(result.upload))
    }

    pub fn start(&mut self, password: String) -> Result<String, JsError> {
        let password = Zeroizing::new(password);
        let (request, state) = opaque::client_login_start(password.as_bytes())?;
        self.state = state;
        Ok(STANDARD.encode(request))
    }

    pub fn finish(&mut self, email: &str, password: String, response: &str) -> Result<String, JsError> {
        let password = Zeroizing::new(password);
        let state = Zeroizing::new(std::mem::take(&mut self.state));
        let mut result = opaque::client_login_finish(
            password.as_bytes(),
            &state,
            &STANDARD.decode(response)?,
            &email::normalize(email)?,
        )?;
        self.key = Some(meta::metadata_key(&result.export_key));
        result.export_key.zeroize();
        result.session_key.zeroize();
        Ok(STANDARD.encode(result.finalization))
    }

    pub fn name(&self, kind: &str, ciphertext: &str) -> Option<String> {
        meta::decrypt_name(self.key.as_ref()?, kind.as_bytes(), ciphertext).ok()
    }
}
