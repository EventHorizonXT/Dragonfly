//! Lightweight zero-dependency LAN HTTP Push server (`http://<lan_ip>:9978`) modeled after
//! FongMi TV's Connect / Push workflow: scan the QR code with a phone to push a TVBox
//! subscription URL, search keyword, or live IPTV playlist URL directly to the device.
//!
//! Hardened against multi-packet POST truncation (reads full `Content-Length` with timeout),
//! VPN/fake-IP interface leakage (`198.18.*` / `100.64.*`), and provides an explicit shutdown
//! handle so "停止并返回" cleanly closes port 9978.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::{oneshot, watch};

const MAX_LAN_BODY_BYTES: usize = 64 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(5);
const ACK_TIMEOUT: Duration = Duration::from_secs(3);

/// Commands pushed from a phone/computer browser on the same LAN to the running app.
#[derive(Debug, Clone)]
pub enum LanPushCommand {
    ImportRepo(String),
    Search(String),
    LoadLive(String),
}

const PUSH_PENDING: u8 = 0;
const PUSH_ACCEPTED: u8 = 1;
const PUSH_REJECTED: u8 = 2;
const PUSH_EXPIRED: u8 = 3;

/// R4-HIG-10 + R5-HIG-09 + R6-HIG-07: Command envelope with a strict 4-state atomic outcome
/// (`PENDING`, `ACCEPTED`, `REJECTED`, `EXPIRED`) guaranteeing an exact 1-to-1 bijection:
/// HTTP returns 200 OK IF AND ONLY IF the device atomically won `ACCEPTED` and executes `command`.
pub struct IncomingLanPush {
    pub command: LanPushCommand,
    pub ack_tx: Option<oneshot::Sender<bool>>,
    pub outcome: Arc<AtomicU8>,
    pub expires_at: tokio::time::Instant,
    pub one_shot_claimed: Arc<AtomicBool>,
    pub is_one_shot: bool,
}

