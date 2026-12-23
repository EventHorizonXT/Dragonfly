//! Payload decoding: GZIP/Zlib decompression, TVBox AES-128-CBC (`2423...2324...`),
//! AES-128-ECB (Hex & Base64, MD5 binary & hex keys, PKCS7 & ZeroPadding),
//! image steganography stripping (`**` + Base64 OR raw embedded `2423` CBC),
//! plain Base64 / `base64://` JSON, UTF-8 / GB18030 fallback,
//! and lenient JSON sanitization (`//`, `/* */`, `#` comments, trailing commas,
//! unescaped control chars & XBPQ regex escapes).

use std::io::Read;

use aes::cipher::{block_padding::Pkcs7, BlockCipherDecrypt, BlockModeDecrypt, KeyInit, KeyIvInit};
use aes::Aes128;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use core_model::AppError;
use flate2::read::{GzDecoder, ZlibDecoder};
use md5::{Digest, Md5};

type Aes128CbcDec = cbc::Decryptor<Aes128>;

const MAX_DECODE_DEPTH: u8 = 5;

/// Decodes raw subscription payload bytes into clean UTF-8 text.
pub fn decode_payload(raw: &[u8], content_type: Option<&str>) -> Result<String, AppError> {
    decode_payload_with_key(raw, content_type, None)
}

/// Decodes raw subscription payload bytes with an optional TVBox AES-128-ECB key
/// (e.g., extracted from `<url>;<key>`).
pub fn decode_payload_with_key(
    raw: &[u8],
    content_type: Option<&str>,
    aes_key: Option<&str>,
) -> Result<String, AppError> {
    decode_payload_recursive(raw, content_type, aes_key, 0)
}

