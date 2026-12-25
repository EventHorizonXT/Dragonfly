//! Native 5-provider Cloud-Drive QR Code Login engine:
//! - Quark (夸克网盘): `uop.quark.cn` CAS QR -> `pan.quark.cn/account/info` + `drive-pc.quark.cn` Cookie (`__pus`, `__puus`, ...)
//! - UC (UC 网盘): `api.open.uc.cn` CAS QR -> `drive.uc.cn/account/info` + `pc-api.uc.cn` Cookie (`__pus`, `__puus`, ...)
//! - Aliyun Drive (阿里云盘): `passport.aliyundrive.com` QR -> Base64 `bizExt` -> `refreshToken`
//! - 115 (115 网盘): `qrcodeapi.115.com` token/long-poll -> `passportapi.115.com` Cookie (`UID`, `CID`, `SEID`, `KID`)
//! - Bilibili (哔哩哔哩): `passport.bilibili.com` QR -> `Set-Cookie` + redirect query (`SESSDATA`, `bili_jct`, `DedeUserID`)
//!
//! All network endpoints use official first-party HTTPS web/PC login flows with domain-allowlisted
//! hop-by-hop redirect handling, bounded response reads, strict auth-credential verification,
//! and sanitized error messages that never expose secrets, tickets, or raw URLs.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use core_model::AppError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

const BROWSER_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

const QUARK_CLIENT_ID: &str = "532";
const UC_CLIENT_ID: &str = "381";
const QUARK_QR_BASE: &str = "https://su.quark.cn/4_eMHBJ";
const UC_QR_BASE: &str = "https://su.uc.cn/1_n0ZCv";

/// Maximum redirect hops followed during login exchange.
const MAX_REDIRECT_HOPS: usize = 5;
/// Hard ceiling on uncompressed response body bytes to guard against abnormal payloads.
const MAX_RESPONSE_BYTES: usize = 512 * 1024;
/// Overall session lifetime ceiling (5 minutes) so stalled polling terminates cleanly.
pub const SESSION_MAX_AGE_MS: u64 = 5 * 60 * 1000;

static REQUEST_SEQ: AtomicU64 = AtomicU64::new(1);

/// Supported cloud-drive / media providers for one-tap QR code login.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CloudQrProvider {
    Quark,
    Uc,
    Ali,
    Pan115,
    Bili,
}

impl CloudQrProvider {
    pub const ALL: [CloudQrProvider; 5] = [
        CloudQrProvider::Quark,
        CloudQrProvider::Uc,
        CloudQrProvider::Ali,
        CloudQrProvider::Pan115,
        CloudQrProvider::Bili,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Quark => "quark",
            Self::Uc => "uc",
            Self::Ali => "ali",
            Self::Pan115 => "115",
            Self::Bili => "bili",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Quark => "夸克网盘",
            Self::Uc => "UC 网盘",
            Self::Ali => "阿里云盘",
            Self::Pan115 => "115 网盘",
            Self::Bili => "哔哩哔哩",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Quark => "夸克",
            Self::Uc => "UC",
            Self::Ali => "阿里",
            Self::Pan115 => "115",
            Self::Bili => "B站",
        }
    }

    pub fn app_hint(self) -> &'static str {
        match self {
            Self::Quark => "夸克 App",
            Self::Uc => "手机 UC 浏览器",
            Self::Ali => "阿里云盘 App",
            Self::Pan115 => "115 App",
            Self::Bili => "哔哩哔哩 App",
        }
    }

    pub fn credential_label(self) -> &'static str {
        match self {
            Self::Ali => "Refresh Token",
            _ => "Cookie",
        }
    }

    pub fn kv_key(self) -> &'static str {
        match self {
            Self::Quark => "cloud_quark_cookie",
            Self::Uc => "cloud_uc_cookie",
            Self::Ali => "cloud_ali_token",
            Self::Pan115 => "cloud_115_cookie",
            Self::Bili => "cloud_bili_cookie",
        }
    }

    fn allowed_host_suffixes(self) -> &'static [&'static str] {
        match self {
            Self::Quark => &["quark.cn"],
            Self::Uc => &["uc.cn"],
            Self::Ali => &["aliyundrive.com", "alipan.com"],
            Self::Pan115 => &["115.com"],
            Self::Bili => &["bilibili.com", "biligame.com"],
        }
    }
}

/// Active QR login session returned by [`start_cloud_qr_login`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudQrSession {
    pub provider: CloudQrProvider,
    /// Exact URL/content to encode into the QR matrix displayed to the user.
    pub qr_content: String,
    /// Provider session token (`token` / `ck` / `uid` / `qrcode_key`).
    pub token: String,
    /// Secondary session parameter (`request_id` / `t` / `time`).
    pub aux_a: String,
    /// Tertiary session parameter (115 `sign`).
    pub aux_b: String,
    /// Creation timestamp in UNIX milliseconds for overall deadline enforcement.
    #[serde(default)]
    pub created_at_ms: u64,
}

impl CloudQrSession {
    pub fn is_expired_by_clock(&self) -> bool {
        if self.created_at_ms == 0 {
            return false;
        }
        let now = now_millis_u64();
        now.saturating_sub(self.created_at_ms) >= SESSION_MAX_AGE_MS
    }
}

/// Result of a single poll cycle from [`poll_cloud_qr_login`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloudQrPollResult {
    /// Waiting for user to scan the QR code.
    Waiting,
    /// User scanned the QR code on their phone and is confirming authorization.
    Scanned,
    /// Login succeeded and credential (Cookie or Refresh Token) was extracted.
    Confirmed {
        credential: String,
        account_hint: Option<String>,
    },
    /// QR code expired; prompt user to refresh.
    Expired,
    /// User cancelled authorization on their phone.
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum QuarkPollState {
    Waiting,
    Expired,
    Confirmed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Pan115PollState {
    Waiting,
    Scanned,
    Confirmed,
    Expired,
    Cancelled,
}

struct SafeFetchOutcome {
    body: String,
    cookies: BTreeMap<String, String>,
}

fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn now_millis_u64() -> u64 {
    u64::try_from(now_millis()).unwrap_or(u64::MAX)
}

fn gen_request_id() -> String {
    let seq = REQUEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let ms = now_millis();
    format!(
        "{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}",
        (ms & 0xffff_ffff) as u32,
        ((ms >> 32) & 0xffff) as u16,
        (seq & 0x0fff) as u16,
        ((ms ^ (seq as u128)) & 0x0fff) as u16,
        ((ms.wrapping_mul(6364136223846793005u128) ^ (seq as u128)) & 0xffff_ffff_ffff) as u64
    )
}

fn build_http_client(timeout_secs: u64) -> Result<reqwest::Client, AppError> {
    reqwest::Client::builder()
        .user_agent(BROWSER_UA)
        .connect_timeout(Duration::from_secs(timeout_secs.min(8)))
        .timeout(Duration::from_secs(timeout_secs))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| AppError::Network("创建扫码登录网络客户端失败".to_string()))
}

