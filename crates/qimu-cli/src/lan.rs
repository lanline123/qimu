//! 局域网分享（CLI 侧同构实现，见 qimu-cli-full/DESIGN.md 二期项 3）。
//!
//! 线格式与客户端 `crates/qimu-client/src/lan_share.rs` 逐字节一致，
//! 但不复用 client crate——协议代码织进了客户端的 App 状态与
//! client_settings 读写，下沉到 core 会迫使客户端重接线；CLI 内
//! 按同一线格式同构实现，双份维护点：
//!   1. UDP 端口 47616 / TCP 端口 47617、包形、字段名；
//!   2. 分享码 8 位大写字母数字（`qimu_core::auth::new_share_code`）；
//!   3. 令牌 32 位十六进制（`qimu_core::auth::new_link_token`），
//!      locator = 前 10 位大写，链接 `qimu://s/<token>`；
//!   4. 未找到时的提示文案 LAN_NOT_FOUND_MSG（用户裁定原文）；
//!   5. 待接收记录 `lan_resolved_item` 的形状与存放位置
//!      （~/.qimu/client-settings.json 的 `lan_pending_shares`）。
//! 任一侧改动线格式时，另一侧必须同步改。

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

pub const LAN_UDP_PORT: u16 = 47616;
pub const LAN_TCP_PORT: u16 = 47617;

/// 用户裁定的未找到提示（原文，客户端 lan_share.rs 同文）。
pub const LAN_NOT_FOUND_MSG: &str =
    "搜索不到开启该功能并在运行中的设备，请确认对方已开启局域网分享，并保持启幕运行后再试。";

/// 把一个 offer 变成待接收记录（客户端 lan_resolved_item 形状）。
/// 按码解析：key=code，lan_token 为空；按链接解析：key=locator，
/// lan_token 为完整令牌。保存链据此选重解析方式（有 token 走
/// resolve_link，否则走 resolve by code）。
pub fn pending_record(offer: &Value, addr: &str, code: Option<&str>, token: Option<&str>) -> Value {
    let key = match (code, token) {
        (Some(c), _) => normalize_code(c),
        (None, Some(t)) => t[..10.min(t.len())].to_uppercase(),
        (None, None) => String::new(),
    };
    json!({
        "id": format!("lan:{key}"),
        "item_kind": "lan",
        "title": offer.get("title").cloned().unwrap_or(json!("")),
        "from_name": offer.get("name").cloned().unwrap_or(json!("")),
        "note": offer.get("note").cloned().unwrap_or(json!("")),
        "expires_ms": 0,
        "created_ms": qimu_core::auth::now_ms(),
        "lan_code": key,
        "lan_token": token.unwrap_or(""),
        "lan_addr": addr,
    })
}

/// 局域网分享的设备名：COMPUTERNAME / HOSTNAME，缺省「这台电脑」。
pub fn device_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "这台电脑".to_string())
}

/// 分享码归一化：去非字母数字、大写。
pub fn normalize_code(code: &str) -> String {
    code.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(|c| c.to_uppercase())
        .collect()
}

/// 解析 qimu://s/<32 位十六进制令牌> 或裸令牌。
pub fn parse_link_token(text: &str) -> Option<String> {
    let t = text.trim();
    let token = t.strip_prefix("qimu://s/").unwrap_or(t);
    if token.len() == 32 && token.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(token.to_string())
    } else {
        None
    }
}

fn qimu_home() -> std::path::PathBuf {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".into());
    std::path::PathBuf::from(home).join(".qimu")
}

/// 客户端设置文件（~/.qimu/client-settings.json）：与客户端
/// 同一文件、同一键；CLI 只读写 `lan_pending_shares` 与
/// `lan_device_id`，不碰其余键。
fn client_settings_path() -> std::path::PathBuf {
    qimu_home().join("client-settings.json")
}

fn read_client_settings() -> Value {
    std::fs::read_to_string(client_settings_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| json!({}))
}

fn write_client_settings(v: &Value) -> Result<(), String> {
    let p = client_settings_path();
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let text = serde_json::to_string_pretty(v).unwrap_or_default();
    craft_atomic::atomic_write(&p, text.as_bytes()).map_err(|e| e.to_string())
}

