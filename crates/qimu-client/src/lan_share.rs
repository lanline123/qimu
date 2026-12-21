//! LAN share (user ruling 2026-11-30; design in
//! ~/workspace/qimu-lanshare/DESIGN.md): a fourth share
//! channel next to link / server-reference / share-code.
//! No server takes part: two clients on one subnet find
//! each other by UDP broadcast (port 47616) and move the
//! payload — the same locally assembled, notes-carrying
//! PPTX the link form produces — over a direct TCP
//! connection (port 47617).
//!
//! The user's shape of the feature: turning it on is
//! silent (a settings switch, on by default; the service
//! just runs in the background), generating a share is
//! never gated, and the ONLY gate sits at save time on
//! the receiving side — the sender must be running with
//! the feature on, or the save fails with the not-found
//! prompt (`LAN_NOT_FOUND_MSG`). The 8-character code is
//! the credential: presence broadcasts carry no share
//! data at all, offer metadata answers only a broadcast
//! that names the code, and content moves only over a
//! TCP fetch that names it again.

use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub(super) const LAN_UDP_PORT: u16 = 47616;
pub(super) const LAN_TCP_PORT: u16 = 47617;

/// The discovery-failure prompt (user ruling 2026-11-30):
/// shown at the two moments a peer is actually needed —
/// resolving a LAN code and saving a pending LAN share —
/// never while merely browsing.
pub(super) const LAN_NOT_FOUND_MSG: &str =
    "搜索不到开启该功能并在运行中的设备，请确认对方已开启局域网分享，并保持启幕运行后再试。";

/// One offered share, held only in the sender's memory:
/// the offer lives exactly as long as the sender process
/// (design §4 — process lifetime IS the expiry).
#[derive(Clone)]
pub(super) struct LanOffer {
    pub code: String,
    /// True-link token parts (design §9): the locator is
    /// safe to broadcast for discovery; the full token is
    /// the credential and is only ever presented on the
    /// direct TCP connection.
    pub locator: String,
    pub token: String,
    pub title: String,
    pub kind_label: String,
    pub note: String,
    pub path: std::path::PathBuf,
    pub size: u64,
    pub created_ms: i64,
    /// Share architecture (2026-12-15): the offer's
    /// expiry (0 = never; process lifetime still bounds
    /// it) and the optional acquisition password's
    /// Argon2 hash (empty = open). The password itself
    /// is only ever presented on the direct TCP
    /// connection, never broadcast.
    pub expires_ms: i64,
    pub password_hash: String,
}

#[derive(Clone)]
struct LanPeer {
    name: String,
    ip: std::net::IpAddr,
    tcp_port: u16,
    seen_ms: i64,
}

pub(super) struct LanShared {
    enabled: AtomicBool,
    device_id: String,
    device_name: String,
    offers: Mutex<std::collections::HashMap<String, LanOffer>>,
    peers: Mutex<std::collections::HashMap<String, LanPeer>>,
}

/// Handle to the background LAN service. Threads are
/// spawned once at construction and gate every behavior
/// on `enabled`, so the settings switch is a flag flip —
/// no thread lifecycle to race.
pub(super) struct LanService {
    shared: Arc<LanShared>,
}

pub(super) enum LanEvent {
    /// A pending share's payload arrived; the UI lands it
    /// through the standard import pipeline.
    Fetched {
        code: String,
        title: String,
        bytes: Vec<u8>,
    },
    /// The save-time check/fetch chain broke; `message`
    /// is user-ready (the not-found prompt for every
    /// reachability failure).
    SaveFailed { code: String, message: String },
}

/// The settings switch (default ON, user ruling
/// 2026-11-30: 静默开启，设置中确认是否打开）.
pub(super) fn load_lan_share_on() -> bool {
    client_settings()["lan_share"].as_bool().unwrap_or(true)
}