fn sanitize_reqwest_error(action: &str, err: &reqwest::Error) -> AppError {
    let reason = if err.is_connect() {
        "网络连接失败"
    } else if err.is_timeout() {
        "网络请求超时"
    } else if err.is_decode() || err.is_body() {
        "响应内容读取异常"
    } else if let Some(status) = err.status() {
        return AppError::Network(format!("{action}（HTTP {}）", status.as_u16()));
    } else {
        "网络请求异常"
    };
    let _ = err;
    AppError::Network(format!("{action}：{reason}"))
}

pub(crate) fn is_allowed_provider_url(provider: CloudQrProvider, url: &Url) -> bool {
    if url.scheme() != "https" {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let host_lc = host.to_ascii_lowercase();
    provider.allowed_host_suffixes().iter().any(|suffix| {
        host_lc == *suffix
            || (host_lc.len() > suffix.len()
                && host_lc.ends_with(suffix)
                && host_lc.as_bytes()[host_lc.len() - suffix.len() - 1] == b'.')
    })
}

fn collect_set_cookies(headers: &reqwest::header::HeaderMap) -> Vec<String> {
    headers
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok().map(ToOwned::to_owned))
        .collect()
}

fn cookie_header_indicates_deletion(raw: &str, val: &str) -> bool {
    if val.is_empty() || val.eq_ignore_ascii_case("deleted") {
        return true;
    }
    for attr in raw.split(';').skip(1) {
        let trimmed = attr.trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            let k_lc = k.trim().to_ascii_lowercase();
            let v_trim = v.trim();
            if k_lc == "max-age" {
                if let Ok(secs) = v_trim.parse::<i64>() {
                    if secs <= 0 {
                        return true;
                    }
                }
            } else if k_lc == "expires" && (v_trim.contains("1970") || v_trim.contains("1969")) {
                return true;
            }
        }
    }
    false
}

/// Merges HTTP `Set-Cookie` header strings into a deduplicated `name -> value` jar.
/// Explicit deletion directives (`Max-Age<=0`, epoch `Expires`, empty or `deleted` value)
/// remove any prior entry of the same cookie name.
pub fn merge_set_cookies(jar: &mut BTreeMap<String, String>, set_cookie_headers: &[String]) {
    for raw in set_cookie_headers {
        let Some(first_pair) = raw.split(';').next() else {
            continue;
        };
        let Some((k, v)) = first_pair.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        if key.is_empty() {
            continue;
        }
        if cookie_header_indicates_deletion(raw, val) {
            jar.remove(key);
            continue;
        }
        jar.insert(key.to_string(), val.to_string());
    }
}

/// Formats a `name -> value` cookie jar into a clean HTTP `Cookie` header value.
pub fn format_cookie_header(jar: &BTreeMap<String, String>) -> String {
    jar.iter()
        .filter(|(k, v)| !k.trim().is_empty() && !v.trim().is_empty())
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ")
}

