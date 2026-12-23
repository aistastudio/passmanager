//! Справочные адреса основных сетей. Только локальные вычисления, без
//! состояния между запросами. Через IPC выходят только публичные данные.
use bip39::Mnemonic;
use bitcoin::bip32::{DerivationPath, Xpriv};
use bitcoin::secp256k1::Secp256k1;
use bitcoin::{Address, CompressedPublicKey, Network, base58};
use ed25519_dalek::SigningKey;
use serde::Serialize;
use sha3::{Digest, Keccak256};
use zeroize::Zeroizing;

use crate::error::{AppError, AppResult};

#[derive(Serialize)]
pub(crate) struct WalletAddress {
    variant: &'static str,
    path: String,
    address: String,
}

struct PrivateNode(Xpriv);

impl Drop for PrivateNode {
    fn drop(&mut self) {
        self.0.private_key.non_secure_erase();
    }
}

fn invalid_phrase() -> AppError {
    AppError::new("invalid_mnemonic", "Проверьте слова и порядок в seed-фразе BIP-39.")
}

fn derivation_error() -> AppError {
    AppError::new("wallet_derivation", "Не удалось рассчитать адреса.")
}

// Контрольный регистр адреса Ethereum по EIP-55.
fn ethereum_address(bytes: &[u8]) -> String {
    let lowercase = hex::encode(bytes);
    let digest = Keccak256::digest(lowercase.as_bytes());
    let mut address = String::from("0x");
    for (i, c) in lowercase.chars().enumerate() {
        let mask = if i % 2 == 0 { 0x80 } else { 0x08 };
        address.push(if digest[i / 2] & mask != 0 {
            c.to_ascii_uppercase()
        } else {
            c
        });
    }
    address
}

#[tauri::command(async)]
pub(crate) fn wallet_addresses(phrase: String, index: u32) -> AppResult<Vec<WalletAddress>> {
    let phrase = Zeroizing::new(phrase);
    if phrase.len() > 4096 {
        return Err(invalid_phrase());
    }
    if index >= 1 << 31 {
        return Err(AppError::invalid("Индекс за пределами диапазона BIP-32."));
    }
    let mnemonic = Mnemonic::parse(phrase.as_str()).map_err(|_| invalid_phrase())?;
    let seed = Zeroizing::new(mnemonic.to_seed_normalized(""));
    let secp = Secp256k1::new();
    let master = PrivateNode(Xpriv::new_master(Network::Bitcoin, &seed[..]).map_err(|_| derivation_error())?);
    let mut rows = Vec::with_capacity(9);
    let public = |path: &str| -> AppResult<CompressedPublicKey> {
        let derivation = path.parse::<DerivationPath>().map_err(|_| derivation_error())?;
        let child = PrivateNode(
            master
                .0
                .derive_priv(&secp, &derivation)
                .map_err(|_| derivation_error())?,
        );
        Ok(CompressedPublicKey(child.0.private_key.public_key(&secp)))
    };
    for (variant, path) in [
        ("evm", format!("m/44'/60'/0'/0/{index}")),
        ("ledger", format!("m/44'/60'/{index}'/0/0")),
        ("tron", format!("m/44'/195'/0'/0/{index}")),
    ] {
        let key = public(&path)?.0.serialize_uncompressed();
        let hash = Keccak256::digest(&key[1..]);
        let address = if variant == "tron" {
            let mut payload = [0x41; 21];
            payload[1..].copy_from_slice(&hash[12..]);
            base58::encode_check(&payload)
        } else {
            ethereum_address(&hash[12..])
        };
        rows.push(WalletAddress { variant, path, address });
    }
    for (purpose, variant) in [(84, "segwit"), (86, "taproot"), (49, "nested"), (44, "legacy")] {
        let path = format!("m/{purpose}'/0'/0'/0/{index}");
        let pk = public(&path)?;
        let address = match purpose {
            84 => Address::p2wpkh(&pk, Network::Bitcoin),
            86 => Address::p2tr(&secp, pk.0.x_only_public_key().0, None, Network::Bitcoin),
            49 => Address::p2shwpkh(&pk, Network::Bitcoin),
            44 => Address::p2pkh(pk, Network::Bitcoin),
            _ => unreachable!(),
        }
        .to_string();
        rows.push(WalletAddress { variant, path, address });
    }
    let components = [44, 501, index, 0];
    for (variant, parts) in [("solana", &components[..]), ("solanaShort", &components[..3])] {
        let key = Zeroizing::new(slip10_ed25519::derive_ed25519_private_key(&seed[..], parts));
        let pk = SigningKey::from_bytes(&key).verifying_key();
        let path = parts.iter().fold(String::from("m"), |path, n| format!("{path}/{n}'"));
        rows.push(WalletAddress {
            variant,
            path,
            address: base58::encode(pk.as_bytes()),
        });
    }
    Ok(rows)
}