impl IncomingLanPush {
    /// Atomically accepts this push ONLY if still `PENDING`, unexpired, and its HTTP waiter is alive.
    /// Once `PENDING -> ACCEPTED` succeeds, the device unconditionally executes `command` so HTTP
    /// can NEVER report 200 without execution or reject after execution!
    pub fn try_accept(mut self) -> Option<LanPushCommand> {
        let closed = self.ack_tx.as_ref().is_none_or(|tx| tx.is_closed());
        if closed || tokio::time::Instant::now() > self.expires_at {
            if self
                .outcome
                .compare_exchange(
                    PUSH_PENDING,
                    PUSH_EXPIRED,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_ok()
                && self.is_one_shot
            {
                self.one_shot_claimed.store(false, Ordering::Release);
            }
            return None;
        }
        if self
            .outcome
            .compare_exchange(
                PUSH_PENDING,
                PUSH_ACCEPTED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_err()
        {
            return None;
        }
        if let Some(tx) = self.ack_tx.take() {
            let _ = tx.send(true);
        }
        Some(self.command.clone())
    }

    /// Explicitly rejects this push when the owning server generation has stopped or been replaced.
    pub fn reject(mut self) {
        if self
            .outcome
            .compare_exchange(
                PUSH_PENDING,
                PUSH_REJECTED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
        {
            if self.is_one_shot {
                self.one_shot_claimed.store(false, Ordering::Release);
            }
            if let Some(tx) = self.ack_tx.take() {
                let _ = tx.send(false);
            }
        }
    }
}

impl Drop for IncomingLanPush {
    fn drop(&mut self) {
        if self
            .outcome
            .compare_exchange(
                PUSH_PENDING,
                PUSH_REJECTED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
        {
            if self.is_one_shot {
                self.one_shot_claimed.store(false, Ordering::Release);
            }
            if let Some(tx) = self.ack_tx.take() {
                let _ = tx.send(false);
            }
        }
    }
}

/// Active LAN push server handle allowing clean shutdown and port release.
pub struct LanPushHandle {
    pub url: String,
    shutdown_tx: watch::Sender<bool>,
}

impl LanPushHandle {
    /// Signals the accept loop to stop and release its bound TCP port.
    pub fn stop(&self) {
        let _ = self.shutdown_tx.send(true);
    }
}

fn is_usable_lan_ipv4(ip: Ipv4Addr) -> bool {
    if ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() || ip.is_multicast() {
        return false;
    }
    let o = ip.octets();
    // Skip Clash/Surge fake-IP benchmark range (198.18.0.0/15) & Tailscale/CGNAT (100.64.0.0/10)
    if o[0] == 198 && (o[1] == 18 || o[1] == 19) {
        return false;
    }
    if o[0] == 100 && (64..=127).contains(&o[1]) {
        return false;
    }
    true
}

/// Detects a real private RFC1918 LAN IPv4 address (avoiding VPN TUN/fake-IP interfaces).
pub fn detect_lan_ip() -> String {
    // Probe private LAN gateways first so offline LANs and split-tunnel VPNs resolve cleanly.
    for target in [
        "192.168.1.1:80",
        "10.0.0.1:80",
        "172.16.0.1:80",
        "1.1.1.1:80",
    ] {
        if let Ok(sock) = UdpSocket::bind("0.0.0.0:0")
            && sock.connect(target).is_ok()
            && let Ok(local) = sock.local_addr()
            && let IpAddr::V4(v4) = local.ip()
            && is_usable_lan_ipv4(v4)
        {
            return v4.to_string();
        }
    }
    "127.0.0.1".to_string()
}

/// Starts the LAN push HTTP server on port `9978` (falling back through `9979..=9988` or `:0`).
/// HIG-52: When `allow_loopback` is false, refuses to bind/cache a useless `127.0.0.1` server so
/// subsequent retries cleanly re-probe real LAN interfaces after network reconnection.
/// R4-HIG-10: Shares `keep_background` + a per-instance atomic `one_shot_claimed` flag across all
/// connections so concurrent submissions during default one-shot mode never both claim HTTP 200.
pub async fn start_lan_push_server(
    tx: UnboundedSender<IncomingLanPush>,
    keep_background: Arc<AtomicBool>,
    allow_loopback: bool,
) -> Result<LanPushHandle, String> {
    start_lan_push_server_with_timeout(tx, keep_background, allow_loopback, ACK_TIMEOUT).await
}

pub async fn start_lan_push_server_with_timeout(
    tx: UnboundedSender<IncomingLanPush>,
    keep_background: Arc<AtomicBool>,
    allow_loopback: bool,
    ack_timeout: Duration,
) -> Result<LanPushHandle, String> {
    let ip = detect_lan_ip();
    if !allow_loopback && (ip == "127.0.0.1" || ip == "localhost") {
        return Err("loopback_only".to_string());
    }
    let mut listener = None;
    for port in 9978..=9988 {
        if let Ok(l) = TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], port))).await {
            listener = Some(l);
            break;
        }
    }
    let listener = match listener {
        Some(l) => l,
        None => TcpListener::bind("0.0.0.0:0")
            .await
            .map_err(|e| e.to_string())?,
    };
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let url = format!("http://{ip}:{port}");
    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let one_shot_claimed = Arc::new(AtomicBool::new(false));

    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else {
                        break;
                    };
                    let tx_conn = tx.clone();
                    let keep_bg = Arc::clone(&keep_background);
                    let claimed = Arc::clone(&one_shot_claimed);
                    tokio::spawn(async move {
                        handle_lan_connection(stream, tx_conn, keep_bg, claimed, ack_timeout).await;
                    });
                }
            }
        }
    });

    Ok(LanPushHandle { url, shutdown_tx })
}