/// Pending LAN shares （待保存）: metadata only, persisted
/// next to the other local-only client state. The record
/// shape mirrors a server share item (id / title /
/// from_name / note / created_ms) plus the lan fields,
/// so the inbox pending-save view can adopt it as-is.
pub(super) fn load_lan_pending() -> Vec<Value> {
    client_settings()["lan_pending_shares"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// This device's stable id: minted once, then read back
/// from client settings forever.
fn lan_device_id() -> String {
    let existing = client_settings()["lan_device_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    if !existing.is_empty() {
        return existing;
    }
    let fresh = qimu_core::auth::new_id("lan");
    save_client_settings(json!({ "lan_device_id": fresh }));
    fresh
}

/// Display name for presence broadcasts: the machine
/// name, so a colleague sees whose computer answered.
fn lan_device_name() -> String {
    for var in ["COMPUTERNAME", "HOSTNAME"] {
        if let Ok(v) = std::env::var(var) {
            let v = v.trim().to_string();
            if !v.is_empty() {
                return v;
            }
        }
    }
    "这台电脑".to_string()
}

/// File-name stem for a fetched share artifact (the
/// share_dialogs copy is module-private; this is the
/// same folding for the same reason: titles are user
/// text and path separators must not survive).
fn lan_file_stem(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "分享稿件".to_string()
    } else {
        trimmed.to_string()
    }
}

/// The public locator of a full token: its first ten
/// hex digits, uppercased. The locator is broadcast on
/// the LAN to find the holder; it is never enough to
/// fetch — the check/fetch handshake presents the full
/// token on the direct connection (design §9).
pub(super) fn lan_locator_of(token: &str) -> String {
    token.chars().take(10).collect::<String>().to_uppercase()
}

/// Mint a true-link token for a LAN offer. The format
/// is the qimu-truelink line's (merge-time alignment,
/// 2026-11-30): one flat 32-hex secret from
/// `qimu_core::auth::new_link_token`, the link envelope
/// `qimu://s/<token>` — the same string the server
/// channel mints, so one link resolves on either
/// channel. Returns (locator, full token without the
/// scheme envelope); the offer stores both, and the
/// link a user copies is `lan_link_for(token)`.
pub(super) fn lan_mint_token() -> (String, String) {
    let token = qimu_core::auth::new_link_token();
    let locator = lan_locator_of(&token);
    (locator, token)
}

/// The shareable link text for a full token.
pub(super) fn lan_link_for(token: &str) -> String {
    format!("qimu://s/{token}")
}

/// Offer lookups by each of its three keys (design §9).
fn offer_by_code(shared: &LanShared, code: &str) -> Option<LanOffer> {
    shared
        .offers
        .lock()
        .ok()
        .and_then(|offers| offers.get(code).cloned())
}

fn offer_by_locator(shared: &LanShared, locator: &str) -> Option<LanOffer> {
    shared
        .offers
        .lock()
        .ok()
        .and_then(|offers| offers.values().find(|o| o.locator == locator).cloned())
}

fn offer_by_token(shared: &LanShared, token: &str) -> Option<LanOffer> {
    shared
        .offers
        .lock()
        .ok()
        .and_then(|offers| offers.values().find(|o| o.token == token).cloned())
}

/// The unicast offer reply both resolve kinds answer
/// with: metadata only — never the token, never content.
fn offer_packet(shared: &LanShared, offer: &LanOffer) -> Vec<u8> {
    json!({
        "t": "offer",
        "v": 1,
        "code": offer.code,
        "locator": offer.locator,
        "device_id": shared.device_id,
        "name": shared.device_name,
        "tcp": LAN_TCP_PORT,
        "title": offer.title,
        "kind": offer.kind_label,
        "note": offer.note,
        "size": offer.size,
        "created_ms": offer.created_ms,
        "expires_ms": offer.expires_ms,
        "has_password": !offer.password_hash.is_empty(),
    })
    .to_string()
    .into_bytes()
}

/// Code entry normalization, mirroring the server's
/// normalize_share_code: case-insensitive, grouping
/// separators ignored.
pub(super) fn normalize_lan_code(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(|c| c.to_uppercase())
        .collect()
}

impl LanService {
    pub(super) fn new(enabled: bool) -> LanService {
        let shared = Arc::new(LanShared {
            enabled: AtomicBool::new(enabled),
            device_id: lan_device_id(),
            device_name: lan_device_name(),
            offers: Mutex::new(std::collections::HashMap::new()),
            peers: Mutex::new(std::collections::HashMap::new()),
        });
        {
            let shared = shared.clone();
            std::thread::spawn(move || lan_udp_thread(shared));
        }
        {
            let shared = shared.clone();
            std::thread::spawn(move || lan_tcp_thread(shared));
        }
        LanService { shared }
    }

    pub(super) fn set_enabled(&self, on: bool) {
        self.shared.enabled.store(on, Ordering::SeqCst);
    }

    pub(super) fn device_name(&self) -> &str {
        &self.shared.device_name
    }

    /// Peers heard from in the last 30 seconds (settings
    /// status line).
    pub(super) fn peer_count(&self) -> usize {
        let now = client_now_ms();
        self.shared
            .peers
            .lock()
            .map(|peers| peers.values().filter(|p| now - p.seen_ms < 30_000).count())
            .unwrap_or(0)
    }

    /// Register a freshly generated offer. Registration
    /// is unconditional — generation is never gated; with
    /// the switch off the offer simply cannot be resolved
    /// or fetched until the sender turns the feature on.
    pub(super) fn register_offer(&self, offer: LanOffer) {
        if let Ok(mut offers) = self.shared.offers.lock() {
            offers.insert(offer.code.clone(), offer);
        }
    }
}

/// The announce datagram: presence only — device id,
/// display name, TCP port. Never any share data.
fn announce_packet(shared: &LanShared) -> Vec<u8> {
    json!({
        "t": "announce",
        "v": 1,
        "device_id": shared.device_id,
        "name": shared.device_name,
        "tcp": LAN_TCP_PORT,
    })
    .to_string()
    .into_bytes()
}

fn lan_udp_thread(shared: Arc<LanShared>) {
    let Ok(sock) = UdpSocket::bind(("0.0.0.0", LAN_UDP_PORT)) else {
        // Another instance on this machine holds the
        // port; that instance serves discovery.
        return;
    };
    let _ = sock.set_broadcast(true);
    let _ = sock.set_read_timeout(Some(std::time::Duration::from_millis(500)));
    let broadcast: SocketAddr = ([255, 255, 255, 255], LAN_UDP_PORT).into();
    let mut last_announce = std::time::Instant::now() - std::time::Duration::from_secs(10);
    let mut buf = [0u8; 4096];
    loop {
        if shared.enabled.load(Ordering::SeqCst)
            && last_announce.elapsed() >= std::time::Duration::from_secs(5)
        {
            let _ = sock.send_to(&announce_packet(&shared), broadcast);
            last_announce = std::time::Instant::now();
        }
        let (n, src) = match sock.recv_from(&mut buf) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let Ok(text) = std::str::from_utf8(&buf[..n]) else {
            continue;
        };
        let Ok(pkt) = serde_json::from_str::<Value>(text) else {
            continue;
        };
        let from = s(&pkt, "device_id");
        if from.is_empty() || from == shared.device_id {
            continue;
        }
        match s(&pkt, "t").as_str() {
            "announce" | "query" => {
                if let Ok(mut peers) = shared.peers.lock() {
                    peers.insert(
                        from.clone(),
                        LanPeer {
                            name: s(&pkt, "name"),
                            ip: src.ip(),
                            tcp_port: i(&pkt, "tcp") as u16,
                            seen_ms: client_now_ms(),
                        },
                    );
                }
                if s(&pkt, "t") == "query" && shared.enabled.load(Ordering::SeqCst) {
                    let _ = sock.send_to(&announce_packet(&shared), src);
                }
            }
            "resolve" => {
                if !shared.enabled.load(Ordering::SeqCst) {
                    continue;
                }
                let code = normalize_lan_code(&s(&pkt, "code"));
                if let Some(offer) = offer_by_code(&shared, &code) {
                    if offer.expires_ms <= 0 || offer.expires_ms > client_now_ms() {
                        let _ = sock.send_to(&offer_packet(&shared, &offer), src);
                    }
                }
            }
            "resolve_link" => {
                // True-link discovery (design §9): the
                // broadcast carries only the public
                // locator — the secret never leaves the
                // direct connection.
                if !shared.enabled.load(Ordering::SeqCst) {
                    continue;
                }
                let locator = s(&pkt, "locator").to_uppercase();
                if let Some(offer) = offer_by_locator(&shared, &locator) {
                    if offer.expires_ms <= 0 || offer.expires_ms > client_now_ms() {
                        let _ = sock.send_to(&offer_packet(&shared, &offer), src);
                    }
                }
            }
            _ => {}
        }
    }
}

fn lan_tcp_thread(shared: Arc<LanShared>) {
    let Ok(listener) = TcpListener::bind(("0.0.0.0", LAN_TCP_PORT)) else {
        return;
    };
    let _ = listener.set_nonblocking(true);
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                let shared = shared.clone();
                std::thread::spawn(move || lan_handle_conn(stream, shared));
            }
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(100)),
        }
    }
}

