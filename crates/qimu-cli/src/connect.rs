//! `qimu connect …` — drive the RUNNING GUI client through its
//! local control port (client control port, 2026-12-05, modelled
//! on DeckCraft CLI's `--connect` face). The client publishes
//! {port, token} in the data root's control.json when it starts;
//! this face reads that file, connects to 127.0.0.1:<port>, and
//! speaks the JSON-lines protocol from qimu_core::control.
//!
//! When the client is not running there is no listener: every
//! command here reports 「客户端未运行」 instead of falling back
//! to the library face — driving the live GUI and reading the
//! library on disk are different operations, and confusing them
//! would let an automation believe it steered a window it never
//! touched. The command face is read + navigation only (status /
//! list / open); writes stay on the `lib` face and in the GUI.

use qimu_core::control::{read_discovery, Discovery};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::time::Duration;

fn load_discovery() -> Result<Discovery, String> {
    let home = crate::local::qimu_home();
    read_discovery(&home).ok_or_else(|| {
        format!(
            "客户端未运行：数据目录 {} 下没有控制口发现文件（control.json）",
            home.display()
        )
    })
}

/// One request/response round trip against the control port.
/// Any transport failure reads as "the client is not running":
/// a discovery file can outlive its client (a crash leaves it
/// behind), and the connect attempt is the liveness proof.
fn call(method: &str, params: Value) -> Result<Value, String> {
    let disc = load_discovery()?;
    let addr = format!("127.0.0.1:{}", disc.port);
    let sock: std::net::SocketAddr = addr
        .parse()
        .map_err(|e| format!("控制口地址无效（{addr}）：{e}"))?;
    let mut stream = TcpStream::connect_timeout(&sock, Duration::from_secs(3))
        .map_err(|e| format!("客户端未运行：控制口 {addr} 连接失败（{e}）"))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .map_err(|e| e.to_string())?;
    let req = json!({
        "id": 1,
        "token": disc.token,
        "method": method,
        "params": params,
    });
    writeln!(stream, "{req}").map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
    let mut line = String::new();
    let n = reader.read_line(&mut line).map_err(|e| e.to_string())?;
    if n == 0 {
        return Err("客户端控制口未回复就关闭了连接".to_string());
    }
    let reply: Value = serde_json::from_str(line.trim())
        .map_err(|e| format!("控制口回复不是 JSON：{e}"))?;
    if reply.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(reply.get("result").cloned().unwrap_or(Value::Null))
    } else {
        Err(reply
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("控制口返回了未知错误")
            .to_string())
    }
}

pub fn connect_run(cmd: crate::ConnectCommand) -> Result<i32, String> {
    match cmd {
        crate::ConnectCommand::Status => {
            crate::print(&call("status", json!({}))?);
        }
        crate::ConnectCommand::List { kind } => {
            crate::print(&call("list", json!({ "kind": kind }))?);
        }
        crate::ConnectCommand::Open { kind, id } => {
            crate::print(&call("open", json!({ "kind": kind, "id": id }))?);
        }
    }
    Ok(0)
}
