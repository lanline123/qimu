//! Local control channel protocol (client control port, user
//! ruling 2026-12-05, modelled on DeckCraft's `--control` port):
//! the running GUI client listens on 127.0.0.1 for JSON-lines
//! requests and qimu-cli's `connect` group drives it. One request
//! per line, one reply per line.
//!
//! Wire shapes:
//!   request: {"id": <any>, "token": "<hex>", "method": "<name>", "params": {...}}
//!   reply:   {"id": <echo>, "ok": true,  "result": {...}}
//!          | {"id": <echo>, "ok": false, "error": "<why>"}
//!
//! The loopback bind alone is NOT an authenticator — any local
//! process can open a socket — so every request must carry the
//! per-launch token the client publishes in its discovery file
//! (see [`Discovery`]). A request with a missing or wrong token
//! is refused and its connection closed. (DeckCraft's original
//! control port has no token; that is the one deliberate
//! divergence from the reference.)
//!
//! v1 methods are read + navigation only — writes stay on the
//! CLI's library face and in the GUI itself:
//!   status           -> client state + current page
//!   list {kind}      -> object summaries, kind = index|unit|deck
//!   open {kind, id}  -> navigate the GUI to the object's detail

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// The discovery file's name inside the client's data root
/// (the client's `qimu_home()`, the CLI's alike).
pub const DISCOVERY_FILE: &str = "control.json";

/// What the client publishes at startup so a local driver can
/// find the control port: where it listens, the token every
/// request must carry, and which process owns it. The token is
/// minted fresh on every launch, so a discovery file left behind
/// by a dead client authenticates nothing (nothing listens, and
/// the next launch replaces the file).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Discovery {
    pub port: u16,
    pub token: String,
    pub pid: u32,
    pub app: String,
    pub version: String,
    pub started_ms: i64,
}

impl Discovery {
    pub fn path_in(dir: &Path) -> PathBuf {
        dir.join(DISCOVERY_FILE)
    }
}

/// Publish the discovery file (write-then-rename, so a reader
/// never observes a half-written file).
pub fn write_discovery(dir: &Path, d: &Discovery) -> std::io::Result<()> {
    let body = serde_json::to_string(d)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let tmp = dir.join("control.json.tmp");
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, Discovery::path_in(dir))
}

/// Read the discovery file; None when it is missing or unreadable
/// (the client is not running, or has not published yet).
pub fn read_discovery(dir: &Path) -> Option<Discovery> {
    let text = std::fs::read_to_string(Discovery::path_in(dir)).ok()?;
    serde_json::from_str(&text).ok()
}

/// A fresh per-launch control token (256-bit hex, the session
/// token's generator — unguessable and unenumerable).
pub fn new_control_token() -> String {
    crate::auth::new_token()
}