/// One request per connection: a JSON line in, a JSON
/// header line out, and for fetch the raw payload right
/// behind the header. The code is checked on EVERY op —
/// a disabled service or an unknown code serves nothing.
fn lan_handle_conn(stream: TcpStream, shared: Arc<LanShared>) {
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(60)));
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let Ok(req) = serde_json::from_str::<Value>(line.trim()) else {
        return;
    };
    let reply_line = |w: &mut TcpStream, v: &Value| {
        let _ = w.write_all(v.to_string().as_bytes());
        let _ = w.write_all(b"\n");
    };
    if !shared.enabled.load(Ordering::SeqCst) {
        reply_line(&mut writer, &json!({ "ok": false, "err": "disabled" }));
        return;
    }
    // Credential: the 8-character code, or the full
    // true-link token (design §9) — exactly one must name
    // a live offer.
    let token = s(&req, "token");
    let offer = if !token.is_empty() {
        offer_by_token(&shared, &token)
    } else {
        offer_by_code(&shared, &normalize_lan_code(&s(&req, "code")))
    };
    let Some(offer) = offer else {
        reply_line(&mut writer, &json!({ "ok": false, "err": "not_found" }));
        return;
    };
    if offer.expires_ms > 0 && offer.expires_ms <= client_now_ms() {
        reply_line(&mut writer, &json!({ "ok": false, "err": "expired" }));
        return;
    }
    if !offer.password_hash.is_empty()
        && !qimu_core::auth::verify_password(&s(&req, "password"), &offer.password_hash)
    {
        reply_line(&mut writer, &json!({ "ok": false, "err": "password" }));
        return;
    }
    match s(&req, "op").as_str() {
        "check" => {
            reply_line(
                &mut writer,
                &json!({ "ok": true, "title": offer.title, "size": offer.size }),
            );
        }
        "fetch" => {
            let Ok(mut file) = std::fs::File::open(&offer.path) else {
                reply_line(&mut writer, &json!({ "ok": false, "err": "gone" }));
                return;
            };
            reply_line(
                &mut writer,
                &json!({ "ok": true, "title": offer.title, "size": offer.size }),
            );
            let _ = std::io::copy(&mut file, &mut writer);
        }
        _ => {
            reply_line(&mut writer, &json!({ "ok": false, "err": "bad_op" }));
        }
    }
}

