//! Cross-platform Danmaku (bullet-comment) loader, parser, and time-window index.
//!
//! Supports all mainstream TVBox / CatVod / FongMi / Bilibili compatible danmaku formats:
//! - Bilibili / standard XML (`<i><d p="time_sec,mode,size,color,...">text</d></i>`), including raw deflate & gzip
//! - DandanPlay JSON (`{"comments":[{"p":"time_sec,mode,color,uid","m":"text"}]}`)
//! - DPlayer / Artplayer JSON (`{"code":0,"data":[[time_sec,mode,color,author,text], ...]}`)

use std::collections::HashMap;
use std::io::Read;
use std::time::Duration;

use core_model::AppError;
use flate2::read::{DeflateDecoder, GzDecoder, ZlibDecoder};
use quick_xml::events::Event;
use quick_xml::Reader;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const MAX_DANMAKU_BYTES: usize = 8 * 1024 * 1024; // 8 MiB safety cap

/// Danmaku display lane behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DanmakuMode {
    Scroll,
    Top,
    Bottom,
}

/// Single time-indexed bullet comment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DanmakuComment {
    pub time_ms: u64,
    pub mode: DanmakuMode,
    /// 24-bit RGB color (e.g. `0xFFFFFF`).
    pub color: u32,
    pub text: String,
}

/// Strictly decompresses GZIP, Zlib, or raw Deflate with an explicit size ceiling so zip/gzip
/// bombs or oversized feeds fail cleanly instead of truncating into corrupt partial cues (H13).
pub fn decode_danmaku_bytes_checked(bytes: &[u8]) -> Result<String, AppError> {
    if bytes.is_empty() {
        return Ok(String::new());
    }
    if bytes.len() > MAX_DANMAKU_BYTES {
        return Err(AppError::ConfigParse(format!(
            "弹幕数据超过 {} MiB 安全上限",
            MAX_DANMAKU_BYTES / (1024 * 1024)
        )));
    }
    fn read_capped<R: Read>(mut reader: R, label: &str) -> Result<Option<Vec<u8>>, AppError> {
        let mut out = Vec::new();
        let limit = (MAX_DANMAKU_BYTES + 1) as u64;
        if reader.by_ref().take(limit).read_to_end(&mut out).is_err() {
            return Ok(None);
        }
        if out.len() > MAX_DANMAKU_BYTES {
            return Err(AppError::ConfigParse(format!(
                "{label} 解压后超过 {} MiB 安全上限",
                MAX_DANMAKU_BYTES / (1024 * 1024)
            )));
        }
        if out.is_empty() {
            Ok(None)
        } else {
            Ok(Some(out))
        }
    }

    let raw_bytes: Vec<u8> = if bytes.len() >= 2 && bytes[0] == 0x1F && bytes[1] == 0x8B {
        read_capped(GzDecoder::new(bytes), "GZIP 弹幕")?.unwrap_or_else(|| bytes.to_vec())
    } else if bytes.len() >= 2 && bytes[0] == 0x78 && matches!(bytes[1], 0x01 | 0x5E | 0x9C | 0xDA)
    {
        read_capped(ZlibDecoder::new(bytes), "Zlib 弹幕")?.unwrap_or_else(|| bytes.to_vec())
    } else if !looks_like_text_prefix(bytes) {
        // Bilibili `comment.bilibili.com/{cid}.xml` serves raw RFC 1951 deflate without header!
        match read_capped(DeflateDecoder::new(bytes), "Deflate 弹幕")? {
            Some(out) if looks_like_text_prefix(&out) => out,
            _ => bytes.to_vec(),
        }
    } else {
        bytes.to_vec()
    };

    if let Some(rest) = raw_bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return Ok(String::from_utf8_lossy(rest).into_owned());
    }
    if let Ok(s) = std::str::from_utf8(&raw_bytes) {
        return Ok(s.to_owned());
    }
    let (cow, _, _) = encoding_rs::GB18030.decode(&raw_bytes);
    Ok(cow.into_owned())
}