/// Length-checked, non-short-circuiting token comparison: the
/// token is a per-launch secret, and a byte-at-a-time early exit
/// would leak it through timing to another local process.
pub fn token_matches(expected: &str, given: &str) -> bool {
    let (a, b) = (expected.as_bytes(), given.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for i in 0..a.len() {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

/// One parsed, token-verified control request.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub id: Value,
    pub method: String,
    pub params: Value,
}

/// Why a request line did not become a [`Request`].
#[derive(Clone, Debug, PartialEq)]
pub enum ParseError {
    /// Not a control request at all (bad UTF-8 / bad JSON / not
    /// an object / no string `method`): the server answers once
    /// with this message and closes the connection, so nothing
    /// sent after it on that connection runs.
    Reject(String),
    /// A well-formed request whose token is missing or wrong:
    /// refused, and the connection closed — a driver holding a
    /// stale token (an earlier launch's file) must reconnect
    /// through a fresh discovery read, not retry lines.
    BadToken,
}

/// Parse and authenticate one request line against the launch
/// token. The token is checked before the request is handed
/// anywhere near the application.
pub fn parse_request(line: &[u8], expected_token: &str) -> Result<Request, ParseError> {
    let text = std::str::from_utf8(line).map_err(|_| {
        ParseError::Reject("not a control request (invalid UTF-8); closing the connection".into())
    })?;
    let text = text.trim();
    let msg: Value = serde_json::from_str(text).map_err(|e| {
        ParseError::Reject(format!(
            "bad JSON ({e}); expected one JSON request object per line; closing the connection"
        ))
    })?;
    let obj = msg.as_object().ok_or_else(|| {
        ParseError::Reject(
            "not a control request (expected a JSON object); closing the connection".into(),
        )
    })?;
    let method = obj.get("method").and_then(Value::as_str).ok_or_else(|| {
        ParseError::Reject(
            "not a control request (missing string `method`); closing the connection".into(),
        )
    })?;
    let given = obj.get("token").and_then(Value::as_str).unwrap_or("");
    if !token_matches(expected_token, given) {
        return Err(ParseError::BadToken);
    }
    Ok(Request {
        id: obj.get("id").cloned().unwrap_or(Value::Null),
        method: method.to_string(),
        params: obj.get("params").cloned().unwrap_or_else(|| json!({})),
    })
}

/// The success reply envelope (the request's `id` echoed back).
pub fn ok_reply(id: &Value, result: Value) -> Value {
    json!({ "id": id, "ok": true, "result": result })
}

/// The failure reply envelope.
pub fn err_reply(id: &Value, error: &str) -> Value {
    json!({ "id": id, "ok": false, "error": error })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn token_matches_only_the_exact_token() {
        assert!(token_matches(TOKEN, TOKEN));
        assert!(!token_matches(TOKEN, ""));
        assert!(!token_matches(TOKEN, "abc"));
        // Same length, one byte off.
        let mut wrong = TOKEN.to_string();
        wrong.replace_range(0..1, "1");
        assert!(!token_matches(TOKEN, &wrong));
        // A prefix of the token is not the token.
        assert!(!token_matches(TOKEN, &TOKEN[..32]));
    }

    #[test]
    fn parse_request_accepts_a_well_formed_line() {
        let line = format!(
            r#"{{"id": 7, "token": "{TOKEN}", "method": "open", "params": {{"kind": "index", "id": "i1"}}}}"#
        );
        let req = parse_request(line.as_bytes(), TOKEN).expect("well-formed request");
        assert_eq!(req.id, json!(7));
        assert_eq!(req.method, "open");
        assert_eq!(req.params, json!({ "kind": "index", "id": "i1" }));
    }

    #[test]
    fn parse_request_defaults_params_and_id() {
        let line = format!(r#"{{"token": "{TOKEN}", "method": "status"}}"#);
        let req = parse_request(line.as_bytes(), TOKEN).expect("minimal request");
        assert_eq!(req.id, Value::Null);
        assert_eq!(req.params, json!({}));
    }

    #[test]
    fn parse_request_refuses_a_wrong_or_missing_token() {
        let wrong = format!(r#"{{"token": "{}", "method": "status"}}"#, "0".repeat(64));
        assert_eq!(
            parse_request(wrong.as_bytes(), TOKEN),
            Err(ParseError::BadToken)
        );
        let missing = r#"{"method": "status"}"#;
        assert_eq!(
            parse_request(missing.as_bytes(), TOKEN),
            Err(ParseError::BadToken)
        );
    }

    #[test]
    fn parse_request_rejects_non_requests() {
        for line in [
            "GET / HTTP/1.1",
            "not json at all",
            "[1, 2, 3]",
            r#"{"params": {}}"#,
            r#"{"method": 42}"#,
        ] {
            match parse_request(line.as_bytes(), TOKEN) {
                Err(ParseError::Reject(_)) => {}
                other => panic!("line {line:?} must be rejected, got {other:?}"),
            }
        }
        // Invalid UTF-8 is a reject, not a panic.
        assert!(matches!(
            parse_request(&[0xff, 0xfe, b'\n'], TOKEN),
            Err(ParseError::Reject(_))
        ));
    }

    #[test]
    fn replies_carry_the_envelope() {
        let ok = ok_reply(&json!(3), json!({ "page": "index" }));
        assert_eq!(ok["id"], json!(3));
        assert_eq!(ok["ok"], json!(true));
        assert_eq!(ok["result"]["page"], json!("index"));
        let err = err_reply(&Value::Null, "boom");
        assert_eq!(err["ok"], json!(false));
        assert_eq!(err["error"], json!("boom"));
    }

    #[test]
    fn discovery_round_trips_through_the_file() {
        let dir = std::env::temp_dir().join(format!("qimu-control-test-{}", crate::auth::new_id("t")));
        std::fs::create_dir_all(&dir).expect("temp dir");
        // Nothing published yet reads as "not running".
        assert_eq!(read_discovery(&dir), None);
        let d = Discovery {
            port: 49152,
            token: TOKEN.to_string(),
            pid: 1234,
            app: "qimu-client".to_string(),
            version: "0.1.0".to_string(),
            started_ms: 1_700_000_000_000,
        };
        write_discovery(&dir, &d).expect("write discovery");
        assert_eq!(read_discovery(&dir), Some(d));
        // A corrupt file reads as absent, never as a half-discovery.
        std::fs::write(Discovery::path_in(&dir), "{oops").expect("corrupt the file");
        assert_eq!(read_discovery(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn control_tokens_are_fresh_and_full_length() {
        let a = new_control_token();
        let b = new_control_token();
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
        assert!(token_matches(&a, &a));
    }
}