/// 本机局域网设备 id（客户端同一键；缺省时新建并持久化）。
pub fn device_id() -> String {
    let mut v = read_client_settings();
    if let Some(id) = v.get("lan_device_id").and_then(|x| x.as_str()) {
        if !id.is_empty() {
            return id.to_string();
        }
    }
    let id = qimu_core::auth::new_id("lan");
    if let Some(obj) = v.as_object_mut() {
        obj.insert("lan_device_id".to_string(), json!(id));
        let _ = write_client_settings(&v);
    }
    id
}

/// 局域网分享开关（客户端同一键，缺省开）。
pub fn lan_share_on() -> bool {
    read_client_settings()
        .get("lan_share")
        .and_then(|v| v.as_bool())
        .unwrap_or(true)
}

/// 待接收记录（lan_resolved_item 形状，见客户端 prototype_dialogs.rs）。
pub fn pending_list() -> Vec<Value> {
    read_client_settings()
        .get("lan_pending_shares")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default()
}

pub fn pending_save(rec: &Value) -> Result<(), String> {
    let mut v = read_client_settings();
    let mut arr = v
        .get("lan_pending_shares")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default();
    let id = rec.get("id").and_then(|x| x.as_str()).unwrap_or("");
    arr.retain(|r| r.get("id").and_then(|x| x.as_str()).unwrap_or("") != id);
    arr.push(rec.clone());
    if let Some(obj) = v.as_object_mut() {
        obj.insert("lan_pending_shares".to_string(), Value::Array(arr));
    }
    write_client_settings(&v)
}

pub fn pending_remove(code: &str) -> Result<bool, String> {
    let key = normalize_code(code);
    let mut v = read_client_settings();
    let mut arr = v
        .get("lan_pending_shares")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default();
    let before = arr.len();
    arr.retain(|r| {
        r.get("lan_code").and_then(|x| x.as_str()).unwrap_or("") != key
            && r.get("id").and_then(|x| x.as_str()).unwrap_or("") != format!("lan:{key}")
    });
    if arr.len() == before {
        return Ok(false);
    }
    if let Some(obj) = v.as_object_mut() {
        obj.insert("lan_pending_shares".to_string(), Value::Array(arr));
    }
    write_client_settings(&v)?;
    Ok(true)
}

fn udp_bind() -> Result<UdpSocket, String> {
    let s = UdpSocket::bind(("0.0.0.0", LAN_UDP_PORT))
        .map_err(|e| format!("UDP {LAN_UDP_PORT} 绑定失败：{e}"))?;
    s.set_broadcast(true).map_err(|e| e.to_string())?;
    Ok(s)
}

fn announce_packet(device_id: &str, name: &str) -> Value {
    json!({
        "t": "announce", "v": 1,
        "device_id": device_id, "name": name, "tcp": LAN_TCP_PORT,
    })
}

