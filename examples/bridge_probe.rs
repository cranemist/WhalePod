//! 测试用：连一个隔离的 DSH 后端，检查批准通道能不能接上。只打印消息类型，不打印令牌和对话内容。
//! 用法：cargo run --example bridge_probe -- <后端日志文件> [秒数]

use std::time::{Duration, Instant};

use harness::api::HostApi;
use harness::ws::{Received, Socket};
use serde_json::{json, Value};

fn main() {
    let log = std::env::args().nth(1).expect("需要后端日志文件");
    let seconds: u64 = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(8);
    let text = std::fs::read_to_string(&log).expect("读不到日志");
    let url = text.lines().find_map(|l| l.split("dsh web: ").nth(1)).expect("日志里还没有网址").trim().to_string();
    let timeout = Duration::from_secs(5);

    let mut api = HostApi::answerer(&url, timeout).expect("登录失败");
    println!("登录成功（能回答的身份）");
    let sessions = api.sessions(timeout).expect("会话列表失败");
    println!("会话数量 {}", sessions.len());
    if let Some(first) = sessions.first() {
        println!("会话字段 {}", shape(first));
    }

    let mut socket = Socket::connect(api.host(), "/api/remote.mux", api.cookie(), timeout).expect("WebSocket 握手失败");
    println!("WebSocket 已连接");
    socket.send_text(&json!({ "type": "open", "streamId": "events", "endpoint": "$events", "payload": { "args": {} } }).to_string()).unwrap();
    let mut client = String::new();
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < deadline {
        match socket.receive(Duration::from_millis(500)) {
            Ok(Some(Received::Text(text))) => {
                let frame: Value = serde_json::from_str(&text).unwrap_or_default();
                let value = &frame["value"];
                println!("收到 {} / {} {}", frame["type"], value["type"], value["event"].as_str().unwrap_or_default());
                if value["type"] == "ready" {
                    client = value["clientId"].as_str().unwrap_or_default().to_string();
                    let probe = json!({ "clientId": client, "eventId": "probe", "outcome": { "kind": "next" } });
                    match api.call("$events/result", probe, timeout) {
                        Ok(v) => println!("回答接口可用：{v}"),
                        Err(e) => println!("回答接口出错：{e}"),
                    }
                }
                if value["type"] == "waterfall" {
                    println!("  请求字段 {}", shape(&value["request"]));
                }
            }
            Ok(Some(Received::Closed)) => {
                println!("连接被关闭");
                break;
            }
            Ok(None) => {}
            Err(e) => {
                println!("出错：{e}");
                break;
            }
        }
    }
    println!("结束，clientId 长度 {}", client.len());
}

/// 只列出字段名和类型。
fn shape(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let parts: Vec<String> = map
                .iter()
                .map(|(k, v)| match v {
                    Value::Object(_) => format!("{k}:{}", shape(v)),
                    Value::Array(a) => format!("{k}:[{}]", a.len()),
                    Value::String(_) => format!("{k}:文字"),
                    Value::Number(_) => format!("{k}:数字"),
                    Value::Bool(b) => format!("{k}:{b}"),
                    Value::Null => format!("{k}:null"),
                })
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
        other => format!("{other}"),
    }
}
