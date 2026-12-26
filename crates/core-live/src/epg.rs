//! EPG (XMLTV & JSON) parsing and thread-safe daily programme cache.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::RwLock;

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use core_model::{AppError, EpgProgram};
use quick_xml::events::Event;
use quick_xml::Reader;
use serde::Deserialize;

/// Parsed XMLTV document including channel aliases (`display-name` -> `channel_id`).
#[derive(Debug, Clone, Default)]
pub struct ParsedXmltv {
    pub aliases: HashMap<String, String>,
    pub programs: Vec<EpgProgram>,
}

/// Parses an XMLTV EPG payload (`<tv><channel>...</channel><programme>...</programme></tv>`).
///
/// Sanitizes bare `&` characters outside XML entities and CDATA sections so real-world
/// feeds with titles like `R&B` or `Tom & Jerry` parse reliably.
pub fn parse_xmltv(xml: &str) -> Result<ParsedXmltv, AppError> {
    let cleaned = sanitize_xml_ampersands(xml.trim());
    let mut reader = Reader::from_str(cleaned.as_ref());
    reader.config_mut().trim_text(false);

    let mut aliases: HashMap<String, String> = HashMap::new();
    let mut programs: Vec<EpgProgram> = Vec::new();

    let mut current_channel_id: Option<String> = None;
    let mut current_prog: Option<PendingProgramme> = None;
    let mut current_tag: Option<String> = None;
    let mut text_buf = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_ascii_lowercase();
                text_buf.clear();
                match tag.as_str() {
                    "channel" => {
                        let mut id = String::new();
                        for attr in e.attributes().flatten() {
                            if attr.key.as_ref().eq_ignore_ascii_case(b"id") {
                                id = attr
                                    .unescape_value()
                                    .map(|v| v.into_owned())
                                    .unwrap_or_default();
                            }
                        }
                        if !id.is_empty() {
                            aliases.insert(normalize_channel_key(&id), id.clone());
                            current_channel_id = Some(id);
                        }
                    }
                    "programme" => {
                        let mut start = String::new();
                        let mut stop = String::new();
                        let mut channel = String::new();
                        for attr in e.attributes().flatten() {
                            let val = attr
                                .unescape_value()
                                .map(|v| v.into_owned())
                                .unwrap_or_default();
                            if attr.key.as_ref().eq_ignore_ascii_case(b"start") {
                                start = val;
                            } else if attr.key.as_ref().eq_ignore_ascii_case(b"stop") {
                                stop = val;
                            } else if attr.key.as_ref().eq_ignore_ascii_case(b"channel") {
                                channel = val;
                            }
                        }
                        current_prog = Some(PendingProgramme {
                            channel,
                            start_raw: start,
                            stop_raw: stop,
                            title: String::new(),
                            desc: None,
                        });
                    }
                    _ if current_channel_id.is_some() || current_prog.is_some() => {
                        current_tag = Some(tag);
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(e)) => {
                let s = e
                    .unescape()
                    .map_err(|err| AppError::ConfigParse(format!("XMLTV text error: {err}")))?;
                text_buf.push_str(&s);
            }
            Ok(Event::CData(e)) => {
                text_buf.push_str(&String::from_utf8_lossy(e.as_ref()));
            }
            Ok(Event::End(ref e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_ascii_lowercase();
                let val = text_buf.trim().to_string();
                match tag.as_str() {
                    "channel" => {
                        current_channel_id = None;
                        current_tag = None;
                    }
                    "display-name" => {
                        if let Some(ref ch_id) = current_channel_id {
                            if !val.is_empty() {
                                aliases.insert(normalize_channel_key(&val), ch_id.clone());
                            }
                        }
                        current_tag = None;
                    }
                    "programme" => {
                        if let Some(prog) = current_prog.take() {
                            if let (Ok(start_ts), Ok(end_ts)) = (
                                parse_xmltv_timestamp(&prog.start_raw),
                                parse_xmltv_timestamp(&prog.stop_raw),
                            ) {
                                if !prog.channel.is_empty() && !prog.title.is_empty() {
                                    programs.push(EpgProgram {
                                        channel: prog.channel,
                                        title: prog.title,
                                        start_ts,
                                        end_ts,
                                        description: prog.desc,
                                    });
                                }
                            }
                        }
                        current_tag = None;
                    }
                    "title" => {
                        if let (Some(prog), Some("title")) =
                            (current_prog.as_mut(), current_tag.as_deref())
                        {
                            if prog.title.is_empty() {
                                prog.title = val;
                            }
                        }
                        current_tag = None;
                    }
                    "desc" => {
                        if let (Some(prog), Some("desc")) =
                            (current_prog.as_mut(), current_tag.as_deref())
                        {
                            if !val.is_empty() {
                                prog.desc = Some(val);
                            }
                        }
                        current_tag = None;
                    }
                    _ => {
                        current_tag = None;
                    }
                }
                text_buf.clear();
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(AppError::ConfigParse(format!(
                    "Malformed XMLTV at pos {}: {err}",
                    reader.buffer_position()
                )));
            }
            _ => {}
        }
    }

    programs.sort_by_key(|p| p.start_ts);
    Ok(ParsedXmltv { aliases, programs })
}

