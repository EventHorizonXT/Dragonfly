//! Lightweight zero-dependency LAN HTTP Push server (`http://<lan_ip>:9978`) modeled after
//! FongMi TV's Connect / Push workflow: scan the TV's QR code with a phone to push a TVBox
//! subscription URL, search keyword, or live IPTV playlist URL directly to the TV.

use std::net::{IpAddr, SocketAddr, UdpSocket};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc::UnboundedSender;

/// Commands pushed from a phone/computer browser on the same LAN to the running TV app.
#[derive(Debug, Clone)]
pub enum LanPushCommand {
    ImportRepo(String),
    Search(String),
    LoadLive(String),
}

/// Detects the machine's primary non-loopback LAN IPv4 address for the QR code URL.
pub fn detect_lan_ip() -> String {
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0")
        && sock.connect("8.8.8.8:80").is_ok()
        && let Ok(local) = sock.local_addr()
        && let IpAddr::V4(v4) = local.ip()
        && !v4.is_loopback()
    {
        return v4.to_string();
    }
    "127.0.0.1".to_string()
}

/// Starts the LAN push HTTP server on port `9978` (falling back through `9979..=9988` or `:0`).
/// Returns the full user-facing URL (e.g. `http://192.168.1.20:9978`).
pub async fn start_lan_push_server(tx: UnboundedSender<LanPushCommand>) -> Option<String> {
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

    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let tx_conn = tx.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let Ok(n) = stream.read(&mut buf).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or("GET");
                let target = parts.next().unwrap_or("/");

                let (status, content_type, body) =
                    if method == "POST" && target.starts_with("/push") {
                        let raw_body = req.split("\r\n\r\n").nth(1).unwrap_or("");
                        let mut kind = String::new();
                        let mut value = String::new();
                        for pair in raw_body.split('&') {
                            if let Some((k, v)) = pair.split_once('=') {
                                let decoded = percent_decode(v);
                                if k == "type" {
                                    kind = decoded;
                                } else if k == "value" {
                                    value = decoded.trim().to_string();
                                }
                            }
                        }
                        if value.is_empty() {
                            (
                                "400 Bad Request",
                                "text/plain; charset=utf-8",
                                "推送内容不能为空".to_string(),
                            )
                        } else {
                            let cmd = match kind.as_str() {
                                "search" => LanPushCommand::Search(value.clone()),
                                "live" => LanPushCommand::LoadLive(value.clone()),
                                _ => LanPushCommand::ImportRepo(value.clone()),
                            };
                            let _ = tx_conn.send(cmd);
                            (
                                "200 OK",
                                "text/plain; charset=utf-8",
                                format!("已成功推送至 Dragonfly TV：{value}"),
                            )
                        }
                    } else {
                        (
                            "200 OK",
                            "text/html; charset=utf-8",
                            MOBILE_PUSH_HTML.to_string(),
                        )
                    };

                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });

    Some(url)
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
<title>Dragonfly TV · 手机扫码推送</title>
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
  <h1>Dragonfly TV 手机推送</h1>
  <p>无需电视遥控器打字，一键向电视推送订阅接口、搜索词或直播源。</p>
  <div class="tabs">
    <button class="tab active" onclick="pick('repo',this)">订阅配置</button>
    <button class="tab" onclick="pick('search',this)">远程搜片</button>
    <button class="tab" onclick="pick('live',this)">直播源</button>
  </div>
  <textarea id="val" placeholder="粘贴 TVBox / CatVod 配置地址 (https://.../config.json)"></textarea>
  <button class="send" onclick="pushNow()">一键推送到电视</button>
  <div id="msg"></div>
</div>
<script>
let mode='repo';
const hints={
  repo:'粘贴 TVBox / CatVod 配置地址 (https://.../config.json)',
  search:'输入想看的影片名称，电视将立即发起聚合搜索',
  live:'粘贴 M3U 或 TXT 直播源地址，电视将立即进入直播'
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