async fn read_bounded_body(
    mut resp: reqwest::Response,
    action: &str,
) -> Result<String, reqwest::Error> {
    let mut buf = Vec::with_capacity(4096);
    while let Some(chunk) = resp.chunk().await? {
        if buf.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
            let _ = action;
            // Truncate cleanly? Better to fail closed by signaling size overflow outside,
            // so caller sees an explicit AppError rather than partial JSON.
            buf.clear();
            buf.extend_from_slice(b"__SIZE_OVERFLOW__");
            break;
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

#[allow(clippy::too_many_arguments)]
async fn fetch_safe(
    client: &reqwest::Client,
    provider: CloudQrProvider,
    initial_url: &str,
    referer: &str,
    form: Option<&[(&str, &str)]>,
    initial_jar: &BTreeMap<String, String>,
    action: &str,
    allow_read_timeout_as_waiting: bool,
) -> Result<Option<SafeFetchOutcome>, AppError> {
    let mut current_url = Url::parse(initial_url)
        .map_err(|_| AppError::Network(format!("{action}：请求地址无效")))?;
    if !is_allowed_provider_url(provider, &current_url) {
        return Err(AppError::Network(format!(
            "{action}：目标域名不在安全白名单"
        )));
    }

    let mut jar = initial_jar.clone();
    let mut is_post = form.is_some();

    for hop in 0..=MAX_REDIRECT_HOPS {
        let mut req = if is_post {
            let b = client.post(current_url.as_str());
            if let Some(fields) = form {
                b.form(fields)
            } else {
                b
            }
        } else {
            client.get(current_url.as_str())
        };
        req = req.header("Referer", referer);
        let cookie_hdr = format_cookie_header(&jar);
        if !cookie_hdr.is_empty() {
            req = req.header("Cookie", cookie_hdr);
        }

        let resp = match req.send().await {
            Ok(r) => r,
            Err(e) if allow_read_timeout_as_waiting && e.is_timeout() && !e.is_connect() => {
                return Ok(None);
            }
            Err(e) => return Err(sanitize_reqwest_error(action, &e)),
        };

        merge_set_cookies(&mut jar, &collect_set_cookies(resp.headers()));

        let status = resp.status();
        if status.is_redirection() {
            if hop == MAX_REDIRECT_HOPS {
                return Err(AppError::Network(format!("{action}：重定向次数过多")));
            }
            let loc = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AppError::Network(format!("{action}：重定向缺少目标地址")))?;
            let next_url = current_url
                .join(loc)
                .map_err(|_| AppError::Network(format!("{action}：重定向地址无效")))?;
            if !is_allowed_provider_url(provider, &next_url) {
                return Err(AppError::Network(format!(
                    "{action}：拒绝跳转至非官方登录域"
                )));
            }
            if matches!(status.as_u16(), 301..=303) {
                is_post = false;
            }
            current_url = next_url;
            continue;
        }

        if !status.is_success() {
            return Err(AppError::Network(format!(
                "{action}（HTTP {}）",
                status.as_u16()
            )));
        }

        let body = match read_bounded_body(resp, action).await {
            Ok(b) => b,
            Err(e) if allow_read_timeout_as_waiting && e.is_timeout() && !e.is_connect() => {
                return Ok(None);
            }
            Err(e) => return Err(sanitize_reqwest_error(action, &e)),
        };
        if body == "__SIZE_OVERFLOW__" {
            return Err(AppError::Network(format!("{action}：响应体超出安全上限")));
        }

        return Ok(Some(SafeFetchOutcome { body, cookies: jar }));
    }

    Err(AppError::Network(format!("{action}：重定向次数过多")))
}

fn json_as_i64(val: &Value) -> Option<i64> {
    match val {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn json_truthy_state(val: Option<&Value>) -> Option<bool> {
    match val {
        Some(Value::Bool(b)) => Some(*b),
        Some(Value::Number(n)) => n.as_i64().map(|v| v != 0),
        Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "1" | "true" => Some(true),
            "0" | "false" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn validate_quark_uc_account_info(json_str: &str) -> Result<Option<String>, AppError> {
    if json_str.trim().is_empty() {
        return Ok(None);
    }
    let v: Value = serde_json::from_str(json_str)
        .map_err(|_| AppError::ConfigParse("解析网盘用户信息响应失败".to_string()))?;
    if let Some(false) = v.get("success").and_then(Value::as_bool) {
        return Err(AppError::ConfigParse("网盘登录态校验未通过".to_string()));
    }
    if let Some(status) = v.get("status").and_then(json_as_i64) {
        if !matches!(status, 0 | 200 | 2_000_000) {
            return Err(AppError::ConfigParse(format!(
                "网盘登录态兑换失败（状态码 {status}）"
            )));
        }
    }
    if let Some(code) = v.get("code").and_then(json_as_i64) {
        if !matches!(code, 0 | 200 | 2_000_000) {
            return Err(AppError::ConfigParse(format!(
                "网盘登录态兑换失败（错误码 {code}）"
            )));
        }
    }
    let account_hint = v
        .pointer("/data/nickname")
        .or_else(|| v.pointer("/data/mobilekps"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    Ok(account_hint)
}

pub(crate) fn validate_quark_uc_jar(
    jar: &BTreeMap<String, String>,
    followup_succeeded: bool,
    has_account_info: bool,
) -> Result<String, AppError> {
    let has_pus = jar.get("__pus").is_some_and(|v| !v.trim().is_empty());
    let has_puus = jar.get("__puus").is_some_and(|v| !v.trim().is_empty());
    if !has_pus {
        return Err(AppError::ConfigParse(
            "扫码已确认但缺少核心登录凭证（__pus），已保留原有配置".to_string(),
        ));
    }
    if !has_puus && !(followup_succeeded && has_account_info) {
        return Err(AppError::ConfigParse(
            "网盘会话兑换未完成（缺少 __puus），已保留原有配置，请重试".to_string(),
        ));
    }
    let cookie = format_cookie_header(jar);
    if cookie.is_empty() {
        return Err(AppError::ConfigParse(
            "扫码已确认但未获取到有效 Cookie，请重新扫码重试".to_string(),
        ));
    }
    Ok(cookie)
}

/// Starts a fresh QR code login session for the requested cloud provider.
pub async fn start_cloud_qr_login(provider: CloudQrProvider) -> Result<CloudQrSession, AppError> {
    let client = build_http_client(12)?;
    let empty_jar = BTreeMap::new();
    match provider {
        CloudQrProvider::Quark => {
            let rid = gen_request_id();
            let url = format!(
                "https://uop.quark.cn/cas/ajax/getTokenForQrcodeLogin?client_id={QUARK_CLIENT_ID}&v=1.2&request_id={rid}"
            );
            let out = fetch_safe(
                &client,
                provider,
                &url,
                "https://pan.quark.cn/",
                None,
                &empty_jar,
                "请求夸克二维码失败",
                false,
            )
            .await?
            .ok_or_else(|| AppError::Network("请求夸克二维码超时".to_string()))?;
            parse_quark_uc_token_response(CloudQrProvider::Quark, &rid, &out.body)
        }
        CloudQrProvider::Uc => {
            let rid = gen_request_id();
            let url = format!(
                "https://api.open.uc.cn/cas/ajax/getTokenForQrcodeLogin?client_id={UC_CLIENT_ID}&v=1.2&request_id={rid}"
            );
            let out = fetch_safe(
                &client,
                provider,
                &url,
                "https://drive.uc.cn/",
                None,
                &empty_jar,
                "请求 UC 二维码失败",
                false,
            )
            .await?
            .ok_or_else(|| AppError::Network("请求 UC 二维码超时".to_string()))?;
            parse_quark_uc_token_response(CloudQrProvider::Uc, &rid, &out.body)
        }
        CloudQrProvider::Ali => {
            let url = "https://passport.aliyundrive.com/newlogin/qrcode/generate.do?appName=aliyun_drive&fromSite=52&appEntrance=web&isMobile=false&lang=zh_CN&returnUrl=&bizParams=&_bx-v=2.0.31";
            let out = fetch_safe(
                &client,
                provider,
                url,
                "https://www.alipan.com/",
                None,
                &empty_jar,
                "请求阿里云盘二维码失败",
                false,
            )
            .await?
            .ok_or_else(|| AppError::Network("请求阿里云盘二维码超时".to_string()))?;
            parse_ali_generate_response(&out.body)
        }
        CloudQrProvider::Pan115 => {
            let url = "https://qrcodeapi.115.com/api/1.0/web/1.0/token/";
            let out = fetch_safe(
                &client,
                provider,
                url,
                "https://115.com/",
                None,
                &empty_jar,
                "请求 115 二维码失败",
                false,
            )
            .await?
            .ok_or_else(|| AppError::Network("请求 115 二维码超时".to_string()))?;
            parse_115_token_response(&out.body)
        }
        CloudQrProvider::Bili => {
            let url = "https://passport.bilibili.com/x/passport-login/web/qrcode/generate";
            let out = fetch_safe(
                &client,
                provider,
                url,
                "https://www.bilibili.com/",
                None,
                &empty_jar,
                "请求 B 站二维码失败",
                false,
            )
            .await?
            .ok_or_else(|| AppError::Network("请求 B 站二维码超时".to_string()))?;
            parse_bili_generate_response(&out.body)
        }
    }
}

/// Polls an active QR login session once and exchanges for the final Cookie/Token upon confirmation.
pub async fn poll_cloud_qr_login(session: &CloudQrSession) -> Result<CloudQrPollResult, AppError> {
    if session.is_expired_by_clock() {
        return Ok(CloudQrPollResult::Expired);
    }
    match session.provider {
        CloudQrProvider::Quark => poll_quark_or_uc(session, true).await,
        CloudQrProvider::Uc => poll_quark_or_uc(session, false).await,
        CloudQrProvider::Ali => poll_ali(session).await,
        CloudQrProvider::Pan115 => poll_115(session).await,
        CloudQrProvider::Bili => poll_bili(session).await,
    }
}

async fn poll_quark_or_uc(
    session: &CloudQrSession,
    is_quark: bool,
) -> Result<CloudQrPollResult, AppError> {
    let client = build_http_client(10)?;
    let provider = if is_quark {
        CloudQrProvider::Quark
    } else {
        CloudQrProvider::Uc
    };
    let (host, client_id, referer) = if is_quark {
        (
            "https://uop.quark.cn",
            QUARK_CLIENT_ID,
            "https://pan.quark.cn/",
        )
    } else {
        (
            "https://api.open.uc.cn",
            UC_CLIENT_ID,
            "https://drive.uc.cn/",
        )
    };
    let poll_url = format!(
        "{host}/cas/ajax/getServiceTicketByQrcodeToken?client_id={client_id}&v=1.2&token={}&request_id={}",
        urlencoding_minimal(&session.token),
        urlencoding_minimal(&session.aux_a)
    );
    let empty_jar = BTreeMap::new();
    let out = fetch_safe(
        &client,
        provider,
        &poll_url,
        referer,
        None,
        &empty_jar,
        "轮询扫码状态失败",
        false,
    )
    .await?
    .ok_or_else(|| AppError::Network("轮询扫码状态超时".to_string()))?;

    match parse_quark_uc_poll_response(&out.body)? {
        QuarkPollState::Waiting => Ok(CloudQrPollResult::Waiting),
        QuarkPollState::Expired => Ok(CloudQrPollResult::Expired),
        QuarkPollState::Confirmed(st) => exchange_quark_uc_ticket(&client, is_quark, &st).await,
    }
}

async fn exchange_quark_uc_ticket(
    client: &reqwest::Client,
    is_quark: bool,
    service_ticket: &str,
) -> Result<CloudQrPollResult, AppError> {
    let provider = if is_quark {
        CloudQrProvider::Quark
    } else {
        CloudQrProvider::Uc
    };
    let (info_url, config_url, member_url, referer) = if is_quark {
        (
            format!(
                "https://pan.quark.cn/account/info?st={}&lw=scan",
                urlencoding_minimal(service_ticket)
            ),
            "https://drive-pc.quark.cn/1/clouddrive/config?pr=ucpro&fr=pc",
            "https://drive-pc.quark.cn/1/clouddrive/member?pr=ucpro&fr=pc",
            "https://pan.quark.cn/",
        )
    } else {
        (
            format!(
                "https://drive.uc.cn/account/info?st={}",
                urlencoding_minimal(service_ticket)
            ),
            "https://pc-api.uc.cn/1/clouddrive/config?pr=UCBrowser&fr=pc",
            "https://pc-api.uc.cn/1/clouddrive/member?pr=UCBrowser&fr=pc",
            "https://drive.uc.cn/",
        )
    };

    let empty_jar = BTreeMap::new();
    let info_out = fetch_safe(
        client,
        provider,
        &info_url,
        referer,
        None,
        &empty_jar,
        "兑换网盘登录态失败",
        false,
    )
    .await?
    .ok_or_else(|| AppError::Network("兑换网盘登录态超时".to_string()))?;

    let mut jar = info_out.cookies;
    let account_hint = validate_quark_uc_account_info(&info_out.body)?;

    // Follow up against drive-pc / pc-api so `__puus` is minted into our jar.
    let mut followup_succeeded = false;
    let mut last_followup_err: Option<AppError> = None;
    for followup in [config_url, member_url] {
        if jar.is_empty() {
            break;
        }
        match fetch_safe(
            client,
            provider,
            followup,
            referer,
            None,
            &jar,
            "获取网盘会话票据失败",
            false,
        )
        .await
        {
            Ok(Some(out)) => {
                jar = out.cookies;
                followup_succeeded = true;
            }
            Ok(None) => {}
            Err(err) => {
                last_followup_err = Some(err);
            }
        }
    }

    if !followup_succeeded && !jar.get("__puus").is_some_and(|v| !v.trim().is_empty()) {
        if let Some(err) = last_followup_err {
            return Err(err);
        }
    }

    let final_cookie = validate_quark_uc_jar(&jar, followup_succeeded, account_hint.is_some())?;
    Ok(CloudQrPollResult::Confirmed {
        credential: final_cookie,
        account_hint,
    })
}

async fn poll_ali(session: &CloudQrSession) -> Result<CloudQrPollResult, AppError> {
    let client = build_http_client(10)?;
    let form = [
        ("t", session.aux_a.as_str()),
        ("ck", session.token.as_str()),
        ("appName", "aliyun_drive"),
        ("appEntrance", "web"),
        ("isMobile", "false"),
        ("lang", "zh_CN"),
        ("returnUrl", ""),
        ("navlanguage", "zh-CN"),
        ("fromSite", "52"),
    ];
    let empty_jar = BTreeMap::new();
    let out = fetch_safe(
        &client,
        CloudQrProvider::Ali,
        "https://passport.aliyundrive.com/newlogin/qrcode/query.do?appName=aliyun_drive&fromSite=52&_bx-v=2.0.31",
        "https://www.alipan.com/",
        Some(&form),
        &empty_jar,
        "轮询阿里云盘扫码状态失败",
        false,
    )
    .await?
    .ok_or_else(|| AppError::Network("轮询阿里云盘扫码状态超时".to_string()))?;

    parse_ali_poll_response(&out.body)
}

async fn poll_115(session: &CloudQrSession) -> Result<CloudQrPollResult, AppError> {
    // 115 status endpoint uses HTTP long-polling; a genuine read timeout (not connect failure) means Waiting.
    let client = build_http_client(8)?;
    let status_url = format!(
        "https://qrcodeapi.115.com/get/status/?uid={}&time={}&sign={}&_={}",
        urlencoding_minimal(&session.token),
        urlencoding_minimal(&session.aux_a),
        urlencoding_minimal(&session.aux_b),
        now_millis()
    );
    let empty_jar = BTreeMap::new();
    let Some(out) = fetch_safe(
        &client,
        CloudQrProvider::Pan115,
        &status_url,
        "https://115.com/",
        None,
        &empty_jar,
        "轮询 115 扫码状态失败",
        true,
    )
    .await?
    else {
        return Ok(CloudQrPollResult::Waiting);
    };

    match parse_115_status_response(&out.body)? {
        Pan115PollState::Waiting => Ok(CloudQrPollResult::Waiting),
        Pan115PollState::Scanned => Ok(CloudQrPollResult::Scanned),
        Pan115PollState::Expired => Ok(CloudQrPollResult::Expired),
        Pan115PollState::Cancelled => Ok(CloudQrPollResult::Cancelled),
        Pan115PollState::Confirmed => {
            let login_client = build_http_client(12)?;
            let form = [("account", session.token.as_str()), ("app", "web")];
            let login_out = fetch_safe(
                &login_client,
                CloudQrProvider::Pan115,
                "https://passportapi.115.com/app/1.0/web/1.0/login/qrcode/",
                "https://115.com/",
                Some(&form),
                &empty_jar,
                "兑换 115 Cookie 失败",
                false,
            )
            .await?
            .ok_or_else(|| AppError::Network("兑换 115 Cookie 超时".to_string()))?;

            let (cookie, account_hint) =
                parse_115_login_cookie_jar(&login_out.body, &login_out.cookies)?;
            Ok(CloudQrPollResult::Confirmed {
                credential: cookie,
                account_hint,
            })
        }
    }
}

async fn poll_bili(session: &CloudQrSession) -> Result<CloudQrPollResult, AppError> {
    let client = build_http_client(10)?;
    let url = format!(
        "https://passport.bilibili.com/x/passport-login/web/qrcode/poll?qrcode_key={}",
        urlencoding_minimal(&session.token)
    );
    let empty_jar = BTreeMap::new();
    let out = fetch_safe(
        &client,
        CloudQrProvider::Bili,
        &url,
        "https://www.bilibili.com/",
        None,
        &empty_jar,
        "轮询 B 站扫码状态失败",
        false,
    )
    .await?
    .ok_or_else(|| AppError::Network("轮询 B 站扫码状态超时".to_string()))?;

    parse_bili_poll_jar(&out.body, &out.cookies)
}

fn urlencoding_minimal(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub(crate) fn parse_quark_uc_token_response(
    provider: CloudQrProvider,
    request_id: &str,
    json_str: &str,
) -> Result<CloudQrSession, AppError> {
    let v: Value = serde_json::from_str(json_str).map_err(|_| {
        AppError::ConfigParse(format!("解析 {} 二维码响应失败", provider.display_name()))
    })?;
    let status = v.get("status").and_then(json_as_i64).unwrap_or(-1);
    if status != 2_000_000 {
        return Err(AppError::ConfigParse(format!(
            "{} 二维码申请失败（状态码 {status}）",
            provider.display_name()
        )));
    }
    let token = v
        .pointer("/data/members/token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AppError::ConfigParse(format!("{} 返回缺少 token", provider.display_name()))
        })?
        .to_string();

    let qr_content = match provider {
        CloudQrProvider::Quark => format!(
            "{QUARK_QR_BASE}?uc_param_str=&token={}&client_id={QUARK_CLIENT_ID}&uc_biz_str=S%3Acustom%7COPT%3ASAREA%400%7COPT%3AIMMERSIVE%401%7COPT%3ABACK_BTN_STYLE%400",
            urlencoding_minimal(&token)
        ),
        CloudQrProvider::Uc => format!(
            "{UC_QR_BASE}?uc_param_str=dsdnfrpfbivesscpgimibtbmnijblauputogpintnwktprchmt&token={}&client_id={UC_CLIENT_ID}&uc_biz_str=S%3Acustom%7CC%3Atitlebar_fix",
            urlencoding_minimal(&token)
        ),
        _ => return Err(AppError::ConfigParse("不支持的 CAS 提供商".to_string())),
    };

    Ok(CloudQrSession {
        provider,
        qr_content,
        token,
        aux_a: request_id.to_string(),
        aux_b: String::new(),
        created_at_ms: now_millis_u64(),
    })
}

fn parse_quark_uc_poll_response(json_str: &str) -> Result<QuarkPollState, AppError> {
    let v: Value = serde_json::from_str(json_str)
        .map_err(|_| AppError::ConfigParse("解析扫码状态 JSON 失败".to_string()))?;
    let status = v.get("status").and_then(json_as_i64).unwrap_or(-1);
    match status {
        2_000_000 => {
            let st = v
                .pointer("/data/members/service_ticket")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    AppError::ConfigParse("扫码已确认但缺少 service_ticket".to_string())
                })?;
            Ok(QuarkPollState::Confirmed(st.to_string()))
        }
        50_004_001 => Ok(QuarkPollState::Waiting),
        50_004_002 => Ok(QuarkPollState::Expired),
        other => {
            let msg = v.get("message").and_then(Value::as_str).unwrap_or("");
            if msg.contains("过期") || msg.to_ascii_lowercase().contains("expire") {
                Ok(QuarkPollState::Expired)
            } else {
                Err(AppError::ConfigParse(format!(
                    "扫码轮询异常（状态码 {other}）"
                )))
            }
        }
    }
}

pub(crate) fn parse_ali_generate_response(json_str: &str) -> Result<CloudQrSession, AppError> {
    let v: Value = serde_json::from_str(json_str)
        .map_err(|_| AppError::ConfigParse("解析阿里云盘二维码响应失败".to_string()))?;
    if v.pointer("/content/success").and_then(Value::as_bool) == Some(false) {
        return Err(AppError::ConfigParse("阿里云盘二维码申请失败".to_string()));
    }
    let data = v
        .pointer("/content/data")
        .ok_or_else(|| AppError::ConfigParse("阿里云盘二维码响应缺少 content.data".to_string()))?;
    let qr_content = data
        .get("codeContent")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::ConfigParse("阿里云盘二维码缺少 codeContent".to_string()))?
        .to_string();
    let ck = data
        .get("ck")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::ConfigParse("阿里云盘二维码缺少 ck".to_string()))?
        .to_string();
    let t = match data.get("t") {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
        _ => {
            return Err(AppError::ConfigParse(
                "阿里云盘二维码缺少时间戳 t".to_string(),
            ))
        }
    };

    Ok(CloudQrSession {
        provider: CloudQrProvider::Ali,
        qr_content,
        token: ck,
        aux_a: t,
        aux_b: String::new(),
        created_at_ms: now_millis_u64(),
    })
}

fn decode_ali_biz_ext(biz_b64: &str) -> Result<String, AppError> {
    let compact: String = biz_b64
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    if compact.is_empty() {
        return Err(AppError::ConfigParse("阿里云盘 bizExt 为空".to_string()));
    }
    // Accept standard Base64 (padded or unpadded) and URL-safe Base64, strictly rejecting invalid symbols.
    let raw = base64::engine::general_purpose::STANDARD
        .decode(&compact)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(&compact))
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(&compact))
        .or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(&compact))
        .map_err(|_| {
            AppError::ConfigParse("解码阿里云盘 bizExt 失败（非法 Base64）".to_string())
        })?;

    if let Ok(utf8) = String::from_utf8(raw.clone()) {
        return Ok(utf8);
    }
    let (decoded, had_errors) = encoding_rs::GBK.decode_without_bom_handling(&raw);
    if had_errors {
        return Err(AppError::ConfigParse(
            "解码阿里云盘 bizExt 失败（字符集无法识别）".to_string(),
        ));
    }
    Ok(decoded.into_owned())
}