/// Decompresses GZIP, Zlib, or raw Deflate (used by `comment.bilibili.com/{cid}.xml`) and decodes UTF-8/GB18030.
pub fn decode_danmaku_bytes(bytes: &[u8]) -> String {
    decode_danmaku_bytes_checked(bytes).unwrap_or_default()
}

fn looks_like_text_prefix(bytes: &[u8]) -> bool {
    let trimmed = bytes
        .iter()
        .skip_while(|b| b.is_ascii_whitespace() || **b == 0xEF || **b == 0xBB || **b == 0xBF)
        .copied()
        .next();
    matches!(trimmed, Some(b'<') | Some(b'{') | Some(b'['))
}

async fn read_danmaku_response_bounded(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, AppError> {
    if let Some(cl) = resp.content_length() {
        if cl > max_bytes as u64 {
            return Err(AppError::ConfigParse(format!(
                "弹幕响应超过 {} MiB 安全上限",
                max_bytes / (1024 * 1024)
            )));
        }
    }
    let mut out = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| AppError::Network(format!("读取弹幕失败: {e}")))?
    {
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Err(AppError::ConfigParse(format!(
                "弹幕响应超过 {} MiB 安全上限",
                max_bytes / (1024 * 1024)
            )));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

fn read_local_danmaku_bounded(path: &str, max_bytes: usize) -> Result<Vec<u8>, AppError> {
    let meta = std::fs::metadata(path)
        .map_err(|e| AppError::Storage(format!("读取本地弹幕失败: {e}")))?;
    if meta.len() > max_bytes as u64 {
        return Err(AppError::ConfigParse(format!(
            "本地弹幕文件超过 {} MiB 安全上限",
            max_bytes / (1024 * 1024)
        )));
    }
    let file = std::fs::File::open(path)
        .map_err(|e| AppError::Storage(format!("读取本地弹幕失败: {e}")))?;
    let mut out = Vec::new();
    file.take((max_bytes + 1) as u64)
        .read_to_end(&mut out)
        .map_err(|e| AppError::Storage(format!("读取本地弹幕失败: {e}")))?;
    if out.len() > max_bytes {
        return Err(AppError::ConfigParse(format!(
            "本地弹幕文件超过 {} MiB 安全上限",
            max_bytes / (1024 * 1024)
        )));
    }
    Ok(out)
}

/// Fetches and parses a danmaku feed from an HTTP(S) URL or local file path.
pub async fn fetch_danmaku(
    url_or_path: &str,
    headers: &HashMap<String, String>,
) -> Result<Vec<DanmakuComment>, AppError> {
    let trimmed = url_or_path.trim();
    if trimmed.is_empty() {
        return Err(AppError::ConfigParse("弹幕地址为空".to_string()));
    }
    let bytes = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .danger_accept_invalid_certs(true)
            .build()
            .map_err(|e| AppError::Network(e.to_string()))?;
        let mut req = client.get(trimmed).header(
            "User-Agent",
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36",
        );
        for (k, v) in headers {
            let key = k.trim();
            if !key.is_empty() && !v.trim().is_empty() {
                // R5-HIG-01: Never leak bridge credentials to danmaku hosts
                if key.eq_ignore_ascii_case("x-bridge-pin") {
                    continue;
                }
                req = req.header(key, v.trim());
            }
        }
        let resp = req
            .send()
            .await
            .map_err(|e| AppError::Network(format!("弹幕请求失败: {e}")))?;
        if !resp.status().is_success() {
            return Err(AppError::Network(format!(
                "弹幕下载失败（HTTP {}）",
                resp.status().as_u16()
            )));
        }
        read_danmaku_response_bounded(resp, MAX_DANMAKU_BYTES).await?
    } else if let Some(rest) = trimmed.strip_prefix("file://") {
        let path = rest.to_string();
        tokio::task::spawn_blocking(move || read_local_danmaku_bounded(&path, MAX_DANMAKU_BYTES))
            .await
            .map_err(|e| AppError::Storage(format!("弹幕读取任务中止: {e}")))??
    } else if let Some((scheme, _)) = trimmed.split_once("://") {
        // M09: Explicitly reject unsupported schemes such as unnormalized `proxy://` instead of
        // misinterpreting them as a local filesystem path.
        return Err(AppError::ConfigParse(format!(
            "不支持的弹幕地址协议：{scheme}://"
        )));
    } else {
        let path = trimmed.to_string();
        tokio::task::spawn_blocking(move || read_local_danmaku_bounded(&path, MAX_DANMAKU_BYTES))
            .await
            .map_err(|e| AppError::Storage(format!("弹幕读取任务中止: {e}")))??
    };

    let text = decode_danmaku_bytes_checked(&bytes)?;
    Ok(parse_danmaku_text(&text))
}

/// Parses raw danmaku bytes (XML / DandanPlay JSON / DPlayer JSON) into time-sorted comments.
pub fn parse_danmaku_bytes(bytes: &[u8]) -> Vec<DanmakuComment> {
    let text = decode_danmaku_bytes(bytes);
    parse_danmaku_text(&text)
}

/// Parses decoded danmaku text (XML / DandanPlay JSON / DPlayer JSON) into time-sorted comments.
pub fn parse_danmaku_text(raw: &str) -> Vec<DanmakuComment> {
    let trimmed = raw.trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut out = if trimmed.starts_with('{') || trimmed.starts_with('[') {
        parse_json_danmaku(trimmed)
    } else {
        parse_xml_danmaku(trimmed)
    };
    out.sort_by_key(|c| c.time_ms);
    out
}

fn parse_xml_danmaku(raw: &str) -> Vec<DanmakuComment> {
    let mut reader = Reader::from_str(raw);
    reader.config_mut().trim_text(true);
    reader.config_mut().check_end_names = false;
    let mut out = Vec::new();
    let mut current_p: Option<String> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) if e.name().as_ref().eq_ignore_ascii_case(b"d") => {
                current_p = e.attributes().flatten().find_map(|a| {
                    if a.key.as_ref().eq_ignore_ascii_case(b"p") {
                        String::from_utf8(a.value.into_owned()).ok()
                    } else {
                        None
                    }
                });
            }
            Ok(Event::Text(e)) => {
                if let Some(p_attr) = current_p.take() {
                    if let Ok(unescaped) = e.unescape() {
                        let text = clean_danmaku_text(&unescaped);
                        if !text.is_empty() {
                            if let Some(c) = parse_bili_p_attr(&p_attr, text) {
                                out.push(c);
                            }
                        }
                    }
                }
            }
            Ok(Event::CData(e)) => {
                if let Some(p_attr) = current_p.take() {
                    let s = String::from_utf8_lossy(e.as_ref());
                    let text = clean_danmaku_text(&s);
                    if !text.is_empty() {
                        if let Some(c) = parse_bili_p_attr(&p_attr, text) {
                            out.push(c);
                        }
                    }
                }
            }
            Ok(Event::End(ref e)) if e.name().as_ref().eq_ignore_ascii_case(b"d") => {
                current_p = None;
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
    }
    out
}