fn decode_payload_recursive(
    raw: &[u8],
    content_type: Option<&str>,
    aes_key: Option<&str>,
    depth: u8,
) -> Result<String, AppError> {
    if raw.is_empty() {
        return Err(AppError::ConfigParse("Empty subscription payload".into()));
    }
    if depth >= MAX_DECODE_DEPTH {
        let fallback = decode_utf8_or_gb18030(raw);
        return Ok(strip_bom(&fallback).trim().to_string());
    }

    // 0. Raw GZIP (`1f 8b`) or Zlib (`78 9c`/`78 da`) compressed payload without HTTP header
    if let Some(decompressed) = try_decompress_gz_or_zlib(raw) {
        return decode_payload_recursive(&decompressed, None, aes_key, depth + 1);
    }

    let is_image_header = content_type
        .map(|ct| ct.trim().to_ascii_lowercase().starts_with("image/"))
        .unwrap_or(false);
    let is_image_magic = has_image_magic(raw);

    // 1. True binary image magic: try `**` stego Base64 first, then raw embedded `2423...2324` CBC hex!
    if is_image_magic {
        if let Ok(inner) = extract_stego_base64(raw) {
            return decode_payload_recursive(inner.as_bytes(), None, aes_key, depth + 1);
        }
        if let Some(cbc_plain) = try_decrypt_tvbox_cbc_in_binary(raw) {
            return decode_payload_recursive(cbc_plain.as_bytes(), None, aes_key, depth + 1);
        }
        return Err(AppError::ConfigParse(
            "Steganography image missing '**' Base64 or '2423' AES payload".into(),
        ));
    }

    // Spoofed `Content-Type: image/*` (e.g., 王二小) often carries plain UTF-8/GBK JSON.
    // Only run stego immediately if it does NOT look like JSON/comment.
    if is_image_header && find_subslice(raw, b"**").is_some() {
        let decoded_text = decode_utf8_or_gb18030(raw);
        let t = strip_bom(&decoded_text).trim();
        if !looks_like_json_or_comment(t) {
            if let Ok(inner) = extract_stego_base64(raw) {
                return decode_payload_recursive(inner.as_bytes(), None, aes_key, depth + 1);
            }
        }
    }

    // Decode raw bytes to UTF-8 or GB18030; if binary fails text check, try stego/CBC in raw bytes.
    let owned_text: String = match std::str::from_utf8(raw) {
        Ok(text) => text.to_string(),
        Err(_) => {
            if let Ok(inner) = extract_stego_base64(raw) {
                return decode_payload_recursive(inner.as_bytes(), None, aes_key, depth + 1);
            }
            if let Some(cbc_plain) = try_decrypt_tvbox_cbc_in_binary(raw) {
                return decode_payload_recursive(cbc_plain.as_bytes(), None, aes_key, depth + 1);
            }
            let (decoded_gbk, _, _) = encoding_rs::GB18030.decode(raw);
            decoded_gbk.into_owned()
        }
    };

    let trimmed = strip_bom(&owned_text).trim();
    if trimmed.is_empty() {
        return Err(AppError::ConfigParse("Empty subscription payload".into()));
    }

    // 1b. Explicit `base64://...` prefix
    if let Some(b64_rest) = trimmed
        .strip_prefix("base64://")
        .or_else(|| trimmed.strip_prefix("BASE64://"))
    {
        if let Some(decoded) = try_decode_base64_text(b64_rest.as_bytes()) {
            return decode_payload_recursive(decoded.as_bytes(), None, aes_key, depth + 1);
        }
    }

    // 2. Explicit AES-128-ECB key supplied by subscription URL (`url;key`).
    if let Some(key) = aes_key.map(str::trim).filter(|k| !k.is_empty()) {
        if let Ok(decrypted) = decrypt_tvbox_ecb_hex(trimmed, key) {
            return decode_payload_recursive(decrypted.as_bytes(), None, None, depth + 1);
        }
    }

    // 3. TVBox AES-128-CBC hex encryption (`2423...2324...` + 26-hex-char IV suffix).
    if let Some(decrypted) = try_decrypt_tvbox_cbc_hex(trimmed) {
        return decode_payload_recursive(decrypted.as_bytes(), None, aes_key, depth + 1);
    }

    // 4. Direct valid JSON / JSON5 (with lenient comment/comma/escape sanitization)
    // ALWAYS try JSON parsing BEFORE `**` scanning so real TVBox JSON containing `"wd=**"`
    // or `/** ... */` is NEVER hijacked into Base64 decoding!
    if looks_like_json_or_comment(trimmed) && try_parse_json_or_json5(trimmed).is_ok() {
        return Ok(trimmed.to_string());
    }

    // 5. Leading notice/banner text before JSON object `{ ... }` (try BEFORE `**` trap!).
    if let (Some(start), Some(end)) = (trimmed.find('{'), trimmed.rfind('}')) {
        if start < end {
            let sliced = &trimmed[start..=end];
            if try_parse_json_or_json5(sliced).is_ok() {
                return Ok(sliced.to_string());
            }
        }
    }

    // 6. Text-prefixed `**` + Base64 obfuscation (only if payload is NOT already JSON/comment/live).
    if !looks_like_json_or_comment(trimmed)
        && !trimmed.starts_with("#EXTM3U")
        && !trimmed.contains("#genre#")
        && find_subslice(trimmed.as_bytes(), b"**").is_some()
    {
        let inner = extract_stego_base64(trimmed.as_bytes())?;
        return decode_payload_recursive(inner.as_bytes(), None, aes_key, depth + 1);
    }

    // 7. Plain Base64-encoded JSON / encrypted payload without `**` prefix.
    if looks_like_plain_base64(trimmed) {
        if let Some(decoded) = try_decode_base64_text(trimmed.as_bytes()) {
            let inner = strip_bom(&decoded).trim();
            if looks_like_json_or_comment(inner)
                || contains_tvbox_cbc_markers(inner)
                || inner.contains("**")
            {
                return decode_payload_recursive(inner.as_bytes(), None, aes_key, depth + 1);
            }
        }
    }

    // 8. Detect HTML error/anti-bot page early for clear diagnostics.
    if looks_like_html_page(trimmed) {
        return Err(AppError::ConfigParse(
            "远端返回了 HTML 网页而非 TVBox 配置文件（可能链接失效、被防盗链拦截或需要更换订阅源）"
                .into(),
        ));
    }

    Ok(trimmed.to_string())
}