pub(crate) fn parse_ali_poll_response(json_str: &str) -> Result<CloudQrPollResult, AppError> {
    let v: Value = serde_json::from_str(json_str)
        .map_err(|_| AppError::ConfigParse("解析阿里云盘扫码状态失败".to_string()))?;
    if v.pointer("/content/success").and_then(Value::as_bool) == Some(false) {
        return Err(AppError::ConfigParse(
            "阿里云盘扫码状态查询返回失败".to_string(),
        ));
    }
    let data = v
        .pointer("/content/data")
        .ok_or_else(|| AppError::ConfigParse("阿里云盘状态响应缺少 content.data".to_string()))?;
    let status = data
        .get("qrCodeStatus")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::ConfigParse("阿里云盘状态响应缺少 qrCodeStatus".to_string()))?;
    match status {
        "NEW" => Ok(CloudQrPollResult::Waiting),
        "SCANED" => Ok(CloudQrPollResult::Scanned),
        "EXPIRED" => Ok(CloudQrPollResult::Expired),
        "CANCELED" => Ok(CloudQrPollResult::Cancelled),
        "CONFIRMED" => {
            let biz_b64 = data
                .get("bizExt")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AppError::ConfigParse("阿里云盘已确认但缺少 bizExt".to_string()))?;
            let decoded = decode_ali_biz_ext(biz_b64)?;
            let biz: Value = serde_json::from_str(&decoded)
                .map_err(|_| AppError::ConfigParse("解析阿里云盘 bizExt JSON 失败".to_string()))?;
            let nested_rt = biz
                .pointer("/pds_login_result/refreshToken")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let root_rt = biz
                .get("refreshToken")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let refresh_token = nested_rt
                .or(root_rt)
                .ok_or_else(|| {
                    AppError::ConfigParse("阿里云盘 bizExt 中未找到有效 refreshToken".to_string())
                })?
                .to_string();
            let account_hint = biz
                .pointer("/pds_login_result/nickName")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    biz.pointer("/pds_login_result/userName")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                })
                .map(ToOwned::to_owned);
            Ok(CloudQrPollResult::Confirmed {
                credential: refresh_token,
                account_hint,
            })
        }
        other => Err(AppError::ConfigParse(format!(
            "阿里云盘扫码返回未知状态（{other}）"
        ))),
    }
}

