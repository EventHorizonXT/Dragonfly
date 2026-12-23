//! Cryptographic and encoding bridge utilities for QuickJS spiders:
//! Base64, Hex, UTF-8, Latin1, MD5, SHA1, SHA256, SHA512, HMAC-*,
//! AES-CBC & AES-ECB (128/192/256 with PKCS7 / ZeroPadding / NoPadding),
//! URL percent-encoding, and GBK/GB18030 helpers.

use aes::cipher::{
    block_padding::Pkcs7, BlockCipherDecrypt, BlockCipherEncrypt, BlockModeDecrypt,
    BlockModeEncrypt, KeyInit, KeyIvInit,
};
use aes::{Aes128, Aes192, Aes256};
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use hmac::{Hmac, Mac};
use md5::{Digest, Md5};
use sha1::Sha1;
use sha2::{Sha256, Sha512};
use url::form_urlencoded;

type Aes128CbcEnc = cbc::Encryptor<Aes128>;
type Aes192CbcEnc = cbc::Encryptor<Aes192>;
type Aes256CbcEnc = cbc::Encryptor<Aes256>;
type Aes128CbcDec = cbc::Decryptor<Aes128>;
type Aes192CbcDec = cbc::Decryptor<Aes192>;
type Aes256CbcDec = cbc::Decryptor<Aes256>;

type HmacMd5 = Hmac<Md5>;
type HmacSha1 = Hmac<Sha1>;
type HmacSha256 = Hmac<Sha256>;
type HmacSha512 = Hmac<Sha512>;

pub fn base64_encode(input: &str) -> String {
    STANDARD.encode(input.as_bytes())
}

pub fn base64_encode_bytes(input: &[u8]) -> String {
    STANDARD.encode(input)
}

pub fn base64_decode_bytes(input: &str) -> Result<Vec<u8>, String> {
    let cleaned: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    STANDARD
        .decode(&cleaned)
        .or_else(|_| STANDARD_NO_PAD.decode(&cleaned))
        .or_else(|_| URL_SAFE.decode(&cleaned))
        .or_else(|_| URL_SAFE_NO_PAD.decode(&cleaned))
        .map_err(|e| format!("Invalid Base64: {e}"))
}

pub fn base64_decode(input: &str) -> Result<String, String> {
    let raw = base64_decode_bytes(input)?;
    match String::from_utf8(raw) {
        Ok(s) => Ok(s),
        Err(err) => Ok(String::from_utf8_lossy(err.as_bytes()).into_owned()),
    }
}

pub fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub fn hex_decode(input: &str) -> Result<Vec<u8>, String> {
    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !clean.len().is_multiple_of(2) {
        return Err("Odd hex string length".into());
    }
    let mut out = Vec::with_capacity(clean.len() / 2);
    for chunk in clean.as_chunks::<2>().0 {
        let hi = (chunk[0] as char)
            .to_digit(16)
            .ok_or_else(|| "Invalid hex character".to_string())?;
        let lo = (chunk[1] as char)
            .to_digit(16)
            .ok_or_else(|| "Invalid hex character".to_string())?;
        out.push(((hi << 4) | lo) as u8);
    }
    Ok(out)
}

pub fn parse_encoded_bytes(data: &str, encoding: &str) -> Result<Vec<u8>, String> {
    match encoding.trim().to_ascii_lowercase().as_str() {
        "hex" => hex_decode(data),
        "base64" | "b64" => base64_decode_bytes(data),
        "latin1" => Ok(data.chars().map(|c| (c as u32 & 0xFF) as u8).collect()),
        _ => Ok(data.as_bytes().to_vec()),
    }
}