/// Strips `//` line comments, `#` line comments, `/* */` block comments, trailing commas,
/// and repairs common lenient TVBox JSON issues (unescaped tabs/newlines & XBPQ regex escapes).
pub fn sanitize_json(input: &str) -> Result<String, AppError> {
    let without_bom = strip_bom(input);
    let no_comments = strip_comments(without_bom)?;
    let repaired = repair_lenient_json_strings(&no_comments);
    Ok(strip_trailing_commas(&repaired))
}

/// Decodes raw bytes, sanitizes comments/trailing commas, and parses into `serde_json::Value`.
pub fn decode_and_parse_value(
    raw: &[u8],
    content_type: Option<&str>,
) -> Result<(String, serde_json::Value), AppError> {
    decode_and_parse_value_with_key(raw, content_type, None)
}

/// Decodes raw bytes (with optional AES-ECB key), sanitizes JSON, and parses into `serde_json::Value`.
pub fn decode_and_parse_value_with_key(
    raw: &[u8],
    content_type: Option<&str>,
    aes_key: Option<&str>,
) -> Result<(String, serde_json::Value), AppError> {
    let decoded = decode_payload_with_key(raw, content_type, aes_key)?;
    let value = try_parse_json_or_json5(&decoded)?;
    Ok((decoded, value))
}

/// Encrypts plaintext into standard TVBox AES-128-CBC hex format (`2423<hex-key>2324<hex-cipher><26-hex-iv>`).
pub fn encode_tvbox_cbc_hex(plaintext: &str, key: &str, iv_13: &str) -> Result<String, AppError> {
    use aes::cipher::BlockModeEncrypt;
    type Aes128CbcEnc = cbc::Encryptor<Aes128>;

    let key_16 = pad_right_zero_16(key.as_bytes());
    let iv_16 = pad_right_zero_16(iv_13.as_bytes());
    let data = plaintext.as_bytes();
    let mut buf = vec![0u8; data.len() + 16];
    buf[..data.len()].copy_from_slice(data);

    let enc_len = Aes128CbcEnc::new_from_slices(&key_16, &iv_16)
        .map_err(|e| AppError::ConfigParse(format!("AES-128-CBC init failed: {e}")))?
        .encrypt_padded::<Pkcs7>(&mut buf, data.len())
        .map_err(|e| AppError::ConfigParse(format!("AES-128-CBC encrypt failed: {e}")))?
        .len();

    let key_hex = hex_encode(key.as_bytes());
    let cipher_hex = hex_encode(&buf[..enc_len]);
    let iv_hex = hex_encode(iv_13.as_bytes());
    Ok(format!("2423{key_hex}2324{cipher_hex}{iv_hex}"))
}

/// Encrypts plaintext into TVBox AES-128-ECB hex format.
pub fn encode_tvbox_ecb_hex(plaintext: &str, key: &str) -> Result<String, AppError> {
    use aes::cipher::BlockCipherEncrypt;

    let key_16 = pad_right_zero_16(key.as_bytes());
    let cipher = Aes128::new_from_slice(&key_16)
        .map_err(|e| AppError::ConfigParse(format!("AES-128-ECB init failed: {e}")))?;

    let data = plaintext.as_bytes();
    let pad_len = 16 - (data.len() % 16);
    let mut buf = Vec::with_capacity(data.len() + pad_len);
    buf.extend_from_slice(data);
    buf.resize(data.len() + pad_len, pad_len as u8);

    for chunk in buf.as_chunks_mut::<16>().0 {
        cipher.encrypt_block(chunk.into());
    }
    Ok(hex_encode(&buf))
}