pub(crate) fn parse_115_token_response(json_str: &str) -> Result<CloudQrSession, AppError> {
    let v: Value = serde_json::from_str(json_str)
        .map_err(|_| AppError::ConfigParse("解析 115 二维码响应失败".to_string()))?;
    if json_truthy_state(v.get("state")) == Some(false) {
        return Err(AppError::ConfigParse("115 二维码申请失败".to_string()));
    }
    let data = v
        .get("data")
        .ok_or_else(|| AppError::ConfigParse("115 二维码响应缺少 data".to_string()))?;
    let uid = data
        .get("uid")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::ConfigParse("115 二维码缺少 uid".to_string()))?
        .to_string();
    let time_val = match data.get("time") {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
        _ => return Err(AppError::ConfigParse("115 二维码缺少 time".to_string())),
    };
    let sign = data
        .get("sign")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::ConfigParse("115 二维码缺少 sign".to_string()))?
        .to_string();
    let qr_content = data
        .get("qrcode")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("https://115.com/scan/dg-{uid}"));

    Ok(CloudQrSession {
        provider: CloudQrProvider::Pan115,
        qr_content,
        token: uid,
        aux_a: time_val,
        aux_b: sign,
        created_at_ms: now_millis_u64(),
    })
}

fn parse_115_status_response(json_str: &str) -> Result<Pan115PollState, AppError> {
    if json_str.trim().is_empty() {
        return Err(AppError::ConfigParse("115 扫码状态返回空响应".to_string()));
    }
    let v: Value = serde_json::from_str(json_str)
        .map_err(|_| AppError::ConfigParse("解析 115 扫码状态失败".to_string()))?;
    let code = v.get("code").and_then(json_as_i64);
    if code == Some(40199002) {
        return Ok(Pan115PollState::Expired);
    }
    if json_truthy_state(v.get("state")) == Some(false) {
        return Err(AppError::ConfigParse(format!(
            "115 扫码状态查询失败（错误码 {}）",
            code.unwrap_or(-1)
        )));
    }
    // Note: 115 long-poll sometimes returns `{"state":1,"code":0,"data":{}}` with no `status`
    // only on heartbeat timeout; require explicit `data` object and distinguish missing status vs explicit error.
    let Some(status) = v.pointer("/data/status").and_then(json_as_i64) else {
        if json_truthy_state(v.get("state")) == Some(true)
            && v.get("data").is_some_and(Value::is_object)
            && v.get("data")
                .and_then(Value::as_object)
                .is_some_and(|m| m.is_empty())
            && code.unwrap_or(0) == 0
        {
            return Ok(Pan115PollState::Waiting);
        }
        return Err(AppError::ConfigParse(
            "115 扫码状态响应缺少有效 status".to_string(),
        ));
    };
    match status {
        0 => Ok(Pan115PollState::Waiting),
        1 => Ok(Pan115PollState::Scanned),
        2 => Ok(Pan115PollState::Confirmed),
        -2 => Ok(Pan115PollState::Cancelled),
        -1 => Ok(Pan115PollState::Expired),
        other => Err(AppError::ConfigParse(format!(
            "115 扫码返回未知状态（{other}）"
        ))),
    }
}