/// Escapes bare `&` outside valid XML entity references and `<![CDATA[...]]>` blocks.
fn sanitize_xml_ampersands(xml: &str) -> Cow<'_, str> {
    if !xml.contains('&') {
        return Cow::Borrowed(xml);
    }
    let bytes = xml.as_bytes();
    let mut out = String::with_capacity(xml.len() + 32);
    let mut i = 0;
    let mut modified = false;

    while i < bytes.len() {
        if bytes[i..].starts_with(b"<![CDATA[") {
            if let Some(rel_end) = xml[i + 9..].find("]]>") {
                let end = i + 9 + rel_end + 3;
                out.push_str(&xml[i..end]);
                i = end;
                continue;
            } else {
                out.push_str(&xml[i..]);
                break;
            }
        }
        if bytes[i] == b'&' {
            if is_valid_xml_entity(&xml[i..]) {
                out.push('&');
                i += 1;
            } else {
                out.push_str("&amp;");
                modified = true;
                i += 1;
            }
        } else {
            let ch = xml[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }

    if modified {
        Cow::Owned(out)
    } else {
        Cow::Borrowed(xml)
    }
}

fn is_valid_xml_entity(s: &str) -> bool {
    let Some(rest) = s.strip_prefix('&') else {
        return false;
    };
    let Some(semi) = rest.find(';') else {
        return false;
    };
    if semi == 0 || semi > 12 {
        return false;
    }
    let entity = &rest[..semi];
    if matches!(entity, "amp" | "lt" | "gt" | "quot" | "apos") {
        return true;
    }
    if let Some(num) = entity.strip_prefix('#') {
        if let Some(hex) = num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
            return !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit());
        }
        return !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit());
    }
    false
}

/// Parses a JSON EPG response (DIYP-style `{ channel_name, date, epg_data }`).
///
/// Uses `tz_offset_secs` (e.g. `8 * 3600` for CST/UTC+8) when `start`/`end` are
/// local `HH:MM` clock strings.
pub fn parse_epg_json(json_str: &str, tz_offset_secs: i32) -> Result<Vec<EpgProgram>, AppError> {
    let doc: RawEpgJson = serde_json::from_str(json_str.trim())
        .map_err(|e| AppError::ConfigParse(format!("Invalid EPG JSON: {e}")))?;

    let offset = FixedOffset::east_opt(tz_offset_secs).ok_or_else(|| {
        AppError::ConfigParse(format!("Invalid timezone offset {tz_offset_secs}"))
    })?;

    let base_date = doc
        .date
        .as_deref()
        .and_then(|d| NaiveDate::parse_from_str(d.trim(), "%Y-%m-%d").ok());

    let mut programs = Vec::new();
    for item in doc.epg_data {
        let title = item.title.trim().to_string();
        if title.is_empty() {
            continue;
        }

        let (start_ts, mut end_ts) = if let (Some(s), Some(e)) = (item.start_ts, item.end_ts) {
            (s, e)
        } else {
            let date = base_date.ok_or_else(|| {
                AppError::ConfigParse("EPG JSON missing valid 'date' for HH:MM entries".into())
            })?;
            let start = parse_clock_on_date(date, &item.start, offset)?;
            let end = parse_clock_on_date(date, &item.end, offset)?;
            (start, end)
        };

        // Handle midnight rollover (e.g. 23:45 -> 00:15)
        if end_ts < start_ts {
            end_ts += 86_400;
        }

        programs.push(EpgProgram {
            channel: doc.channel_name.clone(),
            title,
            start_ts,
            end_ts,
            description: item
                .desc
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned),
        });
    }

    programs.sort_by_key(|p| p.start_ts);
    Ok(programs)
}