fn parse_bili_p_attr(p: &str, text: String) -> Option<DanmakuComment> {
    let parts: Vec<&str> = p.split(',').collect();
    let secs = parts.first()?.trim().parse::<f64>().ok()?;
    if !secs.is_finite() || secs < 0.0 {
        return None;
    }
    let time_ms = (secs * 1000.0).round() as u64;
    let mode_num = parts
        .get(1)
        .and_then(|s| s.trim().parse::<i32>().ok())
        .unwrap_or(1);
    let mode = match mode_num {
        4 => DanmakuMode::Bottom,
        5 => DanmakuMode::Top,
        _ => DanmakuMode::Scroll,
    };
    // Bilibili XML: index 3 is decimal RGB; DandanPlay `p` is 4-field `time,mode,color,uid` (index 2).
    let color = if parts.len() >= 4
        && parts
            .get(2)
            .and_then(|s| s.trim().parse::<u32>().ok())
            .is_some_and(|v| v <= 100)
    {
        parse_color_str(parts.get(3).copied().unwrap_or("16777215"))
    } else if parts.len() >= 3 {
        parse_color_str(parts.get(2).copied().unwrap_or("16777215"))
    } else {
        0xFFFFFF
    };
    Some(DanmakuComment {
        time_ms,
        mode,
        color,
        text,
    })
}

