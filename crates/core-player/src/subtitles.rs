//! Lightweight external subtitle cue parser (SRT, WebVTT, ASS/SSA) for Desktop & iOS players.

use std::collections::HashMap;
use std::time::Duration;

use core_model::AppError;

/// A single timed subtitle cue ready for real-time overlay rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleCue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// Decodes raw subtitle bytes supporting UTF-8 (with or without BOM), UTF-16LE/BE BOM,
/// and Chinese legacy GBK / GB2312 / GB18030 encodings without mojibake.
pub fn decode_subtitle_bytes(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let (cow, _) = encoding_rs::UTF_16LE.decode_without_bom_handling(rest);
        return cow.into_owned();
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let (cow, _) = encoding_rs::UTF_16BE.decode_without_bom_handling(rest);
        return cow.into_owned();
    }
    if let Ok(utf8) = std::str::from_utf8(bytes) {
        return utf8.to_owned();
    }
    let (cow, _, _) = encoding_rs::GB18030.decode(bytes);
    cow.into_owned()
}

/// Loads a subtitle file from a local path or HTTP(S) URL (with optional headers)
/// and returns properly decoded UTF-8 text (UTF-8 / UTF-16 / GB18030 / GBK).
pub async fn fetch_subtitle_text(
    url_or_path: &str,
    headers: &HashMap<String, String>,
) -> Result<String, AppError> {
    let trimmed = url_or_path.trim();
    if trimmed.is_empty() {
        return Err(AppError::ConfigParse("字幕地址为空".to_string()));
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .danger_accept_invalid_certs(true)
            .build()
            .map_err(|e| AppError::Network(e.to_string()))?;
        let mut req = client.get(trimmed);
        for (k, v) in headers {
            if !k.trim().is_empty() && !v.trim().is_empty() {
                req = req.header(k.trim(), v.trim());
            }
        }
        let resp = req
            .send()
            .await
            .map_err(|e| AppError::Network(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(AppError::Network(format!(
                "字幕下载失败（HTTP {}）",
                resp.status().as_u16()
            )));
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| AppError::Network(e.to_string()))?;
        return Ok(decode_subtitle_bytes(&bytes));
    }
    let path = trimmed
        .strip_prefix("file://")
        .unwrap_or(trimmed)
        .to_string();
    let bytes = tokio::task::spawn_blocking(move || std::fs::read(&path))
        .await
        .map_err(|e| AppError::Storage(format!("字幕读取任务中止: {e}")))?
        .map_err(|e| AppError::Storage(format!("读取本地字幕失败: {e}")))?;
    Ok(decode_subtitle_bytes(&bytes))
}

/// Parses SRT, WebVTT, or ASS/SSA subtitle text into time-sorted cues.
pub fn parse_subtitle_cues(raw: &str) -> Vec<SubtitleCue> {
    let cleaned = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let is_ass = cleaned.lines().any(|line| {
        let t = line.trim();
        t.eq_ignore_ascii_case("[Events]") || t.starts_with("Dialogue:")
    });
    let mut cues = if is_ass {
        parse_ass_cues(cleaned)
    } else {
        parse_srt_or_vtt_cues(cleaned)
    };
    cues.sort_by_key(|c| (c.start_ms, c.end_ms));
    cues
}

/// Returns the active subtitle text at `pos_ms` (joins overlapping dialogue cues with `\n`).
pub fn active_subtitle_at(cues: &[SubtitleCue], pos_ms: u64) -> Option<String> {
    if cues.is_empty() {
        return None;
    }
    let mut lines: Vec<&str> = Vec::new();
    for c in cues {
        if c.start_ms > pos_ms {
            break;
        }
        if pos_ms >= c.start_ms && pos_ms <= c.end_ms && !c.text.is_empty() {
            lines.push(c.text.as_str());
            if lines.len() >= 3 {
                break;
            }
        }
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

fn parse_srt_or_vtt_cues(raw: &str) -> Vec<SubtitleCue> {
    let mut out = Vec::new();
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut block: Vec<&str> = Vec::new();
    for line in normalized.lines().chain(std::iter::once("")) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if !block.is_empty() {
                parse_srt_vtt_block(&block, &mut out);
                block.clear();
            }
        } else {
            block.push(trimmed);
        }
    }
    out
}

fn parse_srt_vtt_block(lines: &[&str], out: &mut Vec<SubtitleCue>) {
    let Some(&first) = lines.first() else {
        return;
    };
    if first.starts_with("WEBVTT") || first.starts_with("NOTE") || first.starts_with("STYLE") {
        return;
    }
    let time_idx = if first.contains("-->") { 0 } else { 1 };
    let Some(&time_line) = lines.get(time_idx) else {
        return;
    };
    let Some((start_ms, end_ms)) = parse_arrow_timespan(time_line) else {
        return;
    };
    let body: Vec<String> = lines[time_idx + 1..]
        .iter()
        .map(|l| strip_subtitle_markup(l))
        .filter(|s| !s.is_empty())
        .collect();
    if !body.is_empty() && end_ms > start_ms {
        out.push(SubtitleCue {
            start_ms,
            end_ms,
            text: body.join("\n"),
        });
    }
}

fn parse_ass_cues(raw: &str) -> Vec<SubtitleCue> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("Dialogue:") else {
            continue;
        };
        // Standard ASS Dialogue: Layer,Start,End,Style,Name,MarginL,MarginR,MarginV,Effect,Text
        let mut parts = rest.splitn(10, ',');
        let _layer = parts.next();
        let Some(start_str) = parts.next() else {
            continue;
        };
        let Some(end_str) = parts.next() else {
            continue;
        };
        let (Some(start_ms), Some(end_ms)) =
            (parse_timestamp_ms(start_str), parse_timestamp_ms(end_str))
        else {
            continue;
        };
        let Some(text_raw) = parts.nth(6) else {
            continue;
        };
        let text = strip_ass_tags(text_raw);
        if !text.is_empty() && end_ms > start_ms {
            out.push(SubtitleCue {
                start_ms,
                end_ms,
                text,
            });
        }
    }
    out
}