fn try_parse_json_or_json5(decoded: &str) -> Result<serde_json::Value, AppError> {
    let clean_decoded = strip_bom(decoded);
    let sanitized_opt = sanitize_json(clean_decoded).ok();
    if let Some(ref sanitized) = sanitized_opt {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(sanitized) {
            return Ok(v);
        }
        if let Ok(v) = json5::from_str::<serde_json::Value>(sanitized) {
            return Ok(v);
        }
    }
    match json5::from_str::<serde_json::Value>(clean_decoded) {
        Ok(v) => Ok(v),
        Err(json5_err) => {
            let json_err = sanitized_opt
                .as_deref()
                .and_then(|s| serde_json::from_str::<serde_json::Value>(s).err())
                .map(|e| e.to_string())
                .unwrap_or_else(|| "sanitize failed".to_string());
            Err(AppError::ConfigParse(format!(
                "Failed to parse subscription JSON (serde_json: {json_err}; json5: {json5_err})"
            )))
        }
    }
}

fn try_decompress_gz_or_zlib(raw: &[u8]) -> Option<Vec<u8>> {
    const MAX_DECOMPRESSED: usize = 32 * 1024 * 1024;
    if raw.len() >= 2 && raw[0] == 0x1F && raw[1] == 0x8B {
        let dec = GzDecoder::new(raw);
        let mut out = Vec::new();
        if dec
            .take(MAX_DECOMPRESSED as u64)
            .read_to_end(&mut out)
            .is_ok()
            && !out.is_empty()
        {
            return Some(out);
        }
    }
    if raw.len() >= 2 && raw[0] == 0x78 && matches!(raw[1], 0x01 | 0x5E | 0x9C | 0xDA) {
        let dec = ZlibDecoder::new(raw);
        let mut out = Vec::new();
        if dec
            .take(MAX_DECOMPRESSED as u64)
            .read_to_end(&mut out)
            .is_ok()
            && !out.is_empty()
        {
            return Some(out);
        }
    }
    None
}

fn decode_utf8_or_gb18030(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => encoding_rs::GB18030.decode(bytes).0.into_owned(),
    }
}

fn contains_tvbox_cbc_markers(s: &str) -> bool {
    let compact: String = s.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if let Some(p1) = compact.find("2423") {
        if let Some(rel_p2) = compact[p1 + 4..].find("2324") {
            let after_p2 = p1 + 4 + rel_p2 + 4;
            return compact.len() > after_p2 + 26;
        }
    }
    false
}

/// Scans binary bytes (e.g. PNG/JPEG without `**`) for an appended ASCII `2423...2324...` hex block.
fn try_decrypt_tvbox_cbc_in_binary(raw: &[u8]) -> Option<String> {
    let pos = find_subslice(raw, b"2423")?;
    let hex_bytes: Vec<u8> = raw[pos..]
        .iter()
        .copied()
        .take_while(|b| b.is_ascii_hexdigit() || b.is_ascii_whitespace())
        .filter(|b| b.is_ascii_hexdigit())
        .collect();
    let hex_str = String::from_utf8(hex_bytes).ok()?;
    try_decrypt_tvbox_cbc_hex(&hex_str)
}

/// Decodes standard TVBox / FongMi AES-128-CBC hex format:
/// `[optional prefix] 2423 <hex(key)> 2324 <hex(ciphertext)> <26 hex chars = 13-byte IV> [optional trailing noise]`
fn try_decrypt_tvbox_cbc_hex(input: &str) -> Option<String> {
    let compact: String = input.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let p1 = compact.find("2423")?;
    // Take the contiguous hex run starting at `2423` so trailing watermarks/comments don't break it.
    let hex_end = compact[p1..]
        .bytes()
        .position(|b| !b.is_ascii_hexdigit())
        .map(|off| p1 + off)
        .unwrap_or(compact.len());
    let hex_slice = &compact[p1..hex_end];
    if hex_slice.len() < 4 + 4 + 32 + 26 {
        return None;
    }

    let rel_p2 = hex_slice[4..].find("2324")?;
    let key_hex = &hex_slice[4..4 + rel_p2];
    let body_start = 4 + rel_p2 + 4;
    if hex_slice.len() <= body_start + 26 {
        return None;
    }

    let iv_start = hex_slice.len() - 26;
    let cipher_hex = &hex_slice[body_start..iv_start];
    let iv_hex = &hex_slice[iv_start..];

    let key_raw = hex_decode(key_hex).ok()?;
    let iv_raw = hex_decode(iv_hex).ok()?;
    let mut cipher_bytes = hex_decode(cipher_hex).ok()?;
    if cipher_bytes.is_empty() || !cipher_bytes.len().is_multiple_of(16) {
        return None;
    }

    let key_16 = pad_right_zero_16(&key_raw);
    let iv_16 = pad_right_zero_16(&iv_raw);

    let plain_len = Aes128CbcDec::new_from_slices(&key_16, &iv_16)
        .ok()?
        .decrypt_padded::<Pkcs7>(&mut cipher_bytes)
        .ok()?
        .len();
    cipher_bytes.truncate(plain_len);

    let text = decode_utf8_or_gb18030(&cipher_bytes);
    let trimmed = strip_bom(&text).trim().to_string();
    (!trimmed.is_empty()).then_some(trimmed)
}