fn parse_json_danmaku(raw: &str) -> Vec<DanmakuComment> {
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let mut out = Vec::new();

    // 1. DandanPlay format: { "comments": [ { "p": "12.5,1,16777215,uid", "m": "text" } ] }
    if let Some(comments) = val.get("comments").and_then(Value::as_array) {
        for item in comments {
            let Some(p) = item.get("p").and_then(Value::as_str) else {
                continue;
            };
            let Some(m) = item.get("m").and_then(Value::as_str) else {
                continue;
            };
            let text = clean_danmaku_text(m);
            if text.is_empty() {
                continue;
            }
            if let Some(c) = parse_bili_p_attr(p, text) {
                out.push(c);
            }
        }
        return out;
    }

    // 2. DPlayer / Artplayer / Danmuku format: { "data": [...] } or top-level [...]
    let arr = val
        .get("data")
        .or_else(|| val.get("danmuku"))
        .or_else(|| val.get("danmaku"))
        .and_then(Value::as_array)
        .or_else(|| val.as_array());
    if let Some(entries) = arr {
        for item in entries {
            if let Some(row) = item.as_array() {
                // [time_sec, mode/type, color, author, text] (DPlayer / Artplayer)
                if row.len() >= 5 {
                    let secs = value_as_f64(&row[0]).unwrap_or(-1.0);
                    if !secs.is_finite() || secs < 0.0 {
                        continue;
                    }
                    let mode = match row[1].as_i64() {
                        Some(1 | 5) => DanmakuMode::Top,
                        Some(2 | 4) => DanmakuMode::Bottom,
                        _ => match row[1].as_str().unwrap_or("") {
                            "top" => DanmakuMode::Top,
                            "bottom" => DanmakuMode::Bottom,
                            _ => DanmakuMode::Scroll,
                        },
                    };
                    let color = parse_color_value(&row[2]);
                    let text = clean_danmaku_text(row[4].as_str().unwrap_or(""));
                    if !text.is_empty() {
                        out.push(DanmakuComment {
                            time_ms: (secs * 1000.0).round() as u64,
                            mode,
                            color,
                            text,
                        });
                    }
                }
            } else if let Some(obj) = item.as_object() {
                let secs = obj
                    .get("time")
                    .or_else(|| obj.get("t"))
                    .and_then(value_as_f64)
                    .unwrap_or(-1.0);
                if !secs.is_finite() || secs < 0.0 {
                    continue;
                }
                let text = clean_danmaku_text(
                    obj.get("text")
                        .or_else(|| obj.get("m"))
                        .or_else(|| obj.get("content"))
                        .and_then(Value::as_str)
                        .unwrap_or(""),
                );
                if text.is_empty() {
                    continue;
                }
                let mode = match obj
                    .get("mode")
                    .or_else(|| obj.get("type"))
                    .and_then(Value::as_i64)
                {
                    Some(1 | 5) => DanmakuMode::Top,
                    Some(2 | 4) => DanmakuMode::Bottom,
                    _ => DanmakuMode::Scroll,
                };
                let color = obj.get("color").map(parse_color_value).unwrap_or(0xFFFFFF);
                out.push(DanmakuComment {
                    time_ms: (secs * 1000.0).round() as u64,
                    mode,
                    color,
                    text,
                });
            }
        }
    }
    out
}

fn value_as_f64(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
}

fn parse_color_value(v: &Value) -> u32 {
    if let Some(n) = v.as_u64() {
        return (n as u32) & 0x00FF_FFFF;
    }
    if let Some(s) = v.as_str() {
        return parse_color_str(s);
    }
    0xFFFFFF
}