fn parse_arrow_timespan(line: &str) -> Option<(u64, u64)> {
    let (left, right) = line.split_once("-->")?;
    let start_ms = parse_timestamp_ms(left.trim())?;
    let end_token = right.split_whitespace().next()?;
    let end_ms = parse_timestamp_ms(end_token)?;
    Some((start_ms, end_ms))
}

fn parse_timestamp_ms(raw: &str) -> Option<u64> {
    let cleaned = raw.trim().replace(',', ".");
    let parts: Vec<&str> = cleaned.split(':').collect();
    let (h, m, sec_part) = match parts.as_slice() {
        [h, m, s] => (h.parse::<u64>().ok()?, m.parse::<u64>().ok()?, *s),
        [m, s] => (0u64, m.parse::<u64>().ok()?, *s),
        _ => return None,
    };
    let (s_str, frac_str) = sec_part.split_once('.').unwrap_or((sec_part, "0"));
    let secs = s_str.parse::<u64>().ok()?;
    let frac_digits: String = frac_str
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    let ms = match frac_digits.len() {
        0 => 0,
        1 => frac_digits.parse::<u64>().ok()? * 100,
        2 => frac_digits.parse::<u64>().ok()? * 10,
        _ => frac_digits[..3].parse::<u64>().ok()?,
    };
    Some(h * 3_600_000 + m * 60_000 + secs * 1_000 + ms)
}

fn strip_subtitle_markup(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '<' => {
                if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == '>') {
                    i += rel_end + 2;
                    continue;
                }
                out.push('<');
                i += 1;
            }
            '{' => {
                if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == '}') {
                    i += rel_end + 2;
                    continue;
                }
                out.push('{');
                i += 1;
            }
            ch => {
                out.push(ch);
                i += 1;
            }
        }
    }
    out.trim().to_string()
}

fn strip_ass_tags(raw: &str) -> String {
    let replaced = raw
        .replace("\\N", "\n")
        .replace("\\n", "\n")
        .replace("\\h", " ");
    replaced
        .lines()
        .map(strip_subtitle_markup)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_srt_vtt_and_ass_subtitles_and_resolves_cues() {
        let srt = "\u{feff}1\r\n00:00:01,500 --> 00:00:04,250\r\n<i>第一行字幕</i>\r\n第二行\r\n\r\n2\r\n00:01:00,000 --> 00:01:02,000\r\n下一句\r\n";
        let cues = parse_subtitle_cues(srt);
        assert_eq!(cues.len(), 2);
        assert_eq!(
            active_subtitle_at(&cues, 2_000).as_deref(),
            Some("第一行字幕\n第二行")
        );
        assert_eq!(active_subtitle_at(&cues, 5_000), None);
        assert_eq!(active_subtitle_at(&cues, 61_000).as_deref(), Some("下一句"));

        let vtt = "WEBVTT\n\n00:02.000 --> 00:05.500 align:center\n<c>Hello VTT</c>\n";
        let vc = parse_subtitle_cues(vtt);
        assert_eq!(vc.len(), 1);
        assert_eq!(active_subtitle_at(&vc, 3_000).as_deref(), Some("Hello VTT"));

        let ass = "[Events]\nDialogue: 0,0:00:10.50,0:00:14.00,Default,,0,0,0,,{\\an8\\fs22}中文特效\\NEnglish\n";
        let ac = parse_subtitle_cues(ass);
        assert_eq!(ac.len(), 1);
        assert_eq!(
            active_subtitle_at(&ac, 11_000).as_deref(),
            Some("中文特效\nEnglish")
        );
    }

    #[test]
    fn decodes_gb18030_and_utf16_and_handles_whitespace_blocks_and_literal_lt() {
        let sample = "1\n00:00:01,000 --> 00:00:03,000\n你好世界 x < 5 和 <3\n   \n2\n00:00:04,000 --> 00:00:06,000\nMovie Dialogue: Test\n";

        // GB18030 / GBK Chinese SRT decoding
        let (gbk_bytes, _, _) = encoding_rs::GB18030.encode(sample);
        let decoded_gbk = decode_subtitle_bytes(&gbk_bytes);
        let cues = parse_subtitle_cues(&decoded_gbk);
        assert_eq!(cues.len(), 2);
        assert_eq!(
            active_subtitle_at(&cues, 2_000).as_deref(),
            Some("你好世界 x < 5 和 <3")
        );
        assert_eq!(
            active_subtitle_at(&cues, 5_000).as_deref(),
            Some("Movie Dialogue: Test")
        );

        // UTF-16LE BOM Chinese SRT decoding
        let mut utf16le = vec![0xFF, 0xFE];
        for unit in sample.encode_utf16() {
            utf16le.extend_from_slice(&unit.to_le_bytes());
        }
        let decoded_u16 = decode_subtitle_bytes(&utf16le);
        let u16_cues = parse_subtitle_cues(&decoded_u16);
        assert_eq!(u16_cues.len(), 2);
        assert_eq!(
            active_subtitle_at(&u16_cues, 2_000).as_deref(),
            Some("你好世界 x < 5 和 <3")
        );
    }
}
