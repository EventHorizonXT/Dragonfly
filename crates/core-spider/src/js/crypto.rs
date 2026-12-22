//! Cryptographic and encoding bridge utilities for QuickJS spiders:
//! Base64, MD5, AES-CBC (128/192/256 with PKCS7), and URL percent-encoding.

use aes::cipher::{block_padding::Pkcs7, BlockModeDecrypt, BlockModeEncrypt, KeyIvInit};
use aes::{Aes128, Aes192, Aes256};
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use md5::{Digest, Md5};
use url::form_urlencoded;

type Aes128CbcEnc = cbc::Encryptor<Aes128>;
type Aes192CbcEnc = cbc::Encryptor<Aes192>;
type Aes256CbcEnc = cbc::Encryptor<Aes256>;
type Aes128CbcDec = cbc::Decryptor<Aes128>;
type Aes192CbcDec = cbc::Decryptor<Aes192>;
type Aes256CbcDec = cbc::Decryptor<Aes256>;

pub fn base64_encode(input: &str) -> String {
    STANDARD.encode(input.as_bytes())
}

pub fn base64_decode(input: &str) -> Result<String, String> {
    let cleaned: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let raw = STANDARD
        .decode(&cleaned)
        .or_else(|_| STANDARD_NO_PAD.decode(&cleaned))
        .or_else(|_| URL_SAFE.decode(&cleaned))
        .or_else(|_| URL_SAFE_NO_PAD.decode(&cleaned))
        .map_err(|e| format!("Invalid Base64: {e}"))?;
    String::from_utf8(raw).map_err(|e| format!("Decoded Base64 is not UTF-8: {e}"))
}

pub fn md5_hex(input: &str) -> String {
    let mut hasher = Md5::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn aes_cbc_encrypt_b64(plaintext: &str, key: &str, iv: &str) -> Result<String, String> {
    let key_bytes = key.as_bytes();
    let iv_bytes = iv.as_bytes();
    if iv_bytes.len() != 16 {
        return Err(format!(
            "AES-CBC IV must be 16 bytes, got {}",
            iv_bytes.len()
        ));
    }

    let data = plaintext.as_bytes();
    let mut buf = vec![0u8; data.len() + 16];
    buf[..data.len()].copy_from_slice(data);

    let out_len = match key_bytes.len() {
        16 => Aes128CbcEnc::new_from_slices(key_bytes, iv_bytes)
            .map_err(|e| format!("AES-128 init failed: {e}"))?
            .encrypt_padded::<Pkcs7>(&mut buf, data.len())
            .map_err(|e| format!("AES-128 encrypt failed: {e}"))?
            .len(),
        24 => Aes192CbcEnc::new_from_slices(key_bytes, iv_bytes)
            .map_err(|e| format!("AES-192 init failed: {e}"))?
            .encrypt_padded::<Pkcs7>(&mut buf, data.len())
            .map_err(|e| format!("AES-192 encrypt failed: {e}"))?
            .len(),
        32 => Aes256CbcEnc::new_from_slices(key_bytes, iv_bytes)
            .map_err(|e| format!("AES-256 init failed: {e}"))?
            .encrypt_padded::<Pkcs7>(&mut buf, data.len())
            .map_err(|e| format!("AES-256 encrypt failed: {e}"))?
            .len(),
        other => {
            return Err(format!(
                "AES-CBC key must be 16, 24, or 32 bytes, got {other}"
            ));
        }
    };

    Ok(STANDARD.encode(&buf[..out_len]))
}

pub fn aes_cbc_decrypt_b64(ciphertext_b64: &str, key: &str, iv: &str) -> Result<String, String> {
    let key_bytes = key.as_bytes();
    let iv_bytes = iv.as_bytes();
    if iv_bytes.len() != 16 {
        return Err(format!(
            "AES-CBC IV must be 16 bytes, got {}",
            iv_bytes.len()
        ));
    }

    let cleaned: Vec<u8> = ciphertext_b64
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    let mut raw = STANDARD
        .decode(&cleaned)
        .or_else(|_| STANDARD_NO_PAD.decode(&cleaned))
        .map_err(|e| format!("Invalid Base64 ciphertext: {e}"))?;

    let plain_len = match key_bytes.len() {
        16 => Aes128CbcDec::new_from_slices(key_bytes, iv_bytes)
            .map_err(|e| format!("AES-128 init failed: {e}"))?
            .decrypt_padded::<Pkcs7>(&mut raw)
            .map_err(|e| format!("AES-128 decrypt failed: {e}"))?
            .len(),
        24 => Aes192CbcDec::new_from_slices(key_bytes, iv_bytes)
            .map_err(|e| format!("AES-192 init failed: {e}"))?
            .decrypt_padded::<Pkcs7>(&mut raw)
            .map_err(|e| format!("AES-192 decrypt failed: {e}"))?
            .len(),
        32 => Aes256CbcDec::new_from_slices(key_bytes, iv_bytes)
            .map_err(|e| format!("AES-256 init failed: {e}"))?
            .decrypt_padded::<Pkcs7>(&mut raw)
            .map_err(|e| format!("AES-256 decrypt failed: {e}"))?
            .len(),
        other => {
            return Err(format!(
                "AES-CBC key must be 16, 24, or 32 bytes, got {other}"
            ));
        }
    };

    raw.truncate(plain_len);
    String::from_utf8(raw).map_err(|e| format!("Decrypted plaintext is not UTF-8: {e}"))
}

pub fn url_encode(input: &str) -> String {
    form_urlencoded::byte_serialize(input.as_bytes()).collect()
}

pub fn url_decode(input: &str) -> String {
    form_urlencoded::parse(input.as_bytes())
        .map(|(k, v)| {
            if v.is_empty() {
                k.into_owned()
            } else {
                format!("{k}={v}")
            }
        })
        .collect::<Vec<_>>()
        .join("&")
}
