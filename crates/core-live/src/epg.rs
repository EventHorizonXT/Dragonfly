//! EPG (XMLTV & JSON) parsing and thread-safe daily programme cache.

use std::collections::HashMap;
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
pub fn parse_xmltv(xml: &str) -> Result<ParsedXmltv, AppError> {
    let mut reader = Reader::from_str(xml.trim());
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
    /// `date ("YYYY-MM-DD") -> normalized_channel_id -> sorted programs`
    days: HashMap<String, HashMap<String, Vec<EpgProgram>>>,
    /// `normalized_alias -> normalized_channel_id`
    aliases: HashMap<String, String>,
}

impl EpgCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts parsed XMLTV programmes and channel display-name aliases for `date`.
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
        let norm = normalize_channel_key(channel);
        let canonical = guard.aliases.get(&norm).unwrap_or(&norm);

        guard
            .days
            .get(date)
            .and_then(|day| day.get(canonical).or_else(|| day.get(&norm)))
            .cloned()
            .unwrap_or_default()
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
}

fn insert_programs_locked(state: &mut EpgCacheState, date: &str, programs: Vec<EpgProgram>) {
    let day_map = state.days.entry(date.to_string()).or_default();
    for prog in programs {
        let key = normalize_channel_key(&prog.channel);
        let entry = day_map.entry(key).or_default();
        entry.push(prog);
    }
    for list in day_map.values_mut() {
        list.sort_by_key(|p| p.start_ts);
    }
}

/// Normalizes channel names/IDs so `"CCTV-1"`, `"cctv1"`, and `"CCTV 1"` match reliably.
pub fn normalize_channel_key(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_whitespace() && *c != '-' && *c != '_')
        .flat_map(char::to_lowercase)
        .collect()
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