async fn handle_lan_connection(
    mut stream: tokio::net::TcpStream,
    tx_conn: UnboundedSender<IncomingLanPush>,
    keep_background: Arc<AtomicBool>,
    one_shot_claimed: Arc<AtomicBool>,
    ack_timeout: Duration,
) {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 2048];
    let mut header_end: Option<usize> = None;

    // 1. Read HTTP request headers with timeout
    while header_end.is_none() {
        let Ok(Ok(n)) = tokio::time::timeout(READ_TIMEOUT, stream.read(&mut tmp)).await else {
            return;
        };
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = find_header_end(&buf) {
            header_end = Some(pos);
            break;
        }
        if buf.len() > 16 * 1024 {
            let _ = write_http(
                &mut stream,
                "431 Request Header Fields Too Large",
                "text/plain",
                "headers too large",
            )
            .await;
            return;
        }
    }

    let hdr_end = header_end.unwrap_or(buf.len());
    let header_text = String::from_utf8_lossy(&buf[..hdr_end]).into_owned();
    let mut lines = header_text.lines();
    let first_line = lines.next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let target = parts.next().unwrap_or("/");

    let mut content_length: usize = 0;
    for line in lines {
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            content_length = v.trim().parse::<usize>().unwrap_or(0);
        }
    }
    if content_length > MAX_LAN_BODY_BYTES {
        let _ = write_http(
            &mut stream,
            "413 Payload Too Large",
            "text/plain; charset=utf-8",
            "推送内容过大",
        )
        .await;
        return;
    }

    // 2. Loop until full Content-Length body has arrived across TCP packets
    let body_start = (hdr_end + 4).min(buf.len());
    while buf.len().saturating_sub(body_start) < content_length {
        let Ok(Ok(n)) = tokio::time::timeout(READ_TIMEOUT, stream.read(&mut tmp)).await else {
            break;
        };
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.len().saturating_sub(body_start) > MAX_LAN_BODY_BYTES {
            break;
        }
    }

    let body_slice_end = (body_start + content_length).min(buf.len());
    let raw_body = String::from_utf8_lossy(&buf[body_start..body_slice_end]).into_owned();
    let (path, query_str) = target.split_once('?').unwrap_or((target, ""));

    let mut params = parse_form_pairs(query_str);
    if method == "POST" {
        for (k, v) in parse_form_pairs(&raw_body) {
            params.insert(k, v);
        }
    }

    let (status, content_type, body) = if method == "POST" && path == "/push" {
        let kind = params.get("type").map(String::as_str).unwrap_or("repo");
        let value = params
            .get("value")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        dispatch_push(
            &tx_conn,
            kind,
            value,
            &keep_background,
            &one_shot_claimed,
            ack_timeout,
        )
        .await
    } else if path == "/action" {
        let do_act = params.get("do").map(String::as_str).unwrap_or("");
        match do_act {
            "config" | "api" => {
                let url = params
                    .get("url")
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                dispatch_push(
                    &tx_conn,
                    "repo",
                    url,
                    &keep_background,
                    &one_shot_claimed,
                    ack_timeout,
                )
                .await
            }
            "search" => {
                let kw = params
                    .get("word")
                    .or_else(|| params.get("keyword"))
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                dispatch_push(
                    &tx_conn,
                    "search",
                    kw,
                    &keep_background,
                    &one_shot_claimed,
                    ack_timeout,
                )
                .await
            }
            "live" => {
                let url = params
                    .get("url")
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                dispatch_push(
                    &tx_conn,
                    "live",
                    url,
                    &keep_background,
                    &one_shot_claimed,
                    ack_timeout,
                )
                .await
            }
            _ => ("200 OK", "text/plain; charset=utf-8", "ok".to_string()),
        }
    } else {
        (
            "200 OK",
            "text/html; charset=utf-8",
            MOBILE_PUSH_HTML.to_string(),
        )
    };

    let _ = write_http(&mut stream, status, content_type, &body).await;
}