/// Broadcast one resolve packet a few times across the
/// wait window and take the first offer that answers
/// (blocking; call from a worker thread or from the
/// share-code dialog, whose server resolve is likewise
/// blocking). The returned Value is the offer packet
/// shaped like a share item, plus `lan_addr`.
fn lan_broadcast_resolve(
    pkt: Value,
    match_field: &str,
    match_value: &str,
    wait: std::time::Duration,
) -> Option<Value> {
    let sock = UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    let _ = sock.set_broadcast(true);
    let _ = sock.set_read_timeout(Some(std::time::Duration::from_millis(250)));
    let broadcast: SocketAddr = ([255, 255, 255, 255], LAN_UDP_PORT).into();
    let pkt = pkt.to_string();
    let deadline = std::time::Instant::now() + wait;
    let mut sends = 0;
    let mut buf = [0u8; 4096];
    while std::time::Instant::now() < deadline {
        if sends < 3 {
            let _ = sock.send_to(pkt.as_bytes(), broadcast);
            sends += 1;
        }
        let (n, src) = match sock.recv_from(&mut buf) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let Ok(text) = std::str::from_utf8(&buf[..n]) else {
            continue;
        };
        let Ok(reply) = serde_json::from_str::<Value>(text) else {
            continue;
        };
        if s(&reply, "t") == "offer" && s(&reply, match_field).to_uppercase() == match_value {
            let tcp = i(&reply, "tcp") as u16;
            let mut item = reply.clone();
            item["lan_addr"] = json!(format!("{}:{}", src.ip(), tcp));
            return Some(item);
        }
    }
    None
}

/// Resolve an 8-character share code on the LAN.
pub(super) fn lan_resolve_code(code: &str, wait: std::time::Duration) -> Option<Value> {
    let code = normalize_lan_code(code);
    if code.len() != 8 {
        return None;
    }
    lan_broadcast_resolve(
        json!({ "t": "resolve", "v": 1, "code": code, "from": lan_device_id() }),
        "code",
        &code,
        wait,
    )
}

/// Resolve a true-link token's locator on the LAN
/// (design §9): only the public locator is broadcast.
pub(super) fn lan_resolve_link(locator: &str, wait: std::time::Duration) -> Option<Value> {
    let locator = locator.to_uppercase();
    if locator.len() != 10 {
        return None;
    }
    lan_broadcast_resolve(
        json!({ "t": "resolve_link", "v": 1, "locator": locator, "from": lan_device_id() }),
        "locator",
        &locator,
        wait,
    )
}

fn lan_tcp_request(addr: SocketAddr, req: &Value) -> Result<(Value, TcpStream), String> {
    let mut stream = TcpStream::connect_timeout(&addr, std::time::Duration::from_secs(3))
        .map_err(|_| LAN_NOT_FOUND_MSG.to_string())?;
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(10)));
    stream
        .write_all(req.to_string().as_bytes())
        .and_then(|_| stream.write_all(b"\n"))
        .map_err(|_| LAN_NOT_FOUND_MSG.to_string())?;
    // Read the header line byte by byte on the raw stream
    // so no payload byte is swallowed by a buffered
    // reader ahead of the fetch body.
    let mut header = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match stream.read(&mut byte) {
            Ok(0) => return Err(LAN_NOT_FOUND_MSG.to_string()),
            Ok(_) if byte[0] == b'\n' => break,
            Ok(_) => {
                header.push(byte[0]);
                if header.len() > 8192 {
                    return Err("对方响应异常".into());
                }
            }
            Err(_) => return Err(LAN_NOT_FOUND_MSG.to_string()),
        }
    }
    let head: Value = serde_json::from_slice(&header).map_err(|_| "对方响应异常".to_string())?;
    Ok((head, stream))
}

