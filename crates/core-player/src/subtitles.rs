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

/// Loads a subtitle file from a local path or HTTP(S) URL (with optional headers)
/// and returns its UTF-8 text (lossily decoded if GBK/Latin-1 bytes appear).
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
        return Ok(String::from_utf8_lossy(&bytes).into_owned());
    }
    let path = trimmed
        .strip_prefix("file://")
        .unwrap_or(trimmed)
        .to_string();
    let bytes = tokio::task::spawn_blocking(move || std::fs::read(&path))
        .await
        .map_err(|e| AppError::Storage(format!("字幕读取任务中止: {e}")))?
        .map_err(|e| AppError::Storage(format!("读取本地字幕失败: {e}")))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Parses SRT, WebVTT, or ASS/SSA subtitle text into time-sorted cues.
pub fn parse_subtitle_cues(raw: &str) -> Vec<SubtitleCue> {
    let cleaned = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let mut cues = if cleaned.contains("[Events]") || cleaned.contains("Dialogue:") {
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
    for block in normalized.split("\n\n") {
        let mut lines = block
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .peekable();
        let Some(first) = lines.peek().copied() else {
            continue;
        };
        if first.starts_with("WEBVTT") || first.starts_with("NOTE") || first.starts_with("STYLE") {
            continue;
        }
        // Optional numeric cue index line
        if !first.contains("-->") {
            let _ = lines.next();
        }
        let Some(time_line) = lines.next() else {
            continue;
        };
        let Some((start_ms, end_ms)) = parse_arrow_timespan(time_line) else {
            continue;
        };
        let body: Vec<String> = lines
            .map(strip_subtitle_markup)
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
    out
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
    let mut in_angle = false;
    let mut in_brace = false;
    for ch in line.chars() {
        match ch {
            '<' => in_angle = true,
            '>' if in_angle => in_angle = false,
            '{' => in_brace = true,
            '}' if in_brace => in_brace = false,
            _ if !in_angle && !in_brace => out.push(ch),
            _ => {}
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
}