async fn dispatch_push(
    tx_conn: &UnboundedSender<IncomingLanPush>,
    kind: &str,
    value: String,
    keep_background: &AtomicBool,
    one_shot_claimed: &Arc<AtomicBool>,
    ack_timeout: Duration,
) -> (&'static str, &'static str, String) {
    if value.is_empty() {
        return (
            "400 Bad Request",
            "text/plain; charset=utf-8",
            "推送内容不能为空".to_string(),
        );
    }
    let is_one_shot = !keep_background.load(Ordering::Acquire);
    if is_one_shot
        && one_shot_claimed
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
    {
        return (
            "409 Conflict",
            "text/plain; charset=utf-8",
            "本次单次推送已被其他请求使用并自动关闭，请在设备端重新打开扫码推送后重试".to_string(),
        );
    }
    let cmd = match kind {
        "search" => LanPushCommand::Search(value.clone()),
        "live" => LanPushCommand::LoadLive(value.clone()),
        _ => LanPushCommand::ImportRepo(value.clone()),
    };
    let (ack_tx, ack_rx) = oneshot::channel();
    let outcome = Arc::new(AtomicU8::new(PUSH_PENDING));
    let expires_at = tokio::time::Instant::now() + ack_timeout;
    // HIG-62 + R4-HIG-10 + R5-HIG-09 + R6-HIG-07: Strict 4-state atomic settlement ensuring HTTP
    // returns 200 OK IF AND ONLY IF device transitioned PENDING -> ACCEPTED and will execute!
    if tx_conn
        .send(IncomingLanPush {
            command: cmd,
            ack_tx: Some(ack_tx),
            outcome: Arc::clone(&outcome),
            expires_at,
            one_shot_claimed: Arc::clone(one_shot_claimed),
            is_one_shot,
        })
        .is_err()
    {
        if is_one_shot {
            one_shot_claimed.store(false, Ordering::Release);
        }
        return (
            "503 Service Unavailable",
            "text/plain; charset=utf-8",
            "推送服务已停止或通道已关闭，请在设备端重新打开扫码推送页面后重试".to_string(),
        );
    }
    match tokio::time::timeout(ack_timeout, ack_rx).await {
        Ok(Ok(true)) if outcome.load(Ordering::Acquire) == PUSH_ACCEPTED => (
            "200 OK",
            "text/plain; charset=utf-8",
            format!("已提交至 Dragonfly（设备端已确认接收，正在应用）：{value}"),
        ),
        Ok(_) => {
            if is_one_shot {
                one_shot_claimed.store(false, Ordering::Release);
            }
            (
                "409 Conflict",
                "text/plain; charset=utf-8",
                "设备端已结束本次推送会话或已接收其他请求，请在设备端重新打开扫码推送后重试"
                    .to_string(),
            )
        }
        Err(_) => {
            // R5-HIG-09 + R6-HIG-07: Distinguish EXPIRED vs REJECTED vs ACCEPTED atomically!
            match outcome.compare_exchange(
                PUSH_PENDING,
                PUSH_EXPIRED,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    if is_one_shot {
                        one_shot_claimed.store(false, Ordering::Release);
                    }
                    (
                        "504 Gateway Timeout",
                        "text/plain; charset=utf-8",
                        "设备端响应超时，本次推送未生效，请重试".to_string(),
                    )
                }
                Err(PUSH_ACCEPTED) => (
                    "200 OK",
                    "text/plain; charset=utf-8",
                    format!("已提交至 Dragonfly（设备端已确认接收，正在应用）：{value}"),
                ),
                Err(PUSH_REJECTED) => {
                    if is_one_shot {
                        one_shot_claimed.store(false, Ordering::Release);
                    }
                    (
                        "409 Conflict",
                        "text/plain; charset=utf-8",
                        "设备端已结束本次推送会话，本次推送未生效，请重新扫码重试".to_string(),
                    )
                }
                Err(_) => {
                    if is_one_shot {
                        one_shot_claimed.store(false, Ordering::Release);
                    }
                    (
                        "504 Gateway Timeout",
                        "text/plain; charset=utf-8",
                        "设备端响应超时，本次推送未生效，请重试".to_string(),
                    )
                }
            }
        }
    }
}

async fn write_http(
    stream: &mut tokio::net::TcpStream,
    status: &str,
    content_type: &str,
    body: &str,
) -> std::io::Result<()> {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(resp.as_bytes()).await
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn parse_form_pairs(input: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in input.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(percent_decode(k), percent_decode(v));
        }
    }
    map
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((h << 4) | l);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