/// Thread-safe daily EPG programme cache supporting channel alias normalization.
#[derive(Debug, Default)]
pub struct EpgCache {
    inner: RwLock<EpgCacheState>,
}

#[derive(Debug, Default)]
struct EpgCacheState {
    /// `date ("YYYY-MM-DD") -> normalized_channel_id -> sorted deduplicated programs`
    days: HashMap<String, HashMap<String, Vec<EpgProgram>>>,
    /// `normalized_alias -> normalized_channel_id`
    aliases: HashMap<String, String>,
}

impl EpgCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts parsed XMLTV programmes and channel display-name aliases into a fixed `date` bucket.
    pub fn insert_xmltv(&self, date: &str, parsed: ParsedXmltv) {
        if let Ok(mut guard) = self.inner.write() {
            for (alias_key, ch_id) in parsed.aliases {
                guard
                    .aliases
                    .insert(alias_key, normalize_channel_key(&ch_id));
            }
            insert_programs_locked(&mut guard, date, parsed.programs);
        }
    }

    /// Inserts multi-day XMLTV programmes bucketed by each programme's actual local date
    /// (`YYYY-MM-DD` in `tz_offset_secs`), preventing 7-day feeds from crowding one day's bucket.
    pub fn insert_xmltv_by_program_date(&self, parsed: ParsedXmltv, tz_offset_secs: i32) {
        let offset = FixedOffset::east_opt(tz_offset_secs)
            .unwrap_or_else(|| FixedOffset::east_opt(0).expect("UTC offset"));
        if let Ok(mut guard) = self.inner.write() {
            for (alias_key, ch_id) in parsed.aliases {
                guard
                    .aliases
                    .insert(alias_key, normalize_channel_key(&ch_id));
            }
            let mut by_date: HashMap<String, Vec<EpgProgram>> = HashMap::new();
            for prog in parsed.programs {
                let date_key = offset
                    .timestamp_opt(prog.start_ts, 0)
                    .single()
                    .map(|dt| dt.format("%Y-%m-%d").to_string())
                    .unwrap_or_else(|| "1970-01-01".to_string());
                by_date.entry(date_key).or_default().push(prog);
            }
            for (date_key, progs) in by_date {
                insert_programs_locked(&mut guard, &date_key, progs);
            }
        }
    }

    /// Inserts a list of `EpgProgram` entries for `date`.
    pub fn insert_programs(&self, date: &str, programs: Vec<EpgProgram>) {
        if let Ok(mut guard) = self.inner.write() {
            insert_programs_locked(&mut guard, date, programs);
        }
    }

    /// Returns all cached programmes for `channel` on `date` sorted by `start_ts`.
    pub fn get_programs(&self, date: &str, channel: &str) -> Vec<EpgProgram> {
        let Ok(guard) = self.inner.read() else {
            return Vec::new();
        };
        let Some(day) = guard.days.get(date) else {
            return Vec::new();
        };

        let norm = normalize_channel_key(channel);
        if let Some(found) = lookup_channel_in_day(day, &guard.aliases, &norm) {
            return found;
        }

        // Fallback for CCTV descriptive channel names (e.g. "CCTV-1 综合" -> "cctv1",
        // "CCTV-5+ 体育赛事" -> "cctv5+") when XMLTV only declares `<channel id="CCTV1">`.
        if let Some(cctv_stem) = strip_cctv_descriptive_suffix(&norm) {
            if let Some(found) = lookup_channel_in_day(day, &guard.aliases, cctv_stem) {
                return found;
            }
        }

        Vec::new()
    }

    /// Returns `(currently_airing, next_up)` for `channel` at Unix timestamp `now_ts`.
    pub fn current_and_next(
        &self,
        date: &str,
        channel: &str,
        now_ts: i64,
    ) -> (Option<EpgProgram>, Option<EpgProgram>) {
        let programs = self.get_programs(date, channel);
        let mut current = None;
        let mut next = None;

        for (idx, prog) in programs.iter().enumerate() {
            if prog.start_ts <= now_ts && now_ts < prog.end_ts {
                current = Some(prog.clone());
                next = programs.get(idx + 1).cloned();
                break;
            }
            if prog.start_ts > now_ts && next.is_none() {
                next = Some(prog.clone());
                break;
            }
        }

        (current, next)
    }

    /// Evicts cached schedules for all dates other than `keep_date`.
    pub fn retain_date(&self, keep_date: &str) {
        if let Ok(mut guard) = self.inner.write() {
            guard.days.retain(|date, _| date == keep_date);
        }
    }

    /// Evicts cached schedules for all dates not present in `keep_dates`.
    pub fn retain_dates(&self, keep_dates: &[String]) {
        if let Ok(mut guard) = self.inner.write() {
            let keep: HashSet<&str> = keep_dates.iter().map(String::as_str).collect();
            guard.days.retain(|date, _| keep.contains(date.as_str()));
        }
    }

    /// H07: Atomically evicts ALL cached schedule dates AND channel display-name aliases
    /// so a previous live source's aliases can never hijack a reused channel ID in a new source.
    pub fn clear_all(&self) {
        if let Ok(mut guard) = self.inner.write() {
            guard.days.clear();
            guard.aliases.clear();
        }
    }
}

