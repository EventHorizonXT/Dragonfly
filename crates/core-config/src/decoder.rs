//! Payload decoding: TVBox AES-128-CBC (`2423...2324...`), AES-128-ECB,
//! image steganography stripping (`**` + Base64), plain Base64 JSON,
//! GB18030 fallback, and non-standard JSON sanitization (comments & trailing commas).

use aes::cipher::{block_padding::Pkcs7, BlockCipherDecrypt, BlockModeDecrypt, KeyInit, KeyIvInit};
use aes::Aes128;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use core_model::AppError;
use md5::{Digest, Md5};

type Aes128CbcDec = cbc::Decryptor<Aes128>;

const MAX_DECODE_DEPTH: u8 = 4;

/// Decodes raw subscription payload bytes into clean UTF-8 text.
///
/// Supports:
/// - Image steganography payloads (`Content-Type: image/*` or image magic bytes)
///   where Base64-encoded config follows the last `**` delimiter.
/// - TVBox AES-128-CBC hex payloads (`2423<hex-key>2324<hex-cipher><26-hex-iv>`).
/// - Plain text obfuscated payloads prefixed with arbitrary text + `**` + Base64.
/// - Plain Base64-encoded JSON payloads without a `**` prefix.
/// - Standard UTF-8 / GB18030 JSON / JSON5 (with optional UTF-8 BOM).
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
        let fallback = String::from_utf8_lossy(raw);
        return Ok(strip_bom(&fallback).trim().to_string());
    }

    let is_image_header = content_type
        .map(|ct| ct.trim().to_ascii_lowercase().starts_with("image/"))
        .unwrap_or(false);
    let is_image_magic = has_image_magic(raw);

    // IMPORTANT: Real TVBox mirrors (e.g., 王二小) often serve plain UTF-8 JSON with a spoofed
    // `Content-Type: image/jpeg` header and NO image bytes or `**` delimiter.
    // Only extract steganography immediately when binary image magic bytes are present, or when
    // an image header accompanies a payload that actually contains `**` (and isn't already JSON).
    if is_image_magic {
        let inner = extract_stego_base64(raw)?;
        return decode_payload_recursive(inner.as_bytes(), None, aes_key, depth + 1);
    }
    if is_image_header && rfind_subslice(raw, b"**").is_some() {
        let looks_utf8_json = std::str::from_utf8(raw)
            .ok()
            .map(|s| looks_like_json_or_comment(strip_bom(s).trim()))
            .unwrap_or(false);
        if !looks_utf8_json {
            let inner = extract_stego_base64(raw)?;
            return decode_payload_recursive(inner.as_bytes(), None, aes_key, depth + 1);
        }
    }

    let owned_text: String = match std::str::from_utf8(raw) {
        Ok(text) => text.to_string(),
        Err(_) => {
            // Non-UTF-8 binary payload: try stego `**` first, then GB18030 Chinese fallback.
            if rfind_subslice(raw, b"**").is_some() {
                let inner = extract_stego_base64(raw)?;
                return decode_payload_recursive(inner.as_bytes(), None, aes_key, depth + 1);
            }
            let (decoded_gbk, _, had_errors) = encoding_rs::GB18030.decode(raw);
            let candidate = strip_bom(&decoded_gbk).trim();
            if !had_errors && looks_like_json_or_comment(candidate) {
                candidate.to_string()
            } else {
                return extract_stego_base64(raw);
            }
        }
    };

    let trimmed = strip_bom(&owned_text).trim();
    if trimmed.is_empty() {
        return Err(AppError::ConfigParse("Empty subscription payload".into()));
    }

    // 1. Optional explicit AES-128-ECB key supplied by subscription URL (`url;key`).
    if let Some(key) = aes_key.map(str::trim).filter(|k| !k.is_empty()) {
        if let Ok(decrypted) = decrypt_tvbox_ecb_hex(trimmed, key) {
            return decode_payload_recursive(decrypted.as_bytes(), None, None, depth + 1);
        }
    }

    // 2. TVBox AES-128-CBC hex encryption (`2423...2324...` + 26-hex-char IV suffix).
    if let Some(decrypted) = try_decrypt_tvbox_cbc_hex(trimmed) {
        return decode_payload_recursive(decrypted.as_bytes(), None, aes_key, depth + 1);
    }

    // 3. Direct valid JSON / JSON5 (with optional comments / trailing commas).
    if looks_like_json_or_comment(trimmed) && try_parse_json_or_json5(trimmed).is_ok() {
        return Ok(trimmed.to_string());
    }

    // 4. Text-prefixed `**` + Base64 obfuscation (even if preceded by comments or notices).
    if rfind_subslice(trimmed.as_bytes(), b"**").is_some() {
        let inner = extract_stego_base64(trimmed.as_bytes())?;
        return decode_payload_recursive(inner.as_bytes(), None, aes_key, depth + 1);
    }

    // 5. Plain Base64-encoded JSON / encrypted payload without `**` prefix.
    if looks_like_plain_base64(trimmed) {
        if let Some(decoded) = try_decode_base64_utf8(trimmed.as_bytes()) {
            let inner = strip_bom(&decoded).trim();
            if looks_like_json_or_comment(inner)
                || contains_tvbox_cbc_markers(inner)
                || inner.contains("**")
            {
                return decode_payload_recursive(inner.as_bytes(), None, aes_key, depth + 1);
            }
        }
    }

    // 6. Detect HTML error/anti-bot page early for clear diagnostics.
    if looks_like_html_page(trimmed) {
        return Err(AppError::ConfigParse(
            "远端返回了 HTML 网页而非 TVBox 配置文件（可能链接失效、被防盗链拦截或需要更换订阅源）"
                .into(),
        ));
    }

    // 7. Leading notice/banner text before JSON object `{ ... }`.
    if let (Some(start), Some(end)) = (trimmed.find('{'), trimmed.rfind('}')) {
        if start < end && (start > 0 || end + 1 < trimmed.len()) {
            let sliced = &trimmed[start..=end];
            if try_parse_json_or_json5(sliced).is_ok() {
                return Ok(sliced.to_string());
            }
        }
    }

    Ok(trimmed.to_string())
}