/// 广播一次 announce（presence）。
pub fn announce_once() -> Result<(), String> {
    let s = udp_bind()?;
    let pkt = announce_packet(&device_id(), &device_name());
    let bytes = serde_json::to_vec(&pkt).map_err(|e| e.to_string())?;
    s.send_to(&bytes, ("255.255.255.255", LAN_UDP_PORT))
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// 监听窗口内收集 announce，返回去重后的设备列表。
pub fn peers(window: Duration) -> Result<Vec<Value>, String> {
    let s = udp_bind()?;
    s.set_read_timeout(Some(Duration::from_millis(200)))
        .map_err(|e| e.to_string())?;
    // 先喊一声，让在线设备回 announce。
    let pkt = announce_packet(&device_id(), &device_name());
    let bytes = serde_json::to_vec(&pkt).map_err(|e| e.to_string())?;
    let _ = s.send_to(&bytes, ("255.255.255.255", LAN_UDP_PORT));
    let mut query = json!({ "t": "query", "v": 1 });
    query["from"] = json!(device_id());
    let qb = serde_json::to_vec(&query).map_err(|e| e.to_string())?;
    let _ = s.send_to(&qb, ("255.255.255.255", LAN_UDP_PORT));
    let mut seen: Vec<Value> = Vec::new();
    let deadline = Instant::now() + window;
    let mut buf = [0u8; 4096];
    loop {
        if Instant::now() >= deadline {
            break;
        }
        match s.recv_from(&mut buf) {
            Ok((n, src)) => {
                let v: Value = match serde_json::from_slice(&buf[..n]) {
                    Ok(v) => v,
                    Err(_) => continue,
                };
                if v.get("t").and_then(|x| x.as_str()) != Some("announce") {
                    continue;
                }
                let did = v.get("device_id").and_then(|x| x.as_str()).unwrap_or("");
                if did == device_id() {
                    continue;
                }
                if seen
                    .iter()
                    .any(|x| x.get("device_id").and_then(|y| y.as_str()).unwrap_or("") == did)
                {
                    continue;
                }
                let mut row = v.clone();
                row["addr"] = json!(src.ip().to_string());
                seen.push(row);
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => continue,
            Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut => continue,
            Err(_) => break,
        }
    }
    Ok(seen)
}

/// 广播 resolve，等待 offer（窗口 1800ms，与客户端一致）。
/// 返回 offer 原样 + 发送方地址。
pub fn resolve_code(code: &str, window_ms: u64) -> Result<(Value, String), String> {
    let code = normalize_code(code);
    if code.is_empty() {
        return Err("分享码为空".into());
    }
    let s = udp_bind()?;
    s.set_read_timeout(Some(Duration::from_millis(200)))
        .map_err(|e| e.to_string())?;
    let q = json!({
        "t": "resolve", "v": 1, "code": code, "from": device_id(),
    });
    let bytes = serde_json::to_vec(&q).map_err(|e| e.to_string())?;
    s.send_to(&bytes, ("255.255.255.255", LAN_UDP_PORT))
        .map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_millis(window_ms);
    let mut buf = [0u8; 4096];
    loop {
        if Instant::now() >= deadline {
            break;
        }
        match s.recv_from(&mut buf) {
            Ok((n, src)) => {
                let v: Value = match serde_json::from_slice(&buf[..n]) {
                    Ok(v) => v,
                    Err(_) => continue,
                };
                if v.get("t").and_then(|x| x.as_str()) != Some("offer") {
                    continue;
                }
                if v.get("code").and_then(|x| x.as_str()).unwrap_or("") != code {
                    continue;
                }
                return Ok((v, src.ip().to_string()));
            }
            Err(ref e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                continue
            }
            Err(_) => break,
        }
    }
    Err(LAN_NOT_FOUND_MSG.to_string())
}

/// 按 locator（令牌前 10 位）广播 resolve_link，等待 offer。
pub fn resolve_link(link: &str, window_ms: u64) -> Result<(Value, String), String> {
    let token = parse_link_token(link).ok_or_else(|| "链接不是有效的局域网分享链接".to_string())?;
    let locator = token[..10.min(token.len())].to_uppercase();
    let s = udp_bind()?;
    s.set_read_timeout(Some(Duration::from_millis(200)))
        .map_err(|e| e.to_string())?;
    let q = json!({
        "t": "resolve_link", "v": 1, "locator": locator, "from": device_id(),
    });
    let bytes = serde_json::to_vec(&q).map_err(|e| e.to_string())?;
    s.send_to(&bytes, ("255.255.255.255", LAN_UDP_PORT))
        .map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_millis(window_ms);
    let mut buf = [0u8; 4096];
    loop {
        if Instant::now() >= deadline {
            break;
        }
        match s.recv_from(&mut buf) {
            Ok((n, src)) => {
                let v: Value = match serde_json::from_slice(&buf[..n]) {
                    Ok(v) => v,
                    Err(_) => continue,
                };
                if v.get("t").and_then(|x| x.as_str()) != Some("offer") {
                    continue;
                }
                if v.get("locator").and_then(|x| x.as_str()).unwrap_or("") != locator {
                    continue;
                }
                return Ok((v, src.ip().to_string()));
            }
            Err(ref e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                continue
            }
            Err(_) => break,
        }
    }
    Err(LAN_NOT_FOUND_MSG.to_string())
}

/// TCP check：`auth` 为 {"code": …}（按码取回）或 {"token": …}
/// （按链接取回）。返回 (ok, title, size)。
pub fn tcp_check(addr: &str, auth: &Value) -> Result<(bool, String, u64), String> {
    let mut stream =
        TcpStream::connect((addr, LAN_TCP_PORT)).map_err(|_| LAN_NOT_FOUND_MSG.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(|e| e.to_string())?;
    let mut req = json!({ "op": "check" });
    if let Some(obj) = req.as_object_mut() {
        if let Some(a) = auth.as_object() {
            for (k, v) in a {
                obj.insert(k.clone(), v.clone());
            }
        }
    }
    let bytes = serde_json::to_vec(&req).map_err(|e| e.to_string())?;
    stream.write_all(&bytes).map_err(|e| e.to_string())?;
    stream.write_all(b"\n").map_err(|e| e.to_string())?;
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match stream.read(&mut byte) {
            Ok(0) => break,
            Ok(_) => {
                if byte[0] == b'\n' {
                    break;
                }
                line.push(byte[0]);
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    let v: Value = serde_json::from_slice(&line).map_err(|e| e.to_string())?;
    if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) {
        Ok((
            true,
            v.get("title")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            v.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
        ))
    } else {
        let err = v.get("err").and_then(|x| x.as_str()).unwrap_or("");
        Err(match err {
            "disabled" => "对方已关闭局域网分享".to_string(),
            "gone" => "该分享已失效".to_string(),
            _ => LAN_NOT_FOUND_MSG.to_string(),
        })
    }
}

/// TCP fetch：check 之后取回原始载荷（0 < size ≤ 2^31，与客户端一致）。
pub fn tcp_fetch(addr: &str, auth: &Value) -> Result<Vec<u8>, String> {
    let mut stream =
        TcpStream::connect((addr, LAN_TCP_PORT)).map_err(|_| LAN_NOT_FOUND_MSG.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(120)))
        .map_err(|e| e.to_string())?;
    let mut req = json!({ "op": "fetch" });
    if let Some(obj) = req.as_object_mut() {
        if let Some(a) = auth.as_object() {
            for (k, v) in a {
                obj.insert(k.clone(), v.clone());
            }
        }
    }
    let bytes = serde_json::to_vec(&req).map_err(|e| e.to_string())?;
    stream.write_all(&bytes).map_err(|e| e.to_string())?;
    stream.write_all(b"\n").map_err(|e| e.to_string())?;
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match stream.read(&mut byte) {
            Ok(0) => break,
            Ok(_) => {
                if byte[0] == b'\n' {
                    break;
                }
                line.push(byte[0]);
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    let v: Value = serde_json::from_slice(&line).map_err(|e| e.to_string())?;
    if !v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) {
        let err = v.get("err").and_then(|x| x.as_str()).unwrap_or("");
        return Err(match err {
            "disabled" => "对方已关闭局域网分享".to_string(),
            "gone" => "该分享已失效".to_string(),
            _ => LAN_NOT_FOUND_MSG.to_string(),
        });
    }
    let size = v.get("size").and_then(|x| x.as_u64()).unwrap_or(0);
    if size == 0 || size > (1u64 << 31) {
        return Err("分享载荷大小异常".into());
    }
    let mut buf = vec![0u8; size as usize];
    stream.read_exact(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

/// offer 服务端：前台运行——每 5s 广播 announce、应答 resolve/
/// resolve_link、TCP 上应答 check/fetch，直到进程被 Ctrl-C 结束。
/// 与客户端的服务一致：服务关闭时不提供任何内容。
pub fn serve_offer(
    code: &str,
    token: &str,
    locator: &str,
    title: &str,
    kind: &str,
    note: &str,
    size: u64,
    payload_path: &std::path::Path,
    emit: &mut dyn FnMut(&str),
) -> Result<(), String> {
    if !lan_share_on() {
        return Err("本机局域网分享未开启（设置 lan_share）".into());
    }
    let listener = TcpListener::bind(("0.0.0.0", LAN_TCP_PORT))
        .map_err(|e| format!("TCP {LAN_TCP_PORT} 绑定失败：{e}"))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let udp = udp_bind()?;
    udp.set_read_timeout(Some(Duration::from_millis(200)))
        .map_err(|e| e.to_string())?;
    let did = device_id();
    let name = device_name();
    emit(&format!(
        "局域网分享已开启：分享码 {code} · 链接 qimu://s/{token}（Ctrl-C 结束）"
    ));
    let mut last_announce = Instant::now() - Duration::from_secs(6);
    let mut buf = [0u8; 4096];
    loop {
        if last_announce.elapsed() >= Duration::from_secs(5) {
            let pkt = announce_packet(&did, &name);
            if let Ok(bytes) = serde_json::to_vec(&pkt) {
                let _ = udp.send_to(&bytes, ("255.255.255.255", LAN_UDP_PORT));
            }
            last_announce = Instant::now();
        }
        if let Ok((n, src)) = udp.recv_from(&mut buf) {
            let v: Value = match serde_json::from_slice(&buf[..n]) {
                Ok(v) => v,
                Err(_) => continue,
            };
            let t = v.get("t").and_then(|x| x.as_str()).unwrap_or("");
            let answer: Option<Value> = match t {
                "query" => Some(announce_packet(&did, &name)),
                "resolve" if v.get("code").and_then(|x| x.as_str()).unwrap_or("") == code => {
                    Some(json!({
                        "t": "offer", "v": 1, "code": code, "locator": locator,
                        "device_id": did, "name": name, "tcp": LAN_TCP_PORT,
                        "title": title, "kind": kind, "note": note,
                        "size": size, "created_ms": qimu_core::auth::now_ms(),
                    }))
                }
                "resolve_link"
                    if v.get("locator").and_then(|x| x.as_str()).unwrap_or("") == locator =>
                {
                    Some(json!({
                        "t": "offer", "v": 1, "code": code, "locator": locator,
                        "device_id": did, "name": name, "tcp": LAN_TCP_PORT,
                        "title": title, "kind": kind, "note": note,
                        "size": size, "created_ms": qimu_core::auth::now_ms(),
                    }))
                }
                _ => None,
            };
            if let Some(pkt) = answer {
                if let Ok(bytes) = serde_json::to_vec(&pkt) {
                    let _ = udp.send_to(&bytes, src);
                }
            }
        }
        if let Ok((mut stream, _)) = listener.accept() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
            let mut line = Vec::new();
            let mut byte = [0u8; 1];
            let mut closed = false;
            loop {
                match stream.read(&mut byte) {
                    Ok(0) => {
                        closed = true;
                        break;
                    }
                    Ok(_) => {
                        if byte[0] == b'\n' {
                            break;
                        }
                        line.push(byte[0]);
                    }
                    Err(_) => {
                        closed = true;
                        break;
                    }
                }
            }
            if closed {
                continue;
            }
            let req: Value = match serde_json::from_slice(&line) {
                Ok(v) => v,
                Err(_) => continue,
            };
            if !lan_share_on() {
                let _ = stream.write_all(b"{\"ok\":false,\"err\":\"disabled\"}\n");
                continue;
            }
            let tok = req.get("token").and_then(|x| x.as_str()).unwrap_or("");
            let code_field = req.get("code").and_then(|x| x.as_str()).unwrap_or("");
            let authed =
                tok == token || (!code_field.is_empty() && normalize_code(code_field) == code);
            if !authed {
                let _ = stream.write_all(b"{\"ok\":false,\"err\":\"not_found\"}\n");
                continue;
            }
            match req.get("op").and_then(|x| x.as_str()).unwrap_or("") {
                "check" => {
                    let resp = json!({ "ok": true, "title": title, "size": size });
                    let _ =
                        stream.write_all(serde_json::to_vec(&resp).unwrap_or_default().as_slice());
                    let _ = stream.write_all(b"\n");
                }
                "fetch" => {
                    let data = match std::fs::read(payload_path) {
                        Ok(d) => d,
                        Err(_) => {
                            let _ = stream.write_all(b"{\"ok\":false,\"err\":\"gone\"}\n");
                            continue;
                        }
                    };
                    let resp = json!({ "ok": true, "title": title, "size": data.len() });
                    if stream
                        .write_all(serde_json::to_vec(&resp).unwrap_or_default().as_slice())
                        .is_err()
                    {
                        continue;
                    }
                    let _ = stream.write_all(b"\n");
                    let _ = stream.write_all(&data);
                }
                _ => {
                    let _ = stream.write_all(b"{\"ok\":false,\"err\":\"bad_op\"}\n");
                }
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