fn lookup_channel_in_day(
    day: &HashMap<String, Vec<EpgProgram>>,
    aliases: &HashMap<String, String>,
    norm: &str,
) -> Option<Vec<EpgProgram>> {
    if let Some(canonical) = aliases.get(norm) {
        if let Some(list) = day.get(canonical) {
            return Some(list.clone());
        }
    }
    day.get(norm).cloned()
}

fn insert_programs_locked(state: &mut EpgCacheState, date: &str, programs: Vec<EpgProgram>) {
    let day_map = state.days.entry(date.to_string()).or_default();
    let mut touched_keys: HashSet<String> = HashSet::new();

    for prog in programs {
        let key = normalize_channel_key(&prog.channel);
        let entry = day_map.entry(key.clone()).or_default();
        if let Some(existing) = entry
            .iter_mut()
            .find(|p| p.start_ts == prog.start_ts && p.title == prog.title)
        {
            if existing.description.is_none() && prog.description.is_some() {
                existing.description = prog.description;
            }
            if prog.end_ts > existing.end_ts {
                existing.end_ts = prog.end_ts;
            }
        } else {
            entry.push(prog);
            touched_keys.insert(key);
        }
    }

    for key in touched_keys {
        if let Some(list) = day_map.get_mut(&key) {
            list.sort_by_key(|p| p.start_ts);
        }
    }
}

/// Normalizes channel names/IDs so `"CCTV-1"`, `"CCTV-01 高清"`, `"CCTV1 [HD]"`,
/// and `"cctv 1"` match reliably while preserving distinct channels like `"CCTV5+"`
/// and `"CCTV4K"`.
pub fn normalize_channel_key(raw: &str) -> String {
    let stripped_brackets = strip_bracketed_tags(raw);
    let mut norm: String = stripped_brackets
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(*c, '-' | '_' | '·' | '—' | '/' | '｜' | '|'))
        .flat_map(char::to_lowercase)
        .collect();

    // Normalize leading zero on CCTV01..CCTV09 -> CCTV1..CCTV9
    if let Some(rest) = norm.strip_prefix("cctv0") {
        if rest.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            norm = format!("cctv{rest}");
        }
    }

    const QUALITY_SUFFIXES: &[&str] = &[
        "超高清",
        "蓝光",
        "超清",
        "高清",
        "标清",
        "流畅",
        "测试",
        "备用",
        "主线",
        "官方",
        "uhd",
        "fhd",
        "1080p",
        "720p",
        "50fps",
        "25fps",
        "h265",
        "hevc",
        "ipv6",
        "ipv4",
        "hd",
        "sd",
        "4k",
        "8k",
    ];

    loop {
        let mut changed = false;
        for suffix in QUALITY_SUFFIXES {
            if let Some(stem) = norm.strip_suffix(suffix) {
                if stem.is_empty() {
                    continue;
                }
                // Preserve dedicated UHD channels like "CCTV-4K" / "CCTV-8K" / "CCTV-HD"
                if stem == "cctv" && matches!(*suffix, "4k" | "8k" | "hd" | "uhd") {
                    continue;
                }
                norm = stem.to_string();
                changed = true;
                break;
            }
        }
        if !changed {
            break;
        }
    }

    norm
}