pub(crate) fn parse_115_login_cookie_jar(
    json_str: &str,
    initial_jar: &BTreeMap<String, String>,
) -> Result<(String, Option<String>), AppError> {
    let mut jar = initial_jar.clone();
    let v: Value = serde_json::from_str(json_str)
        .map_err(|_| AppError::ConfigParse("解析 115 登录结果失败".to_string()))?;
    if json_truthy_state(v.get("state")) != Some(true) {
        let code = v.get("code").and_then(json_as_i64).unwrap_or(-1);
        return Err(AppError::ConfigParse(format!(
            "115 登录态兑换失败（错误码 {code}）"
        )));
    }
    if let Some(obj) = v.pointer("/data/cookie").and_then(Value::as_object) {
        for (k, val) in obj {
            let s = match val {
                Value::String(s) => s.trim().to_string(),
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            };
            if !k.trim().is_empty() && !s.is_empty() {
                jar.insert(k.trim().to_string(), s);
            }
        }
    }
    let has_required = ["UID", "CID", "SEID"]
        .iter()
        .all(|k| jar.get(*k).is_some_and(|val| !val.trim().is_empty()));
    if !has_required {
        return Err(AppError::ConfigParse(
            "115 扫码已确认但缺少必要登录凭证（UID/CID/SEID），已保留原有配置".to_string(),
        ));
    }
    let cookie = format_cookie_header(&jar);
    let account_hint = v
        .pointer("/data/user_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    Ok((cookie, account_hint))
}

#[cfg(test)]
pub(crate) fn parse_115_login_cookie_response(
    json_str: &str,
    set_cookie_headers: &[String],
) -> Result<(String, Option<String>), AppError> {
    let mut jar = BTreeMap::new();
    merge_set_cookies(&mut jar, set_cookie_headers);
    parse_115_login_cookie_jar(json_str, &jar)
}

pub(crate) fn parse_bili_generate_response(json_str: &str) -> Result<CloudQrSession, AppError> {
    let v: Value = serde_json::from_str(json_str)
        .map_err(|_| AppError::ConfigParse("解析 B 站二维码响应失败".to_string()))?;
    let code = v.get("code").and_then(json_as_i64).unwrap_or(-1);
    if code != 0 {
        return Err(AppError::ConfigParse(format!(
            "B 站二维码申请失败（错误码 {code}）"
        )));
    }
    let qr_content = v
        .pointer("/data/url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::ConfigParse("B 站二维码缺少 url".to_string()))?
        .to_string();
    let key = v
        .pointer("/data/qrcode_key")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::ConfigParse("B 站二维码缺少 qrcode_key".to_string()))?
        .to_string();
    Ok(CloudQrSession {
        provider: CloudQrProvider::Bili,
        qr_content,
        token: key,
        aux_a: String::new(),
        aux_b: String::new(),
        created_at_ms: now_millis_u64(),
    })
}

pub(crate) fn parse_bili_poll_jar(
    json_str: &str,
    initial_jar: &BTreeMap<String, String>,
) -> Result<CloudQrPollResult, AppError> {
    let v: Value = serde_json::from_str(json_str)
        .map_err(|_| AppError::ConfigParse("解析 B 站扫码状态失败".to_string()))?;
    let top_code = v.get("code").and_then(json_as_i64).unwrap_or(-1);
    if top_code != 0 {
        return Err(AppError::ConfigParse(format!(
            "B 站扫码状态接口异常（错误码 {top_code}）"
        )));
    }
    let code = v.pointer("/data/code").and_then(json_as_i64).unwrap_or(-1);
    match code {
        86101 => Ok(CloudQrPollResult::Waiting),
        86090 => Ok(CloudQrPollResult::Scanned),
        86038 => Ok(CloudQrPollResult::Expired),
        0 => {
            let mut jar = initial_jar.clone();
            // Bilibili also embeds SESSDATA / bili_jct / DedeUserID in `data.url` query parameters.
            if let Some(raw_url) = v.pointer("/data/url").and_then(Value::as_str) {
                if let Ok(parsed) = Url::parse(raw_url) {
                    for (k, val) in parsed.query_pairs() {
                        if matches!(
                            k.as_ref(),
                            "SESSDATA" | "bili_jct" | "DedeUserID" | "DedeUserID__ckMd5" | "sid"
                        ) && !val.trim().is_empty()
                        {
                            jar.entry(k.into_owned())
                                .or_insert_with(|| val.into_owned());
                        }
                    }
                }
            }
            if !jar.get("SESSDATA").is_some_and(|s| !s.trim().is_empty()) {
                return Err(AppError::ConfigParse(
                    "B 站扫码已确认但缺少 SESSDATA 凭证，已保留原有配置".to_string(),
                ));
            }
            let cookie = format_cookie_header(&jar);
            let account_hint = jar.get("DedeUserID").map(|uid| format!("UID {uid}"));
            Ok(CloudQrPollResult::Confirmed {
                credential: cookie,
                account_hint,
            })
        }
        other => Err(AppError::ConfigParse(format!(
            "B 站扫码状态异常（错误码 {other}）"
        ))),
    }
}

#[cfg(test)]
pub(crate) fn parse_bili_poll_response(
    json_str: &str,
    set_cookie_headers: &[String],
) -> Result<CloudQrPollResult, AppError> {
    let mut jar = BTreeMap::new();
    merge_set_cookies(&mut jar, set_cookie_headers);
    parse_bili_poll_jar(json_str, &jar)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quark_and_uc_tokens_and_poll_states() {
        let q_json =
            r#"{"status":2000000,"message":"ok","data":{"members":{"token":"sta_quark_123"}}}"#;
        let q = parse_quark_uc_token_response(CloudQrProvider::Quark, "req-1", q_json).unwrap();
        assert!(q.qr_content.starts_with("https://su.quark.cn/4_eMHBJ?"));
        assert!(q.qr_content.contains("token=sta_quark_123"));
        assert!(q.qr_content.contains("client_id=532"));

        let u_json =
            r#"{"status":"2000000","message":"ok","data":{"members":{"token":"sta_uc_456"}}}"#;
        let u = parse_quark_uc_token_response(CloudQrProvider::Uc, "req-2", u_json).unwrap();
        assert!(u.qr_content.starts_with("https://su.uc.cn/1_n0ZCv?"));
        assert!(u.qr_content.contains("token=sta_uc_456"));
        assert!(u.qr_content.contains("client_id=381"));

        assert_eq!(
            parse_quark_uc_poll_response(
                r#"{"status":50004001,"message":"Query result is empty"}"#
            )
            .unwrap(),
            QuarkPollState::Waiting
        );
        assert_eq!(
            parse_quark_uc_poll_response(r#"{"status":50004002,"message":"expired"}"#).unwrap(),
            QuarkPollState::Expired
        );
        assert_eq!(
            parse_quark_uc_poll_response(
                r#"{"status":2000000,"data":{"members":{"service_ticket":"ST-OK-999"}}}"#
            )
            .unwrap(),
            QuarkPollState::Confirmed("ST-OK-999".to_string())
        );
    }

    #[test]
    fn validates_quark_uc_required_cookies_and_rejects_partial() {
        let mut jar = BTreeMap::new();
        jar.insert("sid".to_string(), "only_sid".to_string());
        assert!(validate_quark_uc_jar(&jar, true, true).is_err());

        jar.insert("__pus".to_string(), "pus_ok".to_string());
        // Missing __puus AND followup failed -> reject so old valid credential is not overwritten
        assert!(validate_quark_uc_jar(&jar, false, false).is_err());
        // With __puus present -> accept
        jar.insert("__puus".to_string(), "puus_ok".to_string());
        let cookie = validate_quark_uc_jar(&jar, true, false).unwrap();
        assert!(cookie.contains("__pus=pus_ok"));
        assert!(cookie.contains("__puus=puus_ok"));
    }

    #[test]
    fn parses_aliyun_generate_confirmed_gbk_fallback_and_rejects_bad_payloads() {
        let gen = r#"{"content":{"data":{"t":1798105576218,"codeContent":"https://passport.aliyundrive.com/qrcodeCheck.htm?lgToken=abc","ck":"ck_xyz"},"status":0,"success":true}}"#;
        let sess = parse_ali_generate_response(gen).unwrap();
        assert_eq!(sess.token, "ck_xyz");
        assert_eq!(sess.aux_a, "1798105576218");
        assert!(sess.qr_content.contains("lgToken=abc"));

        // Nested empty refreshToken should fall back to root refreshToken
        let biz_fallback = base64::engine::general_purpose::STANDARD.encode(
            r#"{"pds_login_result":{"refreshToken":"  ","nickName":"回退用户"},"refreshToken":"rt_root_fallback"}"#,
        );
        let poll_fb = format!(
            r#"{{"content":{{"data":{{"qrCodeStatus":"CONFIRMED","bizExt":"{biz_fallback}"}}}}}}"#
        );
        assert_eq!(
            parse_ali_poll_response(&poll_fb).unwrap(),
            CloudQrPollResult::Confirmed {
                credential: "rt_root_fallback".to_string(),
                account_hint: Some("回退用户".to_string()),
            }
        );

        // GBK-encoded Chinese nickname in bizExt
        let gbk_json = r#"{"pds_login_result":{"refreshToken":"rt_gbk_ok","nickName":"蜻蜓用户"}}"#;
        let (gbk_bytes, _, _) = encoding_rs::GBK.encode(gbk_json);
        let biz_gbk = base64::engine::general_purpose::STANDARD_NO_PAD.encode(gbk_bytes.as_ref());
        let poll_gbk = format!(
            r#"{{"content":{{"data":{{"qrCodeStatus":"CONFIRMED","bizExt":"{biz_gbk}"}}}}}}"#
        );
        assert_eq!(
            parse_ali_poll_response(&poll_gbk).unwrap(),
            CloudQrPollResult::Confirmed {
                credential: "rt_gbk_ok".to_string(),
                account_hint: Some("蜻蜓用户".to_string()),
            }
        );

        // Missing qrCodeStatus must error, not silently wait
        assert!(parse_ali_poll_response(r#"{"content":{"data":{}}}"#).is_err());
        // Invalid Base64 must error
        assert!(parse_ali_poll_response(
            r#"{"content":{"data":{"qrCodeStatus":"CONFIRMED","bizExt":"!!!not_base64!!!"}}}"#
        )
        .is_err());
    }

    #[test]
    fn parses_115_and_bilibili_qr_flows_and_rejects_invalid_credentials() {
        let c115 = r#"{"state":1,"code":0,"data":{"uid":"uid_115","time":1700000000,"sign":"sig_115","qrcode":"https://115.com/scan/dg-uid_115"}}"#;
        let s115 = parse_115_token_response(c115).unwrap();
        assert_eq!(s115.qr_content, "https://115.com/scan/dg-uid_115");
        assert_eq!(
            parse_115_status_response(r#"{"state":1,"data":{"status":1}}"#).unwrap(),
            Pan115PollState::Scanned
        );
        // Empty body, error state, unknown status, or missing status with error must NOT silently wait
        assert!(parse_115_status_response("").is_err());
        assert!(parse_115_status_response(r#"{"state":0,"code":99}"#).is_err());
        assert!(parse_115_status_response(r#"{"state":1,"data":{"status":99}}"#).is_err());
        // 115 login state=0 or missing SEID must be rejected
        assert!(parse_115_login_cookie_response(
            r#"{"state":0,"data":{"cookie":{"UID":"1","CID":"2","SEID":"3"}}}"#,
            &[],
        )
        .is_err());
        assert!(parse_115_login_cookie_response(
            r#"{"state":1,"data":{"cookie":{"UID":"1","CID":"2"}}}"#,
            &[],
        )
        .is_err());

        let (cookie_115, nick) = parse_115_login_cookie_response(
            r#"{"state":1,"data":{"user_name":"test115","cookie":{"UID":"1_A","CID":"2_B","SEID":"3_C"}}}"#,
            &[],
        )
        .unwrap();
        assert!(cookie_115.contains("UID=1_A"));
        assert!(cookie_115.contains("CID=2_B"));
        assert!(cookie_115.contains("SEID=3_C"));
        assert_eq!(nick.as_deref(), Some("test115"));

        // Bilibili top-level non-zero code must fail
        assert!(parse_bili_poll_response(r#"{"code":-400,"data":{"code":0}}"#, &[]).is_err());
        // Bilibili confirmed without SESSDATA (only DedeUserID) must fail
        assert!(parse_bili_poll_response(
            r#"{"code":0,"data":{"code":0,"url":"https://passport.biligame.com/x?DedeUserID=42"}}"#,
            &[],
        )
        .is_err());

        let b_poll = r#"{"code":0,"data":{"code":0,"url":"https://passport.biligame.com/x/passport-login/web/crossDomain?DedeUserID=42&SESSDATA=sdata123&bili_jct=csrf456"}}"#;
        let b_res = parse_bili_poll_response(
            b_poll,
            &["SESSDATA=hdr_sdata; Path=/; HttpOnly".to_string()],
        )
        .unwrap();
        match b_res {
            CloudQrPollResult::Confirmed {
                credential,
                account_hint,
            } => {
                assert!(credential.contains("SESSDATA=hdr_sdata"));
                assert!(credential.contains("bili_jct=csrf456"));
                assert!(credential.contains("DedeUserID=42"));
                assert_eq!(account_hint.as_deref(), Some("UID 42"));
            }
            other => panic!("expected Confirmed, got {other:?}"),
        }
    }

    #[test]
    fn merges_deletes_and_checks_allowed_redirect_hosts() {
        let mut jar = BTreeMap::new();
        merge_set_cookies(
            &mut jar,
            &[
                "__pus=old_val; Path=/; HttpOnly".to_string(),
                "__kp=kp_val; Path=/".to_string(),
                "__pus=new_val; Path=/".to_string(),
                "__kp=expired_now; Max-Age=0; Path=/".to_string(),
                "deleted_key=deleted; Max-Age=0".to_string(),
            ],
        );
        // `__kp` MUST be removed when Max-Age=0 arrives
        let hdr = format_cookie_header(&jar);
        assert_eq!(hdr, "__pus=new_val");

        assert!(is_allowed_provider_url(
            CloudQrProvider::Quark,
            &Url::parse("https://drive-pc.quark.cn/1/clouddrive/config").unwrap()
        ));
        assert!(!is_allowed_provider_url(
            CloudQrProvider::Quark,
            &Url::parse("http://pan.quark.cn/account/info").unwrap()
        ));
        assert!(!is_allowed_provider_url(
            CloudQrProvider::Quark,
            &Url::parse("https://evil-quark.cn/steal").unwrap()
        ));
        assert!(!is_allowed_provider_url(
            CloudQrProvider::Bili,
            &Url::parse("https://evil.example.com/crossDomain").unwrap()
        ));
    }
}
