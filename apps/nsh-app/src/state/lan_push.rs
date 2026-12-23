//! Lightweight zero-dependency LAN HTTP Push server (`http://<lan_ip>:9978`) modeled after
//! FongMi TV's Connect / Push workflow: scan the QR code with a phone to push a TVBox
//! subscription URL, search keyword, or live IPTV playlist URL directly to the device.
//!
//! Hardened against multi-packet POST truncation (reads full `Content-Length` with timeout),
//! VPN/fake-IP interface leakage (`198.18.*` / `100.64.*`), and provides an explicit shutdown
//! handle so "停止并返回" cleanly closes port 9978.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::watch;

const MAX_LAN_BODY_BYTES: usize = 64 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(5);

/// Commands pushed from a phone/computer browser on the same LAN to the running app.
#[derive(Debug, Clone)]
pub enum LanPushCommand {
    ImportRepo(String),
    Search(String),
    LoadLive(String),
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
/// Returns a [`LanPushHandle`] carrying the URL and shutdown signal.
pub async fn start_lan_push_server(tx: UnboundedSender<LanPushCommand>) -> Option<LanPushHandle> {
    let mut listener = None;
    for port in 9978..=9988 {
        if let Ok(l) = TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], port))).await {
            listener = Some(l);
            break;
        }
    }
    let listener = match listener {
        Some(l) => l,
        None => TcpListener::bind("0.0.0.0:0").await.ok()?,
    };
    let port = listener.local_addr().ok()?.port();
    let ip = detect_lan_ip();
    let url = format!("http://{ip}:{port}");
    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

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
                    tokio::spawn(async move {
                        handle_lan_connection(stream, tx_conn).await;
                    });
                }
            }
        }
    });

    Some(LanPushHandle { url, shutdown_tx })
}

async fn handle_lan_connection(
    mut stream: tokio::net::TcpStream,
    tx_conn: UnboundedSender<LanPushCommand>,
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
        dispatch_push(&tx_conn, kind, value)
    } else if path == "/action" {
        let do_act = params.get("do").map(String::as_str).unwrap_or("");
        match do_act {
            "config" | "api" => {
                let url = params
                    .get("url")
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                dispatch_push(&tx_conn, "repo", url)
            }
            "search" => {
                let kw = params
                    .get("word")
                    .or_else(|| params.get("keyword"))
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                dispatch_push(&tx_conn, "search", kw)
            }
            "live" => {
                let url = params
                    .get("url")
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                dispatch_push(&tx_conn, "live", url)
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

fn dispatch_push(
    tx_conn: &UnboundedSender<LanPushCommand>,
    kind: &str,
    value: String,
) -> (&'static str, &'static str, String) {
    if value.is_empty() {
        return (
            "400 Bad Request",
            "text/plain; charset=utf-8",
            "推送内容不能为空".to_string(),
        );
    }
    let cmd = match kind {
        "search" => LanPushCommand::Search(value.clone()),
        "live" => LanPushCommand::LoadLive(value.clone()),
        _ => LanPushCommand::ImportRepo(value.clone()),
    };
    let _ = tx_conn.send(cmd);
    (
        "200 OK",
        "text/plain; charset=utf-8",
        format!("已成功推送至 Dragonfly：{value}"),
    )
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
body{margin:0;padding:24px 18px;background:#0e1117;color:#f4f5f7;font-family:-apple-system,BlinkMacSystemFont,"PingFang SC",sans-serif}
.card{max-width:480px;margin:0 auto;background:#181c26;border:1px solid #262c3b;border-radius:16px;padding:20px}
h1{margin:0 0 6px;font-size:20px}
p{margin:0 0 18px;color:#9ca3af;font-size:13px}
.tabs{display:grid;grid-template-columns:repeat(3,1fr);gap:8px;margin-bottom:14px}
.tab{padding:10px 6px;border-radius:10px;border:1px solid #2a3142;background:#121620;color:#cbd5e1;font-size:13px;cursor:pointer}
.tab.active{background:#38bdf8;color:#081018;border-color:#38bdf8;font-weight:700}
textarea{width:100%;min-height:92px;padding:12px;border-radius:12px;border:1px solid #2a3142;background:#0c0f15;color:#fff;font-size:15px;resize:vertical}
button.send{width:100%;margin-top:12px;padding:13px;border-radius:12px;border:none;background:#f5a524;color:#0a0c10;font-size:16px;font-weight:700;cursor:pointer}
#msg{margin-top:12px;font-size:13px;color:#38bdf8;min-height:20px}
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
  const v=document.getElementById('val').value.trim();
  if(!v){document.getElementById('msg').textContent='请先输入内容';return;}
  const r=await fetch('/push',{method:'POST',headers:{'Content-Type':'application/x-www-form-urlencoded'},body:'type='+encodeURIComponent(mode)+'&value='+encodeURIComponent(v)});
  document.getElementById('msg').textContent=await r.text();
}
</script>
</body>
</html>"#;