fn strip_bracketed_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut depth = 0usize;
    for ch in raw.chars() {
        match ch {
            '[' | '(' | '（' | '【' => depth += 1,
            ']' | ')' | '）' | '】' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    if out.trim().is_empty() {
        raw.to_string()
    } else {
        out
    }
}

fn strip_cctv_descriptive_suffix(norm: &str) -> Option<&str> {
    if !norm.starts_with("cctv") {
        return None;
    }
    const DESCRIPTIVE: &[&str] = &[
        "综合",
        "财经",
        "综艺",
        "中文国际",
        "国际",
        "体育赛事",
        "体育",
        "电影",
        "国防军事",
        "军事",
        "电视剧",
        "纪录",
        "科教",
        "戏曲",
        "社会与法",
        "新闻",
        "少儿",
        "音乐",
        "农业农村",
        "奥林匹克",
    ];
    for suffix in DESCRIPTIVE {
        if let Some(stem) = norm.strip_suffix(suffix) {
            if stem.len() > 4 {
                return Some(stem);
            }
        }
    }
    None
}

/// Parses XMLTV timestamp formats such as `"20261221190000 +0800"` or `"20261221190000"`.
pub fn parse_xmltv_timestamp(raw: &str) -> Result<i64, AppError> {
    let s = raw.trim();
    if let Ok(dt) = DateTime::parse_from_str(s, "%Y%m%d%H%M%S %z") {
        return Ok(dt.timestamp());
    }
    if let Ok(dt) = DateTime::parse_from_str(s, "%Y%m%d%H%M%S%z") {
        return Ok(dt.timestamp());
    }
    if let Ok(dt) = DateTime::parse_from_str(s, "%Y%m%d%H%M %z") {
        return Ok(dt.timestamp());
    }
    if let Ok(naive) = NaiveDateTime::parse_from_str(s, "%Y%m%d%H%M%S") {
        return Ok(naive.and_utc().timestamp());
    }
    Err(AppError::ConfigParse(format!(
        "Unrecognized XMLTV timestamp: '{s}'"
    )))
}

fn parse_clock_on_date(date: NaiveDate, clock: &str, offset: FixedOffset) -> Result<i64, AppError> {
    let trimmed = clock.trim();
    let time = NaiveTime::parse_from_str(trimmed, "%H:%M")
        .or_else(|_| NaiveTime::parse_from_str(trimmed, "%H:%M:%S"))
        .map_err(|e| AppError::ConfigParse(format!("Invalid EPG time '{trimmed}': {e}")))?;
    let naive_dt = date.and_time(time);
    offset
        .from_local_datetime(&naive_dt)
        .single()
        .map(|dt| dt.timestamp())
        .ok_or_else(|| AppError::ConfigParse(format!("Ambiguous EPG datetime '{date} {trimmed}'")))
}

struct PendingProgramme {
    channel: String,
    start_raw: String,
    stop_raw: String,
    title: String,
    desc: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawEpgJson {
    #[serde(default)]
    channel_name: String,
    #[serde(default)]
    date: Option<String>,
    #[serde(default)]
    epg_data: Vec<RawEpgJsonItem>,
}

#[derive(Debug, Deserialize)]
struct RawEpgJsonItem {
    #[serde(default)]
    title: String,
    #[serde(default)]
    start: String,
    #[serde(default)]
    end: String,
    #[serde(default)]
    start_ts: Option<i64>,
    #[serde(default)]
    end_ts: Option<i64>,
    #[serde(default)]
    desc: Option<String>,
}