/// Decodes TVBox AES-128-ECB ciphertext (Hex OR Base64) using the provided key string.
/// Tries right-zero-padded key, MD5 binary 16-byte key, and MD5 hex 16-char key,
/// with both PKCS7 and ZeroPadding unpadding.
pub fn decrypt_tvbox_ecb_hex(input: &str, key: &str) -> Result<String, AppError> {
    let compact: String = input.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let cipher_bytes = if compact.len() >= 32 && compact.bytes().all(|b| b.is_ascii_hexdigit()) {
        hex_decode(&compact)
            .map_err(|e| AppError::ConfigParse(format!("Invalid AES-ECB hex payload: {e}")))?
    } else if looks_like_plain_base64(&compact) {
        STANDARD
            .decode(compact.as_bytes())
            .or_else(|_| STANDARD_NO_PAD.decode(compact.as_bytes()))
            .or_else(|_| URL_SAFE.decode(compact.as_bytes()))
            .or_else(|_| URL_SAFE_NO_PAD.decode(compact.as_bytes()))
            .map_err(|e| AppError::ConfigParse(format!("Invalid AES-ECB Base64 payload: {e}")))?
    } else {
        return Err(AppError::ConfigParse(
            "Payload is not valid AES-ECB hex or Base64 data".into(),
        ));
    };

    if cipher_bytes.is_empty() || !cipher_bytes.len().is_multiple_of(16) {
        return Err(AppError::ConfigParse(
            "AES-ECB ciphertext length is not a multiple of 16 bytes".into(),
        ));
    }

    let mut key_candidates: Vec<[u8; 16]> = vec![pad_right_zero_16(key.as_bytes())];
    if key.len() != 16 {
        let mut hasher = Md5::new();
        hasher.update(key.as_bytes());
        let digest = hasher.finalize();
        let mut md5_bin = [0u8; 16];
        md5_bin.copy_from_slice(&digest[..16]);
        key_candidates.push(md5_bin);

        let md5_hex = hex_encode(&digest);
        let mut md5_hex_16 = [0u8; 16];
        md5_hex_16.copy_from_slice(&md5_hex.as_bytes()[..16]);
        key_candidates.push(md5_hex_16);
    }

    for key_16 in key_candidates {
        if let Some(plain) = try_aes128_ecb_decrypt(&cipher_bytes, &key_16) {
            return Ok(plain);
        }
    }

    Err(AppError::ConfigParse(
        "Failed to decrypt TVBox AES-128-ECB payload with supplied key".into(),
    ))
}

fn try_aes128_ecb_decrypt(cipher_bytes: &[u8], key_16: &[u8; 16]) -> Option<String> {
    let cipher = Aes128::new_from_slice(key_16).ok()?;
    let mut buf = cipher_bytes.to_vec();
    for chunk in buf.as_chunks_mut::<16>().0 {
        cipher.decrypt_block(chunk.into());
    }
    // 1. Validate PKCS7 padding
    if let Some(&pad_b) = buf.last() {
        let pad = pad_b as usize;
        if (1..=16).contains(&pad)
            && pad <= buf.len()
            && buf[buf.len() - pad..].iter().all(|&b| b as usize == pad)
        {
            let mut pkcs = buf.clone();
            pkcs.truncate(pkcs.len() - pad);
            let text = decode_utf8_or_gb18030(&pkcs);
            let trimmed = strip_bom(&text).trim().to_string();
            if !trimmed.is_empty() && looks_like_json_or_comment(&trimmed) {
                return Some(trimmed);
            }
        }
    }
    // 2. Fallback: ZeroPadding (strip trailing NULs)
    while buf.last() == Some(&0) {
        buf.pop();
    }
    let text = decode_utf8_or_gb18030(&buf);
    let trimmed = strip_bom(&text).trim().to_string();
    if !trimmed.is_empty() && (looks_like_json_or_comment(&trimmed) || trimmed.contains('{')) {
        return Some(trimmed);
    }
    None
}