fn parse_color_str(raw: &str) -> u32 {
    let t = raw.trim();
    if let Some(hex) = t.strip_prefix('#') {
        if hex.len() == 3 {
            let mut full = String::with_capacity(6);
            for ch in hex.chars() {
                full.push(ch);
                full.push(ch);
            }
            return u32::from_str_radix(&full, 16).unwrap_or(0xFFFFFF) & 0x00FF_FFFF;
        }
        return u32::from_str_radix(hex, 16).unwrap_or(0xFFFFFF) & 0x00FF_FFFF;
    }
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return u32::from_str_radix(hex, 16).unwrap_or(0xFFFFFF) & 0x00FF_FFFF;
    }
    t.parse::<u32>()
        .map(|n| n & 0x00FF_FFFF)
        .unwrap_or(0xFFFFFF)
}

fn clean_danmaku_text(raw: &str) -> String {
    raw.replace(['\r', '\n', '\t'], " ").trim().to_string()
}

/// Returns comments whose `time_ms` falls within `[pos_ms.saturating_sub(window_ms), pos_ms]`
/// using O(log N) binary search, capped at `max_items` for smooth UI overlay rendering.
pub fn active_danmaku_window(
    comments: &[DanmakuComment],
    pos_ms: u64,
    window_ms: u64,
    max_items: usize,
) -> Vec<(usize, &DanmakuComment)> {
    if comments.is_empty() || max_items == 0 {
        return Vec::new();
    }
    let start_ms = pos_ms.saturating_sub(window_ms);
    let lo = comments.partition_point(|c| c.time_ms < start_ms);
    let hi = comments.partition_point(|c| c.time_ms <= pos_ms);
    if lo >= hi {
        return Vec::new();
    }
    let slice_start = if hi - lo > max_items {
        hi - max_items
    } else {
        lo
    };
    (slice_start..hi).map(|i| (i, &comments[i])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    #[test]
    fn parses_bilibili_xml_and_gzip_and_window_lookup() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?><i>
            <d p="12.500,1,25,16777215,1700000000,0,abc,1">前方高能 &amp; 精彩！</d>
            <d p="15.000,5,25,16766720,1700000001,0,abc,2">顶部金色弹幕</d>
            <d p="18.200,4,25,65535,1700000002,0,abc,3">底部青色</d>
        </i>"#;
        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(xml.as_bytes()).unwrap();
        let gz = enc.finish().unwrap();

        let comments = parse_danmaku_bytes(&gz);
        assert_eq!(comments.len(), 3);
        assert_eq!(comments[0].time_ms, 12_500);
        assert_eq!(comments[0].mode, DanmakuMode::Scroll);
        assert_eq!(comments[0].color, 0xFFFFFF);
        assert_eq!(comments[0].text, "前方高能 & 精彩！");
        assert_eq!(comments[1].mode, DanmakuMode::Top);
        assert_eq!(comments[1].color, 16_766_720);
        assert_eq!(comments[2].mode, DanmakuMode::Bottom);

        let win = active_danmaku_window(&comments, 16_000, 5_000, 10);
        assert_eq!(win.len(), 2);
        assert_eq!(win[0].1.text, "前方高能 & 精彩！");
        assert_eq!(win[1].1.text, "顶部金色弹幕");
    }

    #[test]
    fn parses_dandanplay_and_dplayer_json() {
        let dd = r#"{"count":2,"comments":[{"p":"3.25,1,16711680,u1","m":"红字滚动"},{"p":"8.0,5,65280,u2","m":"绿字置顶"}]}"#;
        let c1 = parse_danmaku_text(dd);
        assert_eq!(c1.len(), 2);
        assert_eq!(c1[0].time_ms, 3_250);
        assert_eq!(c1[0].color, 0xFF0000);
        assert_eq!(c1[1].mode, DanmakuMode::Top);

        let dp = r##"{"code":0,"data":[[5.5,0,"#ffe066","user","DPlayer 弹幕"],[9.0,"bottom","#fff","user","底部说明"]]}"##;
        let c2 = parse_danmaku_text(dp);
        assert_eq!(c2.len(), 2);
        assert_eq!(c2[0].time_ms, 5_500);
        assert_eq!(c2[0].color, 0xFFE066);
        assert_eq!(c2[0].text, "DPlayer 弹幕");
        assert_eq!(c2[1].mode, DanmakuMode::Bottom);
    }
}