/// The save-time chain (worker thread): re-resolve to
/// find the sender's current address, check the offer
/// is still live, then fetch the payload. `key` is the
/// pending record's key (the code, or a link share's
/// locator); `token` is the full true-link token when
/// the share arrived by link, empty for code shares.
/// Every reachability failure maps to the not-found
/// prompt — that is the gate the user ruled: sender off
/// or gone means the save cannot happen.
fn lan_save_worker(
    key: String,
    token: String,
    password: String,
    tx: std::sync::mpsc::Sender<LanEvent>,
    wake: Option<egui::Context>,
) {
    let result = (|| -> Result<(String, Vec<u8>), String> {
        let item = if token.is_empty() {
            lan_resolve_code(&key, std::time::Duration::from_millis(1800))
        } else {
            lan_resolve_link(&key, std::time::Duration::from_millis(1800))
        }
        .ok_or_else(|| LAN_NOT_FOUND_MSG.to_string())?;
        let addr: SocketAddr = s(&item, "lan_addr")
            .parse()
            .map_err(|_| LAN_NOT_FOUND_MSG.to_string())?;
        let cred = if token.is_empty() {
            json!({ "code": key.clone(), "password": password.clone() })
        } else {
            json!({ "token": token.clone(), "password": password.clone() })
        };
        let mut check = cred.clone();
        check["op"] = json!("check");
        let (head, _) = lan_tcp_request(addr, &check)?;
        if head["ok"] != true {
            return Err(LAN_NOT_FOUND_MSG.to_string());
        }
        let mut fetch = cred.clone();
        fetch["op"] = json!("fetch");
        let (head, mut body) = lan_tcp_request(addr, &fetch)?;
        if head["ok"] != true {
            return Err(LAN_NOT_FOUND_MSG.to_string());
        }
        let size = i(&head, "size") as usize;
        if size == 0 || size > (1 << 31) {
            return Err("分享内容大小异常，已取消保存".into());
        }
        let mut bytes = vec![0u8; size];
        body.read_exact(&mut bytes)
            .map_err(|_| "传输中断，请确认对方保持启幕运行后再试".to_string())?;
        Ok((s(&head, "title"), bytes))
    })();
    let event = match result {
        Ok((title, bytes)) => LanEvent::Fetched {
            code: key.clone(),
            title,
            bytes,
        },
        Err(message) => LanEvent::SaveFailed {
            code: key.clone(),
            message,
        },
    };
    let _ = tx.send(event);
    if let Some(ctx) = &wake {
        ctx.request_repaint();
    }
}

impl App {
    /// Collect LAN save results (per-frame, next to the
    /// other worker drains). A fetched payload lands
    /// through the canonical import funnel — the same
    /// open/commit road every picked file takes since
    /// line P5-8, driven from its in-memory bytes entry
    /// (line I-1b).
    pub(super) fn drain_lan_events(&mut self) {
        while let Ok(event) = self.lan_rx.try_recv() {
            match event {
                LanEvent::SaveFailed { code, message } => {
                    self.lan_saving.remove(&code);
                    self.msg = message;
                }
                LanEvent::Fetched { code, title, bytes } => {
                    self.lan_saving.remove(&code);
                    if self.importing.is_some() {
                        self.msg =
                            "分享已取回，但当前有导入进行中，请稍后在待保存里再点一次保存".into();
                        continue;
                    }
                    let name = format!("{}.pptx", lan_file_stem(&title));
                    // The landing target is the standing
                    // import group with no folder context —
                    // the same new-modules target the scoped
                    // pipeline builds for a deck with no
                    // folder of its own (line I-1b).
                    self.default_import_group();
                    let target = ModulePlanTarget::NewModules {
                        group_id: self.content.import_group.clone(),
                        folder_id: String::new(),
                        index_folder_id: String::new(),
                    };
                    let (local, server, token, tx) = (
                        self.local.clone(),
                        self.server.clone(),
                        self.token.clone(),
                        self.import_tx.clone(),
                    );
                    let gen = self.import_gen;
                    self.importing = Some(name.clone());
                    self.lan_import = Some((gen, code));
                    self.msg = format!("正在保存「{title}」…");
                    let wake = self.egui_ctx.clone();
                    std::thread::spawn(move || {
                        let done = module_import_bytes_thread(
                            &local,
                            &server,
                            token.as_deref(),
                            &target,
                            &name,
                            &bytes,
                        )
                        .map(|(detail, landed, index)| {
                            (format!("已保存局域网分享「{title}」：{detail}"), landed, index)
                        })
                        .map_err(|e| format!("导入失败：{e}"));
                        let _ = tx.send(ImportEvent::Done(gen, done));
                        if let Some(ctx) = &wake {
                            ctx.request_repaint();
                        }
                    });
                }
            }
        }
    }

    /// Import-completion hooks (called from the
    /// ImportEvent::Done arms): a LAN save that imported
    /// cleanly leaves 待保存； a failed one stays listed
    /// so the user can retry.
    pub(super) fn lan_on_import_done(&mut self, gen: u64) {
        if matches!(self.lan_import, Some((g, _)) if g == gen) {
            let (_, code) = self.lan_import.take().unwrap_or_default();
            self.lan_remove_pending(&code);
        }
    }

    pub(super) fn lan_on_import_failed(&mut self, gen: u64) {
        if matches!(self.lan_import, Some((g, _)) if g == gen) {
            self.lan_import = None;
        }
    }