fn pad_right_zero_16(src: &[u8]) -> [u8; 16] {
    let mut out = [b'0'; 16];
    let n = src.len().min(16);
    out[..n].copy_from_slice(&src[..n]);
    out
}

fn hex_decode(s: &str) -> Result<Vec<u8>, &'static str> {
    if !s.len().is_multiple_of(2) {
        return Err("odd hex length");
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let hi = hex_nibble(pair[0]).ok_or("invalid hex char")?;
        let lo = hex_nibble(pair[1]).ok_or("invalid hex char")?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn strip_bom(s: &str) -> &str {
    s.strip_prefix('\u{FEFF}').unwrap_or(s)
}

fn looks_like_json_or_comment(trimmed: &str) -> bool {
    trimmed.starts_with('{')
        || trimmed.starts_with('[')
        || trimmed.starts_with("//")
        || trimmed.starts_with("/*")
        || trimmed.starts_with('#')
}

fn looks_like_html_page(trimmed: &str) -> bool {
    let prefix: String = trimmed.chars().take(128).collect();
    let lower = prefix.to_ascii_lowercase();
    lower.starts_with("<!doctype html")
        || lower.starts_with("<html")
        || lower.starts_with("<head")
        || lower.starts_with("<body")
        || (lower.starts_with('<') && (lower.contains("<html") || lower.contains("<body")))
}

fn looks_like_plain_base64(trimmed: &str) -> bool {
    let non_ws: Vec<u8> = trimmed
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    non_ws.len() >= 16
        && non_ws
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_'))
}

fn try_decode_base64_text(raw: &[u8]) -> Option<String> {
    let cleaned: Vec<u8> = raw
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if cleaned.is_empty() {
        return None;
    }
    let decoded_bytes = STANDARD
        .decode(&cleaned)
        .or_else(|_| STANDARD_NO_PAD.decode(&cleaned))
        .or_else(|_| URL_SAFE.decode(&cleaned))
        .or_else(|_| URL_SAFE_NO_PAD.decode(&cleaned))
        .ok()?;
    if let Some(decompressed) = try_decompress_gz_or_zlib(&decoded_bytes) {
        return Some(decode_utf8_or_gb18030(&decompressed));
    }
    Some(decode_utf8_or_gb18030(&decoded_bytes))
}

fn has_image_magic(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
        || bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
        || bytes.starts_with(b"BM")
        || (bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP")
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn rfind_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .rposition(|window| window == needle)
}

/// Extracts Base64 steganography payload following `**` (trying first `**` per FongMi `indexOf`,
/// then last `**` fallback, tolerating trailing watermarks and GB18030 text).
fn extract_stego_base64(raw: &[u8]) -> Result<String, AppError> {
    let mut positions = Vec::with_capacity(2);
    if let Some(first) = find_subslice(raw, b"**") {
        positions.push(first);
    }
    if let Some(last) = rfind_subslice(raw, b"**") {
        if !positions.contains(&last) {
            positions.push(last);
        }
    }
    if positions.is_empty() {
        return Err(AppError::ConfigParse(
            "Steganography payload missing '**' delimiter".into(),
        ));
    }

    let mut last_err = "Empty Base64 data after '**' delimiter".to_string();
    for pos in positions {
        let after = &raw[pos + 2..];
        let cleaned: Vec<u8> = after
            .iter()
            .copied()
            .skip_while(|b| b.is_ascii_whitespace())
            .take_while(|b| {
                b.is_ascii_alphanumeric()
                    || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_')
                    || b.is_ascii_whitespace()
            })
            .filter(|b| !b.is_ascii_whitespace())
            .collect();
        if cleaned.is_empty() {
            continue;
        }
        match STANDARD
            .decode(&cleaned)
            .or_else(|_| STANDARD_NO_PAD.decode(&cleaned))
            .or_else(|_| URL_SAFE.decode(&cleaned))
            .or_else(|_| URL_SAFE_NO_PAD.decode(&cleaned))
        {
            Ok(decoded_bytes) => {
                let text = if let Some(decomp) = try_decompress_gz_or_zlib(&decoded_bytes) {
                    decode_utf8_or_gb18030(&decomp)
                } else {
                    decode_utf8_or_gb18030(&decoded_bytes)
                };
                let trimmed = strip_bom(&text).trim().to_string();
                if !trimmed.is_empty() {
                    return Ok(trimmed);
                }
            }
            Err(e) => {
                last_err = format!("Invalid Base64 in steganography payload: {e}");
            }
        }
    }
    Err(AppError::ConfigParse(last_err))
}

fn strip_comments(input: &str) -> Result<String, AppError> {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    let mut in_double_string = false;
    let mut escaped = false;

    while let Some(c) = chars.next() {
        if in_double_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_double_string = false;
            }
            continue;
        }

        if c == '"' {
            in_double_string = true;
            out.push(c);
            continue;
        }

        // `#` line comment outside strings (used widely in PG / 潇洒 / 欧歌 configs)
        if c == '#' {
            for next in chars.by_ref() {
                if next == '\n' {
                    out.push('\n');
                    break;
                }
            }
            continue;
        }

        if c == '/' {
            match chars.peek().copied() {
                Some('/') => {
                    chars.next();
                    for next in chars.by_ref() {
                        if next == '\n' {
                            out.push('\n');
                            break;
                        }
                    }
                    continue;
                }
                Some('*') => {
                    chars.next();
                    let mut closed = false;
                    while let Some(next) = chars.next() {
                        if next == '\n' {
                            out.push('\n');
                        } else if next == '*' && chars.peek() == Some(&'/') {
                            chars.next();
                            closed = true;
                            break;
                        }
                    }
                    if !closed {
                        return Err(AppError::ConfigParse(
                            "Unterminated block comment '/*' in JSON".into(),
                        ));
                    }
                    continue;
                }
                _ => {}
            }
        }

        out.push(c);
    }

    Ok(out)
}