const MOBILE_PUSH_HTML: &str = r#"<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Dragonfly · 手机扫码推送</title>
<style>
*{box-sizing:border-box}
body{margin:0;padding:24px 18px;background:#080a0f;color:#f4f5f7;font-family:-apple-system,BlinkMacSystemFont,"PingFang SC",sans-serif}
.card{max-width:480px;margin:0 auto;background:#10141e;border:1px solid #262c3b;border-radius:16px;padding:20px}
h1{margin:0 0 6px;font-size:20px}
p{margin:0 0 18px;color:#9ca3af;font-size:13px}
.tabs{display:grid;grid-template-columns:repeat(3,1fr);gap:8px;margin-bottom:14px}
.tab{padding:10px 6px;border-radius:10px;border:1px solid #2a3142;background:#121620;color:#cbd5e1;font-size:13px;cursor:pointer}
.tab.active{background:#38d9c0;color:#06111e;border-color:#38d9c0;font-weight:700}
textarea{width:100%;min-height:92px;padding:12px;border-radius:12px;border:1px solid #2a3142;background:#0c0f15;color:#fff;font-size:15px;resize:vertical}
button.send{width:100%;margin-top:12px;padding:13px;border-radius:12px;border:none;background:#4a9eff;color:#06111e;font-size:16px;font-weight:700;cursor:pointer}
#msg{margin-top:12px;font-size:13px;color:#7cc0ff;min-height:20px}
</style>
</head>
<body>
<div class="card">
  <h1>Dragonfly 手机推送</h1>
  <p>一键向本机推送订阅接口、搜索词或直播源。</p>
  <div class="tabs">
    <button class="tab active" onclick="pick('repo',this)">订阅配置</button>
    <button class="tab" onclick="pick('search',this)">远程搜片</button>
    <button class="tab" onclick="pick('live',this)">直播源</button>
  </div>
  <textarea id="val" placeholder="粘贴 TVBox / CatVod 配置地址 (https://.../config.json)"></textarea>
  <button class="send" onclick="pushNow()">一键推送</button>
  <div id="msg"></div>
</div>
<script>
let mode='repo';
const hints={
  repo:'粘贴 TVBox / CatVod 配置地址 (https://.../config.json)',
  search:'输入想看的影片名称，立即发起聚合搜索',
  live:'粘贴 M3U 或 TXT 直播源地址，立即进入直播'
};
function pick(m,el){
  mode=m;
  document.querySelectorAll('.tab').forEach(b=>b.classList.remove('active'));
  el.classList.add('active');
  document.getElementById('val').placeholder=hints[m];
}
async function pushNow(){
  const input=document.getElementById('val');
  const msg=document.getElementById('msg');
  const btn=document.querySelector('button.send');
  const v=input.value.trim();
  if(!v){msg.style.color='#f5b841';msg.textContent='请先输入内容';return;}
  btn.disabled=true;
  msg.style.color='#7cc0ff';
  msg.textContent='正在提交推送，请稍候...';
  try{
    const r=await fetch('/push',{method:'POST',headers:{'Content-Type':'application/x-www-form-urlencoded'},body:'type='+encodeURIComponent(mode)+'&value='+encodeURIComponent(v)});
    const text=await r.text();
    if(!r.ok){
      msg.style.color='#f87171';
      msg.textContent='推送失败（HTTP '+r.status+'）：'+text+'。输入内容已保留，可重试。';
    }else{
      msg.style.color='#38d9c0';
      msg.textContent=text;
    }
  }catch(e){
    msg.style.color='#f87171';
    msg.textContent='网络连接失败，请确认与设备在同一局域网后重试（输入内容已保留）。';
  }finally{
    btn.disabled=false;
  }
}
</script>
</body>
</html>"#;

#[cfg(test)]
mod tests {
    use super::*;

    async fn post_push(addr: &str, keyword: &str) -> String {
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let body = format!("type=search&value={keyword}");
        let req = format!(
            "POST /push HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).await.unwrap();
        resp
    }

    #[tokio::test]
    async fn one_shot_mode_accepts_only_one_of_two_concurrent_pushes() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let keep_bg = Arc::new(AtomicBool::new(false));
        let handle = start_lan_push_server(tx, keep_bg, true).await.unwrap();
        let port = handle.url.rsplit(':').next().unwrap().to_string();
        let addr = format!("127.0.0.1:{port}");

        let consumer = tokio::spawn(async move {
            // Simulate device taking 30ms before reading the first push so both HTTP requests race concurrently!
            tokio::time::sleep(Duration::from_millis(30)).await;
            if let Some(incoming) = rx.recv().await {
                assert!(incoming.try_accept().is_some());
            }
            // One-shot receiver exits immediately after applying first command.
        });

        let (r1, r2) = tokio::join!(post_push(&addr, "first"), post_push(&addr, "second"));
        consumer.await.unwrap();
        handle.stop();

        let ok_count = [&r1, &r2]
            .iter()
            .filter(|r| r.starts_with("HTTP/1.1 200 OK"))
            .count();
        let conflict_count = [&r1, &r2]
            .iter()
            .filter(|r| r.starts_with("HTTP/1.1 409 Conflict"))
            .count();
        assert_eq!(ok_count, 1, "r1={r1}\nr2={r2}");
        assert_eq!(conflict_count, 1, "r1={r1}\nr2={r2}");
    }

    #[tokio::test]
    async fn background_mode_accepts_multiple_pushes() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let keep_bg = Arc::new(AtomicBool::new(true));
        let handle = start_lan_push_server(tx, keep_bg, true).await.unwrap();
        let port = handle.url.rsplit(':').next().unwrap().to_string();
        let addr = format!("127.0.0.1:{port}");

        let consumer = tokio::spawn(async move {
            for _ in 0..2 {
                if let Some(incoming) = rx.recv().await {
                    assert!(incoming.try_accept().is_some());
                }
            }
        });

        let (r1, r2) = tokio::join!(post_push(&addr, "one"), post_push(&addr, "two"));
        consumer.await.unwrap();
        handle.stop();

        assert!(r1.starts_with("HTTP/1.1 200 OK"), "r1={r1}");
        assert!(r2.starts_with("HTTP/1.1 200 OK"), "r2={r2}");
    }

    #[tokio::test]
    async fn r5_hig_09_timeout_skips_late_execution_and_releases_one_shot_for_retry() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let keep_bg = Arc::new(AtomicBool::new(false));
        let handle = start_lan_push_server_with_timeout(
            tx,
            keep_bg,
            true,
            Duration::from_millis(60),
        )
        .await
        .unwrap();
        let port = handle.url.rsplit(':').next().unwrap().to_string();
        let addr = format!("127.0.0.1:{port}");

        // 1. Device is busy for 140ms (> 60ms ack_timeout): HTTP returns 504, and late wakeup MUST skip!
        let r1 = post_push(&addr, "stale_first").await;
        assert!(r1.starts_with("HTTP/1.1 504 Gateway Timeout"), "r1={r1}");
        let stale = rx.recv().await.unwrap();
        assert!(
            stale.try_accept().is_none(),
            "Timed-out push must NEVER execute after 504 was returned!"
        );

        // 2. One-shot slot was safely released -> user retry now succeeds with HTTP 200!
        let consumer = tokio::spawn(async move {
            let next = rx.recv().await.unwrap();
            let accepted = next.try_accept();
            matches!(accepted, Some(LanPushCommand::Search(ref k)) if k == "retry_second")
        });
        let r2 = post_push(&addr, "retry_second").await;
        assert!(r2.starts_with("HTTP/1.1 200 OK"), "r2={r2}");
        assert!(consumer.await.unwrap());
        handle.stop();
    }

    #[tokio::test]
    async fn r6_hig_07_reject_racing_timeout_never_reports_200_and_releases_one_shot() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let keep_bg = Arc::new(AtomicBool::new(false));
        let handle = start_lan_push_server_with_timeout(
            tx,
            keep_bg,
            true,
            Duration::from_millis(45),
        )
        .await
        .unwrap();
        let port = handle.url.rsplit(':').next().unwrap().to_string();
        let addr = format!("127.0.0.1:{port}");

        // Reject right at the timeout boundary across repeated iterations -> MUST NEVER return 200!
        for i in 0..5 {
            let consumer = tokio::spawn(async move {
                // Handled externally via rx below
                i
            });
            let _ = consumer.await;
            let addr_c = addr.clone();
            let req_fut = tokio::spawn(async move { post_push(&addr_c, "race_reject").await });
            let incoming = rx.recv().await.unwrap();
            tokio::time::sleep(Duration::from_millis(44)).await;
            incoming.reject();
            let resp = req_fut.await.unwrap();
            assert!(
                !resp.starts_with("HTTP/1.1 200 OK"),
                "R6-HIG-07: rejected push racing timeout MUST NEVER report 200 OK: {resp}"
            );
            assert!(
                resp.starts_with("HTTP/1.1 409") || resp.starts_with("HTTP/1.1 504"),
                "unexpected status: {resp}"
            );
        }

        // After rejection/timeout races, one-shot slot MUST still be released so a clean retry succeeds!
        let consumer = tokio::spawn(async move {
            let next = rx.recv().await.unwrap();
            next.try_accept().is_some()
        });
        let ok_resp = post_push(&addr, "after_reject_ok").await;
        assert!(ok_resp.starts_with("HTTP/1.1 200 OK"), "ok_resp={ok_resp}");
        assert!(consumer.await.unwrap());
        handle.stop();
    }
}
