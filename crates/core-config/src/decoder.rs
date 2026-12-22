//! Payload decoding: image steganography stripping (`**` + Base64) and
//! non-standard JSON sanitization (line/block comments and trailing commas).

use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use core_model::AppError;

/// Decodes raw subscription payload bytes into clean UTF-8 text.
///
/// Supports:
/// - Image steganography payloads (`Content-Type: image/*` or image magic bytes)
///   where Base64-encoded config follows the last `**` delimiter.
/// - Plain text obfuscated payloads prefixed with arbitrary text + `**` + Base64.
/// - Standard UTF-8 JSON / JSON5 (with optional UTF-8 BOM).
pub fn decode_payload(raw: &[u8], content_type: Option<&str>) -> Result<String, AppError> {
    if raw.is_empty() {
        return Err(AppError::ConfigParse("Empty subscription payload".into()));
    }

    let is_image_header = content_type
        .map(|ct| ct.trim().to_ascii_lowercase().starts_with("image/"))
        .unwrap_or(false);
    let is_image_magic = has_image_magic(raw);

    if is_image_header || is_image_magic {
        return extract_stego_base64(raw);
    }

    match std::str::from_utf8(raw) {
        Ok(text) => {
            let trimmed = strip_bom(text).trim();
            if trimmed.is_empty() {
                return Err(AppError::ConfigParse("Empty subscription payload".into()));
            }
            if looks_like_json_or_comment(trimmed) {
                Ok(trimmed.to_string())
            } else if rfind_subslice(raw, b"**").is_some() {
                extract_stego_base64(raw)
            } else {
                Ok(trimmed.to_string())
            }
        }
        Err(_) => {
            // Non-UTF-8 binary payload (e.g. unrecognized image/binary disguise)
            extract_stego_base64(raw)
        }
    }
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
    let decoded = decode_payload(raw, content_type)?;
    let sanitized = sanitize_json(&decoded)?;

    let value = match serde_json::from_str::<serde_json::Value>(&sanitized) {
        Ok(v) => v,
        Err(json_err) => json5::from_str::<serde_json::Value>(&decoded).map_err(|json5_err| {
            AppError::ConfigParse(format!(
                "Failed to parse subscription JSON (serde_json: {json_err}; json5: {json5_err})"
            ))
        })?,
    };

    Ok((decoded, value))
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