pub fn format_encoded_bytes(bytes: &[u8], encoding: &str) -> String {
    match encoding.trim().to_ascii_lowercase().as_str() {
        "hex" => hex_encode(bytes),
        "base64" | "b64" => STANDARD.encode(bytes),
        "latin1" => bytes.iter().map(|&b| b as char).collect(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

pub fn md5_hex(input: &str) -> String {
    hex_encode(&hash_bytes("md5", input.as_bytes()))
}

pub fn hash_bytes(algo: &str, data: &[u8]) -> Vec<u8> {
    match algo.trim().to_ascii_lowercase().as_str() {
        "sha1" | "sha-1" => {
            let mut h = Sha1::new();
            h.update(data);
            h.finalize().to_vec()
        }
        "sha256" | "sha-256" => {
            let mut h = Sha256::new();
            h.update(data);
            h.finalize().to_vec()
        }
        "sha512" | "sha-512" => {
            let mut h = Sha512::new();
            h.update(data);
            h.finalize().to_vec()
        }
        _ => {
            let mut h = Md5::new();
            h.update(data);
            h.finalize().to_vec()
        }
    }
}

pub fn hmac_bytes(algo: &str, data: &[u8], key: &[u8]) -> Result<Vec<u8>, String> {
    match algo.trim().to_ascii_lowercase().as_str() {
        "md5" | "hmac-md5" => {
            let mut m =
                HmacMd5::new_from_slice(key).map_err(|e| format!("HMAC-MD5 key error: {e}"))?;
            m.update(data);
            Ok(m.finalize().into_bytes().to_vec())
        }
        "sha1" | "sha-1" | "hmac-sha1" => {
            let mut m =
                HmacSha1::new_from_slice(key).map_err(|e| format!("HMAC-SHA1 key error: {e}"))?;
            m.update(data);
            Ok(m.finalize().into_bytes().to_vec())
        }
        "sha512" | "sha-512" | "hmac-sha512" => {
            let mut m = HmacSha512::new_from_slice(key)
                .map_err(|e| format!("HMAC-SHA512 key error: {e}"))?;
            m.update(data);
            Ok(m.finalize().into_bytes().to_vec())
        }
        _ => {
            let mut m = HmacSha256::new_from_slice(key)
                .map_err(|e| format!("HMAC-SHA256 key error: {e}"))?;
            m.update(data);
            Ok(m.finalize().into_bytes().to_vec())
        }
    }
}

pub fn aes_encrypt_bytes(
    data: &[u8],
    key_bytes: &[u8],
    iv_bytes: &[u8],
    mode: &str,
    padding: &str,
) -> Result<Vec<u8>, String> {
    let norm_mode = mode.trim().to_ascii_uppercase();
    let norm_pad = padding.trim().to_ascii_lowercase();

    if norm_mode == "ECB" {
        let mut buf = apply_padding(data, &norm_pad)?;
        match key_bytes.len() {
            16 => {
                let c = Aes128::new_from_slice(key_bytes).map_err(|e| e.to_string())?;
                for blk in buf.as_chunks_mut::<16>().0 {
                    c.encrypt_block(blk.into());
                }
            }
            24 => {
                let c = Aes192::new_from_slice(key_bytes).map_err(|e| e.to_string())?;
                for blk in buf.as_chunks_mut::<16>().0 {
                    c.encrypt_block(blk.into());
                }
            }
            32 => {
                let c = Aes256::new_from_slice(key_bytes).map_err(|e| e.to_string())?;
                for blk in buf.as_chunks_mut::<16>().0 {
                    c.encrypt_block(blk.into());
                }
            }
            other => {
                return Err(format!("AES key must be 16, 24, or 32 bytes, got {other}"));
            }
        }
        return Ok(buf);
    }

    // CBC mode
    let iv = normalize_iv_16(iv_bytes)?;
    if norm_pad == "zeropadding" || norm_pad == "zero" || norm_pad == "nopadding" {
        let mut buf = apply_padding(data, &norm_pad)?;
        cbc_encrypt_blocks_in_place(&mut buf, key_bytes, &iv)?;
        return Ok(buf);
    }

    let mut buf = vec![0u8; data.len() + 16];
    buf[..data.len()].copy_from_slice(data);
    let out_len = match key_bytes.len() {
        16 => Aes128CbcEnc::new_from_slices(key_bytes, &iv)
            .map_err(|e| format!("AES-128 init failed: {e}"))?
            .encrypt_padded::<Pkcs7>(&mut buf, data.len())
            .map_err(|e| format!("AES-128 encrypt failed: {e}"))?
            .len(),
        24 => Aes192CbcEnc::new_from_slices(key_bytes, &iv)
            .map_err(|e| format!("AES-192 init failed: {e}"))?
            .encrypt_padded::<Pkcs7>(&mut buf, data.len())
            .map_err(|e| format!("AES-192 encrypt failed: {e}"))?
            .len(),
        32 => Aes256CbcEnc::new_from_slices(key_bytes, &iv)
            .map_err(|e| format!("AES-256 init failed: {e}"))?
            .encrypt_padded::<Pkcs7>(&mut buf, data.len())
            .map_err(|e| format!("AES-256 encrypt failed: {e}"))?
            .len(),
        other => {
            return Err(format!("AES key must be 16, 24, or 32 bytes, got {other}"));
        }
    };
    buf.truncate(out_len);
    Ok(buf)
}

pub fn aes_decrypt_bytes(
    cipher: &[u8],
    key_bytes: &[u8],
    iv_bytes: &[u8],
    mode: &str,
    padding: &str,
) -> Result<Vec<u8>, String> {
    if cipher.is_empty() || !cipher.len().is_multiple_of(16) {
        return Err(format!(
            "AES ciphertext length must be a non-zero multiple of 16, got {}",
            cipher.len()
        ));
    }
    let norm_mode = mode.trim().to_ascii_uppercase();
    let norm_pad = padding.trim().to_ascii_lowercase();

    if norm_mode == "ECB" {
        let mut buf = cipher.to_vec();
        match key_bytes.len() {
            16 => {
                let c = Aes128::new_from_slice(key_bytes).map_err(|e| e.to_string())?;
                for blk in buf.as_chunks_mut::<16>().0 {
                    c.decrypt_block(blk.into());
                }
            }
            24 => {
                let c = Aes192::new_from_slice(key_bytes).map_err(|e| e.to_string())?;
                for blk in buf.as_chunks_mut::<16>().0 {
                    c.decrypt_block(blk.into());
                }
            }
            32 => {
                let c = Aes256::new_from_slice(key_bytes).map_err(|e| e.to_string())?;
                for blk in buf.as_chunks_mut::<16>().0 {
                    c.decrypt_block(blk.into());
                }
            }
            other => {
                return Err(format!("AES key must be 16, 24, or 32 bytes, got {other}"));
            }
        }
        return strip_padding(buf, &norm_pad);
    }

    // CBC mode
    let iv = normalize_iv_16(iv_bytes)?;
    if norm_pad == "zeropadding" || norm_pad == "zero" || norm_pad == "nopadding" {
        let mut buf = cipher.to_vec();
        cbc_decrypt_blocks_in_place(&mut buf, key_bytes, &iv)?;
        return strip_padding(buf, &norm_pad);
    }

    let mut raw = cipher.to_vec();
    let plain_len = match key_bytes.len() {
        16 => Aes128CbcDec::new_from_slices(key_bytes, &iv)
            .map_err(|e| format!("AES-128 init failed: {e}"))?
            .decrypt_padded::<Pkcs7>(&mut raw)
            .map_err(|e| format!("AES-128 decrypt failed: {e}"))?
            .len(),
        24 => Aes192CbcDec::new_from_slices(key_bytes, &iv)
            .map_err(|e| format!("AES-192 init failed: {e}"))?
            .decrypt_padded::<Pkcs7>(&mut raw)
            .map_err(|e| format!("AES-192 decrypt failed: {e}"))?
            .len(),
        32 => Aes256CbcDec::new_from_slices(key_bytes, &iv)
            .map_err(|e| format!("AES-256 init failed: {e}"))?
            .decrypt_padded::<Pkcs7>(&mut raw)
            .map_err(|e| format!("AES-256 decrypt failed: {e}"))?
            .len(),
        other => {
            return Err(format!("AES key must be 16, 24, or 32 bytes, got {other}"));
        }
    };
    raw.truncate(plain_len);
    Ok(raw)
}

fn normalize_iv_16(iv_bytes: &[u8]) -> Result<[u8; 16], String> {
    if iv_bytes.len() == 16 {
        let mut arr = [0u8; 16];
        arr.copy_from_slice(iv_bytes);
        Ok(arr)
    } else if iv_bytes.is_empty() {
        Ok([0u8; 16])
    } else if iv_bytes.len() < 16 {
        let mut arr = [0u8; 16];
        arr[..iv_bytes.len()].copy_from_slice(iv_bytes);
        Ok(arr)
    } else {
        Err(format!(
            "AES-CBC IV must be 16 bytes, got {}",
            iv_bytes.len()
        ))
    }
}

fn apply_padding(data: &[u8], norm_pad: &str) -> Result<Vec<u8>, String> {
    match norm_pad {
        "nopadding" => {
            if !data.len().is_multiple_of(16) {
                return Err("NoPadding requires input length multiple of 16".into());
            }
            Ok(data.to_vec())
        }
        "zeropadding" | "zero" => {
            let rem = data.len() % 16;
            let pad_len = if rem == 0 { 0 } else { 16 - rem };
            let mut buf = Vec::with_capacity(data.len() + pad_len);
            buf.extend_from_slice(data);
            buf.resize(data.len() + pad_len, 0);
            if buf.is_empty() {
                buf.resize(16, 0);
            }
            Ok(buf)
        }
        _ => {
            let pad_len = 16 - (data.len() % 16);
            let mut buf = Vec::with_capacity(data.len() + pad_len);
            buf.extend_from_slice(data);
            buf.resize(data.len() + pad_len, pad_len as u8);
            Ok(buf)
        }
    }
}

fn strip_padding(mut buf: Vec<u8>, norm_pad: &str) -> Result<Vec<u8>, String> {
    match norm_pad {
        "nopadding" => Ok(buf),
        "zeropadding" | "zero" => {
            while buf.last() == Some(&0) {
                buf.pop();
            }
            Ok(buf)
        }
        _ => {
            let Some(&last) = buf.last() else {
                return Ok(buf);
            };
            let pad = last as usize;
            if (1..=16).contains(&pad)
                && pad <= buf.len()
                && buf[buf.len() - pad..].iter().all(|&b| b as usize == pad)
            {
                buf.truncate(buf.len() - pad);
                Ok(buf)
            } else {
                Err("Invalid PKCS7 padding".into())
            }
        }
    }
}

fn cbc_encrypt_blocks_in_place(
    buf: &mut [u8],
    key_bytes: &[u8],
    iv: &[u8; 16],
) -> Result<(), String> {
    let mut prev = *iv;
    for blk in buf.as_chunks_mut::<16>().0 {
        for i in 0..16 {
            blk[i] ^= prev[i];
        }
        match key_bytes.len() {
            16 => Aes128::new_from_slice(key_bytes)
                .map_err(|e| e.to_string())?
                .encrypt_block(blk.into()),
            24 => Aes192::new_from_slice(key_bytes)
                .map_err(|e| e.to_string())?
                .encrypt_block(blk.into()),
            32 => Aes256::new_from_slice(key_bytes)
                .map_err(|e| e.to_string())?
                .encrypt_block(blk.into()),
            other => return Err(format!("AES key must be 16, 24, or 32 bytes, got {other}")),
        }
        prev.copy_from_slice(blk);
    }
    Ok(())
}

fn cbc_decrypt_blocks_in_place(
    buf: &mut [u8],
    key_bytes: &[u8],
    iv: &[u8; 16],
) -> Result<(), String> {
    let mut prev = *iv;
    for blk in buf.as_chunks_mut::<16>().0 {
        let mut ct = [0u8; 16];
        ct.copy_from_slice(blk);
        match key_bytes.len() {
            16 => Aes128::new_from_slice(key_bytes)
                .map_err(|e| e.to_string())?
                .decrypt_block(blk.into()),
            24 => Aes192::new_from_slice(key_bytes)
                .map_err(|e| e.to_string())?
                .decrypt_block(blk.into()),
            32 => Aes256::new_from_slice(key_bytes)
                .map_err(|e| e.to_string())?
                .decrypt_block(blk.into()),
            other => return Err(format!("AES key must be 16, 24, or 32 bytes, got {other}")),
        }
        for i in 0..16 {
            blk[i] ^= prev[i];
        }
        prev = ct;
    }
    Ok(())
}

pub fn aes_cbc_encrypt_b64(plaintext: &str, key: &str, iv: &str) -> Result<String, String> {
    let out = aes_encrypt_bytes(
        plaintext.as_bytes(),
        key.as_bytes(),
        iv.as_bytes(),
        "CBC",
        "Pkcs7",
    )?;
    Ok(STANDARD.encode(&out))
}

pub fn aes_cbc_decrypt_b64(ciphertext_b64: &str, key: &str, iv: &str) -> Result<String, String> {
    let raw = base64_decode_bytes(ciphertext_b64)?;
    let plain = aes_decrypt_bytes(&raw, key.as_bytes(), iv.as_bytes(), "CBC", "Pkcs7")?;
    String::from_utf8(plain).map_err(|e| format!("Decrypted plaintext is not UTF-8: {e}"))
}

pub fn url_encode(input: &str) -> String {
    form_urlencoded::byte_serialize(input.as_bytes()).collect()
}

/// Percent-decodes a string without mutating `+` or splitting on `&` / `=`.
pub fn url_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn gbk_url_encode(input: &str) -> String {
    let (encoded, _, _) = encoding_rs::GB18030.encode(input);
    let mut out = String::with_capacity(encoded.len() * 3);
    for &b in encoded.as_ref() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut out, "%{b:02X}");
        }
    }
    out
}

pub fn decode_response_bytes(
    bytes: &[u8],
    explicit_encoding: Option<&str>,
    content_type: Option<&str>,
) -> String {
    let enc_hint = explicit_encoding
        .map(|s| s.trim().to_ascii_lowercase())
        .or_else(|| {
            content_type.and_then(|ct| {
                let lower = ct.to_ascii_lowercase();
                lower.split("charset=").nth(1).map(|rest| {
                    rest.split([';', ' ', '"', '\''])
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_string()
                })
            })
        });

    if let Some(ref hint) = enc_hint {
        if hint.contains("gbk") || hint.contains("gb2312") || hint.contains("gb18030") {
            return encoding_rs::GB18030.decode(bytes).0.into_owned();
        }
        if hint.contains("big5") {
            return encoding_rs::BIG5.decode(bytes).0.into_owned();
        }
        if hint.contains("latin1") || hint.contains("iso-8859-1") {
            return encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned();
        }
    }

    if let Ok(utf8) = std::str::from_utf8(bytes) {
        return utf8.to_string();
    }
    // Auto-detect GB18030 fallback when raw bytes are not valid UTF-8
    encoding_rs::GB18030.decode(bytes).0.into_owned()
}