/// Strips `//` line comments, `/* */` block comments, and trailing commas
/// before `}` or `]` while keeping string literals (including `https://`) intact.
pub fn sanitize_json(input: &str) -> Result<String, AppError> {
    let without_bom = strip_bom(input);
    let no_comments = strip_comments(without_bom)?;
    Ok(strip_trailing_commas(&no_comments))
}

/// Decodes raw bytes, sanitizes comments/trailing commas, and parses into `serde_json::Value`.
///
/// Falls back to `json5` if strict JSON still fails (e.g., unquoted object keys
/// or single-quoted strings).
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
/// Primarily useful for tests and interoperability verification.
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
    let sanitized = sanitize_json(decoded)?;
    match serde_json::from_str::<serde_json::Value>(&sanitized) {
        Ok(v) => Ok(v),
        Err(json_err) => json5::from_str::<serde_json::Value>(decoded).map_err(|json5_err| {
            AppError::ConfigParse(format!(
                "Failed to parse subscription JSON (serde_json: {json_err}; json5: {json5_err})"
            ))
        }),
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

/// Decodes standard TVBox / FongMi AES-128-CBC hex format:
/// `[optional prefix] 2423 <hex(key)> 2324 <hex(ciphertext)> <26 hex chars = 13-byte IV>`
fn try_decrypt_tvbox_cbc_hex(input: &str) -> Option<String> {
    let compact: String = input.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let p1 = compact.find("2423")?;
    let hex_slice = &compact[p1..];
    if hex_slice.len() < 4 + 4 + 32 + 26 || !hex_slice.bytes().all(|b| b.is_ascii_hexdigit()) {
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

    String::from_utf8(cipher_bytes)
        .ok()
        .map(|s| strip_bom(&s).trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Decodes TVBox AES-128-ECB hex ciphertext using the provided key string.
/// Tries standard right-zero-padded 16-byte key first, then MD5-derived key fallback.
pub fn decrypt_tvbox_ecb_hex(input: &str, key: &str) -> Result<String, AppError> {
    let compact: String = input.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if compact.len() < 32 || !compact.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::ConfigParse(
            "Payload is not valid AES-ECB hex data".into(),
        ));
    }
    let cipher_bytes = hex_decode(&compact)
        .map_err(|e| AppError::ConfigParse(format!("Invalid AES-ECB hex payload: {e}")))?;
    if cipher_bytes.is_empty() || !cipher_bytes.len().is_multiple_of(16) {
        return Err(AppError::ConfigParse(
            "AES-ECB ciphertext length is not a multiple of 16 bytes".into(),
        ));
    }

    let mut key_candidates: Vec<[u8; 16]> = vec![pad_right_zero_16(key.as_bytes())];
    if key.len() > 16 {
        let mut hasher = Md5::new();
        hasher.update(key.as_bytes());
        let digest = hasher.finalize();
        let mut md5_16 = [0u8; 16];
        md5_16.copy_from_slice(&digest[..16]);
        key_candidates.push(md5_16);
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
    // Validate and strip PKCS7 padding
    let pad = *buf.last()? as usize;
    if pad == 0 || pad > 16 || pad > buf.len() {
        return None;
    }
    if !buf[buf.len() - pad..].iter().all(|&b| b as usize == pad) {
        return None;
    }
    buf.truncate(buf.len() - pad);
    String::from_utf8(buf)
        .ok()
        .map(|s| strip_bom(&s).trim().to_string())
        .filter(|s| !s.is_empty())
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

fn try_decode_base64_utf8(raw: &[u8]) -> Option<String> {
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
    String::from_utf8(decoded_bytes).ok()
}

fn has_image_magic(bytes: &[u8]) -> bool {
    // PNG
    bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
        // JPEG
        || bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        // GIF
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
        // BMP
        || bytes.starts_with(b"BM")
        // WebP (RIFF....WEBP)
        || (bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP")
}

fn rfind_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .rposition(|window| window == needle)
}

fn extract_stego_base64(raw: &[u8]) -> Result<String, AppError> {
    let pos = rfind_subslice(raw, b"**").ok_or_else(|| {
        AppError::ConfigParse("Steganography payload missing '**' delimiter".into())
    })?;
    let after = &raw[pos + 2..];

    let cleaned: Vec<u8> = after
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if cleaned.is_empty() {
        return Err(AppError::ConfigParse(
            "Empty Base64 data after '**' delimiter".into(),
        ));
    }

    let decoded_bytes = STANDARD
        .decode(&cleaned)
        .or_else(|_| STANDARD_NO_PAD.decode(&cleaned))
        .or_else(|_| URL_SAFE.decode(&cleaned))
        .or_else(|_| URL_SAFE_NO_PAD.decode(&cleaned))
        .map_err(|e| {
            AppError::ConfigParse(format!("Invalid Base64 in steganography payload: {e}"))
        })?;

    let text = String::from_utf8(decoded_bytes).map_err(|e| {
        AppError::ConfigParse(format!("Decoded stego payload is not valid UTF-8: {e}"))
    })?;
    Ok(strip_bom(&text).trim().to_string())
}

fn strip_comments(input: &str) -> Result<String, AppError> {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    let mut in_string: Option<char> = None;
    let mut escaped = false;

    while let Some(c) = chars.next() {
        if let Some(quote) = in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == quote {
                in_string = None;
            }
            continue;
        }

        if c == '"' || c == '\'' {
            in_string = Some(c);
            out.push(c);
            continue;
        }

        if c == '/' {
            match chars.peek().copied() {
                Some('/') => {
                    // Consume line comment until newline, preserving newline.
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
                    // Consume block comment until */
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

fn strip_trailing_commas(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut in_string: Option<char> = None;
    let mut escaped = false;
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];

        if let Some(quote) = in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == quote {
                in_string = None;
            }
            i += 1;
            continue;
        }

        if c == '"' || c == '\'' {
            in_string = Some(c);
            out.push(c);
            i += 1;
            continue;
        }

        if c == ',' {
            // Look ahead past whitespace to see if the next significant token is } or ].
            let mut j = i + 1;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if j < chars.len() && (chars[j] == '}' || chars[j] == ']') {
                // Skip this trailing comma.
                i += 1;
                continue;
            }
        }

        out.push(c);
        i += 1;
    }

    out
}
