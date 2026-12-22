//! Local control port (user ruling 2026-12-05, modelled on
//! DeckCraft's `--control` server): while the client runs, a
//! loopback JSON-lines listener lets qimu-cli's `connect` group
//! drive the LIVE GUI — ask its state, list the library's object
//! summaries, open an object's detail. Requests are parsed and
//! token-verified on the server threads (the protocol lives in
//! qimu_core::control) and forwarded to the UI thread, which is
//! the only place App state may be touched; replies travel back
//! on a per-request channel.
//!
//! Divergences from the DeckCraft reference, all deliberate:
//! every request must carry the per-launch token from the
//! discovery file (the reference has no authentication, and a
//! loopback bind alone does not provide any); the port is an
//! OS-assigned free port published through the discovery file
//! instead of a fixed/CLI-chosen one (two clients, or a client
//! beside DeckCraft, must never fight over a number); request
//! lines are capped at 1 MiB (v1 requests carry ids, never
//! payloads — the reference's 256 MiB serves base64 inserts we
//! do not have); and a request whose reply timed out is marked
//! cancelled so the UI never executes it late.
//!
//! Failure discipline: any startup failure (bind, discovery
//! write, thread spawn) is logged once and the client runs
//! without the control channel — the port must never take the
//! application down or slow its start.

use super::*;

/// One parsed, token-verified control request on its way to the
/// UI thread. The server thread parks on `reply` for the answer;
/// `cancelled` is set when it stops waiting, and the UI skips
/// cancelled requests instead of executing them late.
pub(super) struct ControlRequest {
    id: Value,
    method: String,
    params: Value,
    cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    reply: std::sync::mpsc::SyncSender<Value>,
}

/// Longest request line in bytes (newline excluded); a longer
/// one closes the connection. v1 requests are ids and names —
/// 1 MiB is generous headroom, not a payload channel.
const MAX_LINE: usize = 1 << 20;
/// Connections served at once; more are told `busy` and closed.
const MAX_CLIENTS: usize = 8;
/// Requests waiting for the UI at once; more are answered `busy`.
const QUEUE: usize = 16;
/// How long the server thread waits for the UI's answer before
/// telling the driver `timeout` (and cancelling the request).
const REPLY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
/// How long a connection may go without sending a byte.
const IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);
/// How long a reply write may block before the connection closes.
const WRITE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Open the control port and publish the discovery file. Called
/// once from App::new; None means "no control channel this
/// launch" (the reason is in the startup log).
pub(super) fn start(ctx: egui::Context) -> Option<std::sync::mpsc::Receiver<ControlRequest>> {
    let listener = match std::net::TcpListener::bind(("127.0.0.1", 0)) {
        Ok(l) => l,
        Err(e) => {
            startup_log(&format!("control port: bind failed ({e}); control channel off"));
            return None;
        }
    };
    let port = match listener.local_addr() {
        Ok(a) => a.port(),
        Err(e) => {
            startup_log(&format!("control port: no local addr ({e}); control channel off"));
            return None;
        }
    };
    let token = qimu_core::control::new_control_token();
    let disc = qimu_core::control::Discovery {
        port,
        token: token.clone(),
        pid: std::process::id(),
        app: "qimu-client".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        started_ms: qimu_core::auth::now_ms(),
    };
    if let Err(e) = qimu_core::control::write_discovery(&qimu_home(), &disc) {
        startup_log(&format!(
            "control port: discovery write failed ({e}); control channel off"
        ));
        return None;
    }
    let (tx, rx) = std::sync::mpsc::sync_channel::<ControlRequest>(QUEUE);
    let spawned = std::thread::Builder::new()
        .name("control-accept".into())
        .spawn(move || accept_loop(listener, token, tx, ctx));
    match spawned {
        Ok(_) => {
            startup_log(&format!(
                "control port listening on 127.0.0.1:{port} (discovery {})",
                qimu_core::control::Discovery::path_in(&qimu_home()).display()
            ));
            Some(rx)
        }
        Err(e) => {
            startup_log(&format!(
                "control port: accept thread failed ({e}); control channel off"
            ));
            None
        }
    }
}