    /// Add a resolved LAN share to 待保存 (metadata only —
    /// the content moves at save time). Dedupes by code.
    pub(super) fn lan_add_pending(&mut self, item: &Value) {
        let code = normalize_lan_code(&s(item, "lan_code"));
        if code.is_empty() {
            return;
        }
        if self
            .lan_pending
            .iter()
            .any(|p| normalize_lan_code(&s(p, "lan_code")) == code)
        {
            self.msg = "这份分享已在待保存中".into();
            return;
        }
        self.lan_pending.push(item.clone());
        self.lan_persist_pending();
        self.msg = "已加入待保存：在分享区「待保存」里点保存即可入库".into();
    }

    pub(super) fn lan_remove_pending(&mut self, code: &str) {
        let code = normalize_lan_code(code);
        let before = self.lan_pending.len();
        self.lan_pending
            .retain(|p| normalize_lan_code(&s(p, "lan_code")) != code);
        if self.lan_pending.len() != before {
            self.lan_persist_pending();
        }
    }

    fn lan_persist_pending(&self) {
        save_client_settings(json!({ "lan_pending_shares": self.lan_pending }));
    }

    /// The 保存 action on a pending LAN share: kick the
    /// check/fetch chain on a worker thread. This is the
    /// one gated moment (user ruling 2026-11-30).
    pub(super) fn lan_save_pending(&mut self, code: &str) {
        let code = normalize_lan_code(code);
        if !self.lan_saving.insert(code.clone()) {
            return;
        }
        // A link-arrived share carries its full token in
        // the pending record; the worker presents it on
        // the direct connection (design §9).
        let token = self
            .lan_pending
            .iter()
            .find(|p| normalize_lan_code(&s(p, "lan_code")) == code)
            .map(|p| s(p, "lan_token"))
            .unwrap_or_default();
        let password = self
            .lan_pending
            .iter()
            .find(|p| normalize_lan_code(&s(p, "lan_code")) == code)
            .map(|p| s(p, "share_password"))
            .unwrap_or_default();
        self.msg = "正在连接分享方…".into();
        let tx = self.lan_tx.clone();
        let wake = self.egui_ctx.clone();
        std::thread::spawn(move || lan_save_worker(code, token, password, tx, wake));
    }

    /// Paste landing for a copied/cut LAN pending row
    /// (old-tail T3): the same faces a share row pastes
    /// to （「我的」/收藏）, executed through the one
    /// LAN save gate — `lan_save_pending` re-resolves
    /// the sharer as the server, so offline / expired /
    /// password verdicts are exactly the 保存 button's;
    /// nothing is fetched from a clipboard snapshot and
    /// no credential rides the payload. Cut downgrades
    /// to copy like an organization share: the pending
    /// row is not deleted and the share is not withdrawn
    /// by the cut (receiver delete / sender withdraw
    /// keep their own entries); the row leaves 待保存
    /// only through a successful save import, as with
    /// the 保存 button. A row already gone from 待保存
    /// (saved / record deleted) refuses the paste and
    /// the clipboard stands.
    pub(super) fn clip_paste_lan_shares_to_mine(
        &mut self,
        clip: &crate::page_ref_state::ClipboardState,
    ) {
        use crate::page_ref_state::{ClipOp, PasteOutcome};
        let items = clip.lan_shares().to_vec();
        let mut submitted = 0usize;
        let mut gone = 0usize;
        for item in &items {
            let code = normalize_lan_code(&item.code);
            if self
                .lan_pending
                .iter()
                .any(|p| normalize_lan_code(&s(p, "lan_code")) == code)
            {
                self.lan_save_pending(&code);
                submitted += 1;
            } else {
                gone += 1;
            }
        }
        if submitted == 0 {
            self.page_ref.on_paste_outcome(PasteOutcome::Failed);
            self.msg =
                "粘贴失败：待保存中已无此局域网分享（已保存或记录已删除）".into();
            return;
        }
        if clip.op == ClipOp::Cut {
            self.page_ref
                .on_paste_outcome(PasteOutcome::CutDowngradedToIndex);
            self.msg = format!(
                "局域网分享不能剪走：已按复制提交保存 {submitted} 份到我的库，剪切状态保留"
            );
        } else {
            self.page_ref.on_paste_outcome(PasteOutcome::CopySucceeded);
            self.msg = if gone > 0 {
                format!(
                    "已提交保存 {submitted} 份局域网分享到我的库，{gone} 份待保存中已无"
                )
            } else {
                format!("已提交保存 {submitted} 份局域网分享到我的库")
            };
        }
    }

