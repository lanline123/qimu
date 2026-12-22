//! Disconnect / reconnect and zero-access coverage
//! (test batch: 断网重连 + 未登录零服务器访问).
//! The knock predicate table already lives in
//! `q2_tests`; this module proves the wire-level
//! behaviour behind it with a counting stub server:
//! a tokenless worker call never opens a socket, a
//! locally-claimed write is answered in-process while
//! the server is unreachable, and a dropped connection
//! surfaces as a transport error after which the next
//! call reconnects cleanly. No sleeps: the stub
//! rendezvouses through `accept`, and "never knocked"
//! is read off a non-blocking accept queue after the
//! call has already returned.

use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;

fn stub_listener() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    (listener, url)
}

/// Drain one HTTP request head so the client is not
/// writing into a closing socket.
fn read_request_head(stream: &mut std::net::TcpStream) {
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
    let mut buf = [0u8; 4096];
    let mut seen = Vec::new();
    loop {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                seen.extend_from_slice(&buf[..n]);
                if seen.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
        }
    }
}

fn respond_json(stream: &mut std::net::TcpStream, status: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

#[test]
fn tokenless_worker_call_never_opens_a_socket() {
    let (listener, url) = stub_listener();
    let err = work_call_thread(&None, &url, None, "GET", "/v1/modules", None)
        .err()
        .expect("tokenless call must refuse");
    assert!(err.contains("未登录"), "unexpected refusal: {err}");
    // The call has returned; if it had knocked, the
    // connection would be queued for accept.
    listener.set_nonblocking(true).unwrap();
    assert!(
        listener.accept().is_err(),
        "a logged-out client must make zero server access"
    );
}

#[test]
fn claimed_write_without_local_library_never_reaches_server() {
    let (listener, url) = stub_listener();
    // Even presenting a token, a locally-claimed write
    // with no local library open is refused in-process:
    // local data must never land on the server.
    let err = work_call_thread(
        &None,
        &url,
        Some("token"),
        "POST",
        "/v1/modules",
        Some(json!({"name": "M"})),
    )
    .err()
    .expect("claimed write without local library must refuse");
    assert!(err.contains("本地库未打开"), "unexpected refusal: {err}");
    listener.set_nonblocking(true).unwrap();
    assert!(listener.accept().is_err(), "nothing may reach the server");
}

#[test]
fn local_dispatch_answers_while_server_unreachable_and_tokenless() {
    let (listener, url) = stub_listener();
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-client-fault-test-{}-{nonce}",
        std::process::id()
    ));
    let local = local_store::LocalStore::open(&root).unwrap();
    let group_id = local.default_group_id.clone();
    let local = Arc::new(local);
    // The full offline posture in one call: no login,
    // server address pointing at a stub that must stay
    // silent, and the write still lands locally.
    let answered = work_call_thread(
        &Some(local),
        &url,
        None,
        "POST",
        "/v1/modules",
        Some(json!({"name": "离线模块", "description": "", "group_id": group_id, "folder_id": ""})),
    )
    .expect("local dispatch answers offline");
    assert!(answered.get("module").is_some(), "module created: {answered}");
    listener.set_nonblocking(true).unwrap();
    assert!(
        listener.accept().is_err(),
        "offline local work makes zero server access"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn dropped_connection_errors_then_next_call_reconnects() {
    let (listener, url) = stub_listener();
    let server = std::thread::spawn(move || {
        // Connection 1: accept and drop without a byte
        // of response — the server vanished mid-call.
        let (mut first, _) = listener.accept().unwrap();
        read_request_head(&mut first);
        drop(first);
        // Connection 2: the server is back.
        let (mut second, _) = listener.accept().unwrap();
        read_request_head(&mut second);
        respond_json(
            &mut second,
            "200 OK",
            r#"{"status":"ok","name":"stub-server"}"#,
        );
        // Connection 3: session refused — must classify
        // as Unauthorized so the patrol retires the
        // token instead of knocking forever.
        let (mut third, _) = listener.accept().unwrap();
        read_request_head(&mut third);
        respond_json(&mut third, "401 Unauthorized", r#"{"error":"会话已失效"}"#);
    });

    let dropped = fetch_server_health(&url);
    assert!(dropped.is_err(), "dropped connection must surface");

    let health = fetch_server_health(&url).expect("reconnect after drop");
    assert_eq!(health_server_name(&health).unwrap(), "stub-server");

    let refused = raw_call_k(&url, Some("dead-token"), "GET", "/v1/me", None, true);
    assert!(
        matches!(refused, Err(CallFail::Unauthorized(_))),
        "401 must classify as Unauthorized"
    );
    server.join().unwrap();
}