fn accept_loop(
    listener: std::net::TcpListener,
    token: String,
    tx: std::sync::mpsc::SyncSender<ControlRequest>,
    ctx: egui::Context,
) {
    let active = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    for stream in listener.incoming() {
        let Ok(stream) = stream else {
            // A failed accept (e.g. descriptors exhausted) must
            // not spin a core; the DeckCraft reference backs off
            // the same way.
            std::thread::sleep(std::time::Duration::from_millis(100));
            continue;
        };
        if active.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= MAX_CLIENTS {
            active.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            let mut stream = stream;
            let _ = write_line(
                &mut stream,
                &qimu_core::control::err_reply(
                    &Value::Null,
                    "busy: too many control connections",
                ),
            );
            continue;
        }
        let slot = Slot(std::sync::Arc::clone(&active));
        let tx = tx.clone();
        let token = token.clone();
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("control-client".into())
            .spawn(move || {
                let _slot = slot;
                serve(stream, &token, &tx, &ctx);
            });
        if spawned.is_err() {
            startup_log("control port: could not start a client thread");
        }
    }
}

/// Holds one connection slot; gives it back when the client
/// thread ends, however it ends.
struct Slot(std::sync::Arc<std::sync::atomic::AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

fn write_line(stream: &mut std::net::TcpStream, v: &Value) -> std::io::Result<()> {
    use std::io::Write;
    stream.write_all(format!("{v}\n").as_bytes())
}

enum Line {
    Text(Vec<u8>),
    TooLong,
    Closed,
}

/// Read one `\n`-terminated line of at most MAX_LINE bytes
/// without buffering more than MAX_LINE + 1.
fn read_line(r: &mut impl std::io::BufRead) -> Line {
    use std::io::{BufRead, Read};
    let mut buf = Vec::new();
    let limit = (MAX_LINE as u64).saturating_add(1);
    match r.by_ref().take(limit).read_until(b'\n', &mut buf) {
        Ok(0) | Err(_) => Line::Closed,
        Ok(_) => {
            if buf.last() == Some(&b'\n') {
                buf.pop();
                Line::Text(buf)
            } else if buf.len() > MAX_LINE {
                Line::TooLong
            } else {
                // EOF inside a line: serve what arrived; the
                // next read reports Closed.
                Line::Text(buf)
            }
        }
    }
}

/// Close after the last reply so the peer can still read it:
/// closing a socket with unread input resets the connection and
/// can discard the reply already queued for the peer, so the
/// write side shuts down first and the rest is drained, briefly
/// and boundedly (the reference server's discipline).
fn close_politely(
    out: &std::net::TcpStream,
    reader: &mut std::io::BufReader<std::net::TcpStream>,
    grace: std::time::Duration,
) {
    use std::io::Read;
    if out.shutdown(std::net::Shutdown::Write).is_err() {
        return;
    }
    const MAX_DRAIN: usize = 64 << 10;
    let until = std::time::Instant::now() + grace;
    let mut sink = [0u8; 4 << 10];
    let mut drained = 0;
    while drained < MAX_DRAIN {
        let left = until.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() || reader.get_ref().set_read_timeout(Some(left)).is_err() {
            break;
        }
        match reader.read(&mut sink) {
            Ok(0) | Err(_) => break,
            Ok(n) => drained += n,
        }
    }
}

fn serve(
    stream: std::net::TcpStream,
    token: &str,
    tx: &std::sync::mpsc::SyncSender<ControlRequest>,
    ctx: &egui::Context,
) {
    if stream.set_read_timeout(Some(IDLE_TIMEOUT)).is_err()
        || stream.set_write_timeout(Some(WRITE_TIMEOUT)).is_err()
    {
        return;
    }
    let Ok(read) = stream.try_clone() else { return };
    let mut out = stream;
    let mut reader = std::io::BufReader::new(read);
    loop {
        let line = match read_line(&mut reader) {
            Line::Text(t) => t,
            Line::TooLong => {
                let _ = write_line(
                    &mut out,
                    &qimu_core::control::err_reply(
                        &Value::Null,
                        &format!("request line longer than {MAX_LINE} bytes"),
                    ),
                );
                close_politely(&out, &mut reader, WRITE_TIMEOUT);
                break;
            }
            Line::Closed => break,
        };
        if line.iter().all(|b| b.is_ascii_whitespace()) {
            continue; // blank lines carry no request
        }
        let req = match qimu_core::control::parse_request(&line, token) {
            Ok(r) => r,
            Err(qimu_core::control::ParseError::Reject(e)) => {
                let _ = write_line(&mut out, &qimu_core::control::err_reply(&Value::Null, &e));
                close_politely(&out, &mut reader, WRITE_TIMEOUT);
                break;
            }
            Err(qimu_core::control::ParseError::BadToken) => {
                let _ = write_line(
                    &mut out,
                    &qimu_core::control::err_reply(
                        &Value::Null,
                        "unauthorized: missing or wrong control token; closing the connection",
                    ),
                );
                close_politely(&out, &mut reader, WRITE_TIMEOUT);
                break;
            }
        };
        let (rtx, rrx) = std::sync::mpsc::sync_channel::<Value>(1);
        let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let creq = ControlRequest {
            id: req.id.clone(),
            method: req.method,
            params: req.params,
            cancelled: std::sync::Arc::clone(&cancelled),
            reply: rtx,
        };
        let reply = match tx.try_send(creq) {
            Ok(()) => {
                ctx.request_repaint();
                match rrx.recv_timeout(REPLY_TIMEOUT) {
                    Ok(v) => v,
                    Err(_) => {
                        // The UI did not answer in time: cancel
                        // the request so it never executes late
                        // (a queued `open` landing after the
                        // driver gave up would be a surprise
                        // navigation).
                        cancelled.store(true, std::sync::atomic::Ordering::SeqCst);
                        qimu_core::control::err_reply(&req.id, "timeout: the client did not answer")
                    }
                }
            }
            Err(std::sync::mpsc::TrySendError::Full(_)) => {
                qimu_core::control::err_reply(&req.id, "busy: too many queued requests")
            }
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => break,
        };
        if write_line(&mut out, &reply).is_err() {
            break;
        }
    }
}

impl App {
    /// Drain queued control requests at the top of the frame
    /// (bounded per frame: an `open` kicks off async reads, and
    /// a burst must not eat the frame). Runs only when the
    /// control channel is live.
    pub(super) fn drain_control_requests(&mut self) {
        let Some(mut rx) = self.control_rx.take() else {
            return;
        };
        for _ in 0..8 {
            let Ok(req) = rx.try_recv() else { break };
            if req.cancelled.load(std::sync::atomic::Ordering::SeqCst) {
                continue; // the driver already heard `timeout`
            }
            let reply = match self.control_dispatch(&req.method, &req.params) {
                Ok(result) => qimu_core::control::ok_reply(&req.id, result),
                Err(e) => qimu_core::control::err_reply(&req.id, &e),
            };
            let _ = req.reply.send(reply);
        }
        self.control_rx = Some(rx);
    }

    /// The v1 command face: read + navigation only.
    fn control_dispatch(&mut self, method: &str, params: &Value) -> Result<Value, String> {
        match method {
            "status" => Ok(self.control_status_json()),
            "list" => {
                let kind = params
                    .get("kind")
                    .and_then(Value::as_str)
                    .ok_or("list needs params.kind (index | unit | deck)")?;
                self.control_list_json(kind)
            }
            "open" => {
                let kind = params
                    .get("kind")
                    .and_then(Value::as_str)
                    .ok_or("open needs params.kind (index | unit | deck)")?;
                let id = params
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or("open needs params.id")?;
                self.control_open(kind, id)?;
                Ok(json!({
                    "opened": { "kind": kind, "id": id },
                    "page": self.control_page_json(),
                }))
            }
            other => Err(format!(
                "unknown method `{other}` (v1: status | list | open)"
            )),
        }
    }

    fn control_status_json(&self) -> Value {
        // Retire batch 2: the counts read the canonical
        // lists directly — the App-level legacy caches are
        // being deleted. The wire keys keep their names;
        // a failed read counts zero rather than failing
        // the whole status answer.
        let indexes = self.control_canonical_indexes().unwrap_or_default();
        let units = self.control_canonical_modules().unwrap_or_default();
        json!({
            "app": "qimu-client",
            "version": env!("CARGO_PKG_VERSION"),
            "pid": std::process::id(),
            "page": self.control_page_json(),
            "user": if self.user.is_some() {
                Value::String(self.username.clone())
            } else {
                Value::Null
            },
            "server": self.current_server_name,
            "counts": {
                "indexes": indexes.len(),
                "units": units.len(),
                "decks": self.showroom_live.len() + self.local_showroom.len(),
            },
        })
    }

    /// Where the user currently is: the top-level page, plus the
    /// object whose detail is on top of that page's drill stack
    /// when there is one.
    fn control_page_json(&self) -> Value {
        let page = match self.page {
            Page::Home => "home",
            Page::Showroom => "showroom",
            Page::Products => "products",
            Page::Content => "content",
            Page::Index => "index",
            Page::Trash => "trash",
            Page::Settings => "settings",
            Page::Messages => "messages",
            Page::Media => "media",
            Page::Search => "search",
            Page::Params => "params",
        };
        let detail = match self.page {
            Page::Index => self
                .index
                .canonical_selected_id
                .as_ref()
                .map(|id| json!({ "kind": "index", "id": id, "page": self.index.page_number() })),
            Page::Content => match self.content.stack.top() {
                ContentFrame::Unit(st) => {
                    Some(json!({ "kind": "unit", "id": st.unit_id }))
                }
                _ => None,
            },
            Page::Showroom => match self.showroom.stack.top() {
                SrFrame::Deck(d) => Some(json!({
                    "kind": "deck",
                    "id": s(&d.item, "id"),
                    "title": s(&d.item, "title"),
                })),
                _ => None,
            },
            _ => None,
        };
        let mut v = json!({ "page": page });
        if let Some(d) = detail {
            v["detail"] = d;
        }
        v
    }

    /// The canonical index list (id / name rows) behind
    /// the `index` kind — retire batch 2 re-sourced this
    /// face off the legacy App caches onto the canonical
    /// channel; the kind names on the wire are unchanged.
    fn control_canonical_indexes(&self) -> Result<Vec<Value>, String> {
        let v = self.call_work("GET", "/v1/module-indexes", None)?;
        Ok(v.get("indexes")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default())
    }

    /// The canonical module list behind the `unit` kind
    /// (the same re-source as above).
    fn control_canonical_modules(&self) -> Result<Vec<Value>, String> {
        let v = self.call_work("GET", "/v1/modules", None)?;
        Ok(v.get("modules")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default())
    }

    /// Object summaries for the driver's orientation — ids and
    /// names only, capped; `total` always reports the full count
    /// so a capped list is never mistaken for the whole library.
    fn control_list_json(&self, kind: &str) -> Result<Value, String> {
        const CAP: usize = 200;
        let (total, items): (usize, Vec<Value>) = match kind {
            "index" | "unit" => {
                let rows = if kind == "index" {
                    self.control_canonical_indexes()?
                } else {
                    self.control_canonical_modules()?
                };
                let total = rows.len();
                let items = rows
                    .iter()
                    .take(CAP)
                    .map(|x| json!({ "id": s(x, "id"), "name": s(x, "name") }))
                    .collect();
                (total, items)
            }
            "deck" => {
                let total = self.showroom_live.len() + self.local_showroom.len();
                let items = self
                    .showroom_live
                    .iter()
                    .map(|x| (x, "live"))
                    .chain(self.local_showroom.iter().map(|x| (x, "local")))
                    .take(CAP)
                    .map(|(x, src)| {
                        json!({ "id": s(x, "id"), "title": s(x, "title"), "source": src })
                    })
                    .collect();
                (total, items)
            }
            other => {
                return Err(format!(
                    "unknown list kind `{other}` (index | unit | deck)"
                ))
            }
        };
        Ok(json!({
            "kind": kind,
            "total": total,
            "items": items,
        }))
    }

    /// Navigate the GUI to one object's detail — the same direct
    /// page assignment the Home deep jumps use (drill stacks and
    /// frame state survive; the open itself runs the object's
    /// normal open path, async reads included).
    fn control_open(&mut self, kind: &str, id: &str) -> Result<(), String> {
        match kind {
            route if matches!(route, "index" | "20.1.3") || IndexPage::ALL.iter().any(|p| p.identity().0 == route) => {
                let page = IndexPage::ALL.into_iter().find(|p| p.identity().0 == route)
                    .unwrap_or(IndexPage::Details);
                if !self
                    .control_canonical_indexes()?
                    .iter()
                    .any(|x| s(x, "id") == id)
                {
                    return Err(format!("index not found: {id}"));
                }
                self.page = Page::Index;
                // Select the opened index as well — opening
                // the face alone left the driver on the
                // wall (retire batch 2).
                if self.index.canonical_selected_id.as_deref() != Some(id) {
                    self.index.canonical_enter_branch("main".into());
                    self.index.canonical_selected_id = Some(id.to_string());
                }
                if route == "20.1.3" {
                    self.open_history_pins();
                } else {
                    self.navigate_index_page(page);
                }
                self.open_index_face();
            }
            "unit" => {
                let found = self
                    .control_canonical_modules()?
                    .iter()
                    .any(|x| s(x, "id") == id);
                if !found {
                    return Err(format!("unit not found: {id}"));
                }
                self.page = Page::Content;
                self.open_unit_detail(id);
            }
            "deck" => {
                if self.org_shadowed.contains(&id.to_string()) {
                    return Err(format!("deck is deleted on this machine: {id}"));
                }
                let item = self
                    .showroom_live
                    .iter()
                    .chain(self.local_showroom.iter())
                    .find(|x| s(x, "id") == id)
                    .cloned()
                    .ok_or_else(|| format!("deck not found: {id}"))?;
                self.page = Page::Showroom;
                self.open_showroom_deck(&item);
            }
            other => {
                return Err(format!(
                    "unknown open kind `{other}` (index | unit | deck)"
                ))
            }
        }
        Ok(())
    }
}