    /// The pending LAN shares at the top of the inbox
    /// wall (phase 1 placement; the record shape is the
    /// pending-save shape, so the dedicated 待保存 view
    /// adopts these rows unchanged when it lands).
    pub(super) fn lan_pending_section(&mut self, ui: &mut egui::Ui) {
        if self.lan_pending.is_empty() {
            self.lan_drag_press = None;
            return;
        }
        // The rows' order drag (tail line A): the shared
        // card-drag seat over each row's lan code -- the
        // rows were the inbox wall's last card-shaped
        // surface with no drag initiation. The list is
        // this client's own persisted state, so the drop
        // reseats lan_pending itself and persists it; no
        // record beyond the pending list is touched.
        card_drag_housekeep(ui, &mut self.lan_drag_press);
        if matches!(&self.lan_drag_press, Some(p) if p.armed())
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.lan_drag_press = None;
        }
        ui.label(mini_title_text(tr("待保存 · 局域网分享")));
        ui.add_space(6.0);
        let pending = self.lan_pending.clone();
        // The placeholder order (drag-float batch): the
        // dragged row leaves the list, a placeholder slot
        // stands at the seat, the other rows shift in
        // display order. These rows have no cover concept
        // — a pending share is a title and a sender, the
        // content not yet saved — so the float below is
        // the row itself, translucent, not a standard
        // card face.
        let codes: Vec<String> = pending
            .iter()
            .map(|p| normalize_lan_code(&s(p, "lan_code")))
            .collect();
        let dragged: Vec<String> = self
            .lan_drag_press
            .as_ref()
            .filter(|seat| seat.armed())
            .map(|seat| seat.ids.clone())
            .unwrap_or_default();
        let display: Vec<Option<usize>> = if dragged.is_empty() {
            (0..pending.len()).map(Some).collect()
        } else {
            match dragfloat_begin(
                ui,
                "lan-pending-rects",
                "lan-pending-order",
                &codes,
                &dragged,
                true,
            ) {
                Some(slots) => slots
                    .iter()
                    .map(|slot| {
                        slot.as_ref().map(|id| {
                            codes.iter().position(|c| c == id).unwrap_or(0)
                        })
                    })
                    .collect(),
                None => (0..pending.len()).map(Some).collect(),
            }
        };
        let mut row_rects: Vec<(String, egui::Rect)> = Vec::new();
        for display_slot in &display {
            let Some(at) = *display_slot else {
                let height = self
                    .lan_drag_press
                    .as_ref()
                    .map(|seat| seat.size.y)
                    .unwrap_or(56.0);
                let rect = dragfloat_placeholder_slot(
                    ui,
                    egui::vec2(ui.available_width(), height),
                );
                if let Some(first) = dragged.first() {
                    row_rects.push((first.clone(), rect));
                }
                ui.add_space(8.0);
                continue;
            };
            let item = &pending[at];
            let code = normalize_lan_code(&s(item, "lan_code"));
            let saving = self.lan_saving.contains(&code);
            let row = egui::Frame::new()
                .fill(palette_color(CARD_BG))
                .stroke(egui::Stroke::new(1.0, palette_color(CARD_BORDER)))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                egui::RichText::new(s(item, "title"))
                                    .strong()
                                    .size(13.0)
                                    .color(palette_color(TEXT_MAIN)),
                            );
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} · 来自 {} · {}",
                                    tr("局域网分享"),
                                    s(item, "from_name"),
                                    fmt_time(i(item, "created_ms")),
                                ))
                                .size(11.5)
                                .color(palette_color(TEXT_WEAK)),
                            );
                            if i(item, "expires_ms") > 0 || item["has_password"] == true {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{}{}",
                                        if i(item, "expires_ms") > 0 {
                                            format!(
                                                "有效期至 {}",
                                                fmt_time(i(item, "expires_ms"))
                                            )
                                        } else {
                                            String::new()
                                        },
                                        if item["has_password"] == true {
                                            " · 需分享密码"
                                        } else {
                                            ""
                                        },
                                    ))
                                    .size(11.5)
                                    .color(palette_color(TEXT_WEAK)),
                                );
                            }
                            let note = s(item, "note");
                            if !note.is_empty() {
                                ui.label(
                                    egui::RichText::new(note)
                                        .size(11.5)
                                        .color(palette_color(TEXT_WEAK)),
                                );
                            }
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(!saving, egui::Button::new(tr("移除")))
                                .clicked()
                            {
                                self.lan_remove_pending(&code);
                            }
                            if saving {
                                ui.spinner();
                                ui.label(tr("保存中…"));
                            } else if ui.button(tr("保存")).clicked() {
                                self.lan_save_pending(&code);
                            }
                        });
                    });
                });
            row_rects.push((code.clone(), row.response.rect));
            if matches!(&self.lan_drag_press, Some(p) if p.carries(&code)) {
                paint_armed_wash(ui, row.response.rect);
            }
            // 剪切态（用户裁定 2026-12-21）：被剪的待保
            // 存行变淡＋虚线框（共享 helper，行圆角 8）。
            // LAN 剪切降级为复制、不消费，粘贴后样式随
            // 剪贴板保留，Esc/改剪才消失——与消费口径一致。
            if self.page_ref.clipboard.is_cut(
                crate::page_ref_state::ClipPayloadKind::LanShares,
                &code,
            ) {
                paint_cut_state(ui, row.response.rect, 8.0, false);
            }
            // The six-ability segment (old-tail T3), the
            // share card's own menu shape: copy/cut
            // register the LAN payload (paste lands on
            // 「我的」/收藏 through the save gate, cut
            // downgrades — never a withdraw), paste has
            // no landing on this row (greyed, as on the
            // share card), delete is the receiver's
            // 删除记录 (the 移除 button's own road; the
            // sender's withdraw is not this row's to
            // offer). The menu rect stops short of the
            // 保存/移除 button cluster so the row's
            // standing buttons keep their clicks.
            let menu_rect = egui::Rect::from_min_max(
                row.response.rect.min,
                egui::pos2(
                    (row.response.rect.max.x - 170.0)
                        .max(row.response.rect.min.x + 80.0),
                    row.response.rect.max.y,
                ),
            );
            let menu_response = ui.interact(
                menu_rect,
                ui.scope_id().with(("lan-pending", code.clone())),
                egui::Sense::click(),
            );
            let lan_nodes = six_ability_nodes(
                100,
                SixAbility::new(
                    Some(true),
                    Some(true),
                    Some(false),
                    Some(!saving),
                )
                .delete_label(tr("删除记录")),
            );
            match card_context_menu(&menu_response, 160.0, &lan_nodes) {
                Some(n) if n == 100 + SIX_COPY => {
                    self.clip_register_lan_share(&code, &s(item, "title"), false);
                }
                Some(n) if n == 100 + SIX_CUT => {
                    self.clip_register_lan_share(&code, &s(item, "title"), true);
                }
                Some(n) if n == 100 + SIX_DELETE => {
                    self.lan_remove_pending(&code);
                }
                _ => {}
            }
            if self.lan_drag_press.is_none() {
                if let Some((origin, now)) = press_hit(ui, row.response.rect) {
                    self.lan_drag_press = Some(CardDragSeat::new(
                        vec![code.clone()],
                        s(item, "title"),
                        origin,
                        row.response.rect,
                        now,
                    ));
                }
            }
            ui.add_space(8.0);
        }
        dragfloat_store_rects(ui, "lan-pending-rects", row_rects.clone());
        // The drop: the placeholder seat is the landing
        // (drag-float batch), the row itself floats
        // translucent under the pointer; no placeholder
        // keeps the shared flat seam, ghost-free. On
        // release the pending list reseats through the one
        // reorder arithmetic and persists in its new order.
        if let Some(seat) = self.lan_drag_press.clone().filter(|s| s.armed()) {
            if let Some(pos) =
                ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()))
            {
                if ui.clip_rect().contains(pos) {
                    let rect =
                        drag_ghost_rect(pos, seat.grab, seat.size, ui.clip_rect());
                    let painter = ui.painter();
                    painter.rect_filled(
                        rect,
                        8.0,
                        palette_color(CARD_BG).gamma_multiply(0.72),
                    );
                    painter.rect_stroke(
                        rect,
                        8.0,
                        egui::Stroke::new(1.0, palette_color(ACCENT)),
                        egui::StrokeKind::Inside,
                    );
                    let font = egui::FontId::new(
                        13.0,
                        egui::FontFamily::Proportional,
                    );
                    let galley = painter.layout_no_wrap(
                        seat.title.clone(),
                        font,
                        palette_color(TEXT_MAIN).gamma_multiply(0.85),
                    );
                    painter.galley(
                        rect.min + egui::vec2(12.0, 10.0),
                        galley,
                        palette_color(TEXT_MAIN).gamma_multiply(0.85),
                    );
                }
            }
            let drop_before =
                match dragfloat_active_before_for(ui, "lan-pending-order", &seat.ids)
                {
                    Some(before) => {
                        let inside = ui
                            .input(|i| {
                                i.pointer
                                    .interact_pos()
                                    .or_else(|| i.pointer.hover_pos())
                            })
                            .is_some_and(|pos| ui.clip_rect().contains(pos));
                        if inside && ui.input(|i| i.pointer.any_released()) {
                            dragfloat_clear(ui, "lan-pending-order");
                            Some(before)
                        } else {
                            None
                        }
                    }
                    None => flat_drag_resolve(ui, &seat, &row_rects, false),
                };
            if let Some(before) = drop_before {
                if let Some(next) =
                    reorder_next(&codes, &seat.ids, before.as_deref())
                {
                    let mut rows = self.lan_pending.clone();
                    let mut seated: Vec<Value> = Vec::new();
                    for code in &next {
                        if let Some(pos) = rows.iter().position(|p| {
                            normalize_lan_code(&s(p, "lan_code")) == *code
                        }) {
                            seated.push(rows.remove(pos));
                        }
                    }
                    seated.extend(rows);
                    self.lan_pending = seated;
                    self.lan_persist_pending();
                }
            }
        }
        if !ui.input(|i| i.pointer.primary_down()) {
            self.lan_drag_press = None;
        }
        ui.add_space(6.0);
    }
}