/// Repairs common lenient JSON string defects tolerated by Android `org.json` / Gson:
/// - invalid escape sequences inside double-quoted strings (e.g. `\d`, `\s`, `\.`, `\w`, `\$` in XBPQ regexes)
/// - raw literal control chars (`\t`, `\r`, `\n`) inside double-quoted strings.
fn repair_lenient_json_strings(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 64);
    let mut chars = input.chars().peekable();
    let mut in_string = false;

    while let Some(c) = chars.next() {
        if !in_string {
            if c == '"' {
                in_string = true;
            }
            out.push(c);
            continue;
        }

        match c {
            '"' => {
                in_string = false;
                out.push('"');
            }
            '\\' => match chars.peek().copied() {
                Some('"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't' | 'u') => {
                    out.push('\\');
                    if let Some(next) = chars.next() {
                        out.push(next);
                    }
                }
                Some(other) => {
                    // Lenient escape: turn `\d` into `\\d` so serde_json parses regex strings cleanly
                    out.push('\\');
                    out.push('\\');
                    out.push(other);
                    chars.next();
                }
                None => out.push_str("\\\\"),
            },
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out
}

fn strip_trailing_commas(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut in_string = false;
    let mut escaped = false;
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];

        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }

        if c == '"' {
            in_string = true;
            out.push(c);
            i += 1;
            continue;
        }

        if c == ',' {
            let mut j = i + 1;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if j < chars.len() && (chars[j] == '}' || chars[j] == ']') {
                i += 1;
                continue;
            }
        }

        out.push(c);
        i += 1;
    }

    out
}
