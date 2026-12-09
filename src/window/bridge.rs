//! 控制台接进 DSH 的批准通道。
//!
//! 以“能回答”的身份连上后端的事件通道后，DSH 会把每个批准请求同时发给所有连着的前端
//! （网页和这里），谁先回答算谁的；别处先答了，后端会通知这里撤销。没有任何前端连着时，
//! 请求会一直挂着等人回答。这里只把请求转给窗口，什么时候弹窗由窗口决定。
//! 顺带定时取会话列表，给控制台显示正在运行的任务。

use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use harness::api::HostApi;
use harness::ws::{Received, Socket};
use serde_json::{json, Value};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// 附带一个 `Event`，用 `received` 取出。
pub const WM_APP_BRIDGE: u32 = WM_APP + 40;

const TIMEOUT: Duration = Duration::from_secs(5);
const STREAM: &str = "events";

pub struct Approval {
    pub event_id: String,
    pub session_id: String,
    pub tool: String,
    pub reason: String,
    /// 要批准的具体内容：命令、文件路径或网址。批准请求本身不带，从会话记录里按调用编号查；查不到为空。
    pub input: String,
    /// AI 对这次调用的说明，比如“列出当前目录的文件”；没有为空。
    pub purpose: String,
}

pub struct Question {
    pub event_id: String,
    pub session_id: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub id: String,
    pub title: String,
    pub running: bool,
    pub cwd: String,
    /// 最后活动时间，毫秒。
    pub updated: u64,
    /// 子任务（子代理）的会话，列表里不单独显示。
    pub child: bool,
}

pub enum Event {
    Connected,
    Disconnected,
    Approval(Approval),
    Question(Question),
    /// 别处已经回答，或者请求被取消了。
    Cancelled(String),
    Sessions(Vec<Session>),
    /// 回答送出去了；出错时带原因。
    Answered { event_id: String, error: Option<String> },
}

pub enum Command {
    /// 后端的网址（带令牌）；变了就重连。空表示后端没在运行。
    Url(String),
    Answer { event_id: String, allow: bool },
    /// 会话可能有变化，尽快重新取列表。
    Refresh,
    /// 多久取一次会话列表。
    Pace(Duration),
}

pub struct Bridge {
    sender: Sender<Command>,
}

impl Bridge {
    pub fn start(window: HWND) -> Bridge {
        let (sender, commands) = channel();
        let worker = Worker { window: window.0 as isize, commands, url: String::new(), pace: Duration::from_secs(4) };
        std::thread::spawn(move || worker.run());
        Bridge { sender }
    }

    pub fn send(&self, command: Command) {
        let _ = self.sender.send(command);
    }
}

/// # Safety
/// 只能用在 `WM_APP_BRIDGE` 消息上，且每条只取一次。
pub unsafe fn received(lparam: LPARAM) -> Option<Event> {
    (lparam.0 != 0).then(|| *Box::from_raw(lparam.0 as *mut Event))
}

enum Exit {
    /// 网址变了，换新的重连。
    Changed,
    /// 窗口要退出了。
    Quit,
}

struct Worker {
    window: isize,
    commands: Receiver<Command>,
    url: String,
    pace: Duration,
}

impl Worker {
    fn run(mut self) {
        let mut failures = 0u32;
        loop {
            if self.url.is_empty() {
                match self.commands.recv() {
                    Ok(command) => {
                        if let Some(Exit::Quit) = self.apply(command) {
                            return;
                        }
                    }
                    Err(_) => return,
                }
                continue;
            }
            match self.session() {
                Ok(Exit::Quit) => return,
                Ok(Exit::Changed) => failures = 0,
                Err(problem) => {
                    failures += 1;
                    // 只在第一次断开时记日志，后端重启期间不刷屏
                    if failures == 1 {
                        harness::log!("控制台的批准通道断开：{problem}");
                    }
                    self.post(Event::Disconnected);
                    // 等一会儿再连；期间网址变了就立刻用新的
                    let wait = Duration::from_millis(500 * failures.min(10) as u64);
                    let deadline = Instant::now() + wait;
                    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
                        match self.commands.recv_timeout(left) {
                            Ok(command) => match self.apply(command) {
                                Some(Exit::Quit) => return,
                                Some(Exit::Changed) => break,
                                None => {}
                            },
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
                            Err(_) => return,
                        }
                    }
                }
            }
        }
    }

    /// 没连着时收到的命令。
    fn apply(&mut self, command: Command) -> Option<Exit> {
        match command {
            Command::Url(url) if url != self.url => {
                self.url = url;
                Some(Exit::Changed)
            }
            Command::Answer { event_id, .. } => {
                self.post(Event::Answered { event_id, error: Some(t!("和后端的连接断开了").into()) });
                None
            }
            Command::Pace(pace) => {
                self.pace = pace;
                None
            }
            _ => None,
        }
    }

    fn session(&mut self) -> Result<Exit, String> {
        let url = self.url.clone();
        let mut api = HostApi::answerer(&url, TIMEOUT)?;
        let mut socket = Socket::connect(api.host(), "/api/remote.mux", api.cookie(), TIMEOUT).map_err(|e| e.to_string())?;
        let open = json!({ "type": "open", "streamId": STREAM, "endpoint": "$events", "payload": { "args": {} } });
        socket.send_text(&open.to_string()).map_err(|e| e.to_string())?;
        let mut client = String::new();
        let mut listed: Option<Instant> = None;
        let mut dirty = true;
        loop {
            loop {
                let command = match self.commands.try_recv() {
                    Ok(command) => command,
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    // 窗口没了
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => return Ok(Exit::Quit),
                };
                match command {
                    Command::Url(new) if new != url => {
                        self.url = new;
                        return Ok(Exit::Changed);
                    }
                    Command::Url(_) => {}
                    Command::Answer { event_id, allow } => {
                        let error = answer(&mut api, &client, &event_id, allow).err();
                        self.post(Event::Answered { event_id, error });
                    }
                    Command::Refresh => dirty = true,
                    Command::Pace(pace) => self.pace = pace,
                }
            }
            let due = listed.is_none_or(|at| at.elapsed() >= self.pace || (dirty && at.elapsed() >= Duration::from_millis(600)));
            if due {
                // 会话列表取不到不算断线，下次再试
                if let Ok(items) = api.sessions(TIMEOUT) {
                    self.post(Event::Sessions(items.iter().map(session).collect()));
                }
                listed = Some(Instant::now());
                dirty = false;
            }
            let text = match socket.receive(Duration::from_millis(200)) {
                Ok(Some(Received::Text(text))) => text,
                Ok(Some(Received::Closed)) => return Err(t!("后端关闭了连接").into()),
                Ok(None) => continue,
                Err(e) => return Err(e.to_string()),
            };
            let frame: Value = serde_json::from_str(&text).map_err(|_| t!("收到的消息不是 JSON").to_string())?;
            match frame["type"].as_str() {
                Some("item") => {}
                Some("error") => return Err(t!("事件通道出错：{reason}", reason = frame["error"]["code"].as_str().unwrap_or(t!("未知原因")))),
                _ => return Err(t!("事件通道结束了").into()),
            }
            let value = &frame["value"];
            match value["type"].as_str() {
                Some("ready") => {
                    client = value["clientId"].as_str().unwrap_or_default().to_string();
                    self.post(Event::Connected);
                }
                Some("waterfall") => {
                    let event_id = value["eventId"].as_str().unwrap_or_default().to_string();
                    let session_id = value["agentId"].as_str().unwrap_or_default().to_string();
                    let request = &value["request"];
                    match value["event"].as_str() {
                        Some("approval/request") => {
                            let call_id = request["callId"].as_str().unwrap_or_default();
                            let arguments = if call_id.is_empty() { None } else { call_arguments(&mut api, &session_id, call_id) };
                            let (input, purpose) = arguments.as_ref().map(summarize).unwrap_or_default();
                            self.post(Event::Approval(Approval {
                                event_id,
                                session_id,
                                tool: request["toolName"].as_str().unwrap_or_default().to_string(),
                                reason: localized(&request["displayReason"]).unwrap_or_else(|| text_of(&request["reason"])),
                                input,
                                purpose,
                            }))
                        }
                        Some("user-questions/request") => {
                            let questions = request["questions"].as_array().cloned().unwrap_or_default();
                            let first = questions.first().map(|q| text_of(&q["question"])).unwrap_or_default();
                            let text = match questions.len() {
                                0 | 1 => first,
                                n => t!("{first}（共 {n} 个问题）", first = first, n = n),
                            };
                            self.post(Event::Question(Question { event_id, session_id, text }));
                        }
                        // 不认识的请求交给别的前端
                        _ => {
                            let _ = reply(&mut api, &client, &event_id, json!({ "kind": "next" }));
                        }
                    }
                }
                Some("cancel") => self.post(Event::Cancelled(value["eventId"].as_str().unwrap_or_default().to_string())),
                Some("emit") if value["event"].as_str().is_some_and(|e| e.starts_with("api-session/")) => dirty = true,
                _ => {}
            }
        }
    }

    fn post(&self, event: Event) {
        let pointer = Box::into_raw(Box::new(event));
        let sent = unsafe { PostMessageW(Some(HWND(self.window as *mut _)), WM_APP_BRIDGE, WPARAM(0), LPARAM(pointer as isize)) };
        if sent.is_err() {
            drop(unsafe { Box::from_raw(pointer) });
        }
    }
}

fn answer(api: &mut HostApi, client: &str, event_id: &str, allow: bool) -> Result<(), String> {
    let value = if allow { "allowed-once" } else { "rejected" };
    reply(api, client, event_id, json!({ "kind": "result", "value": value }))
}

fn reply(api: &mut HostApi, client: &str, event_id: &str, outcome: Value) -> Result<(), String> {
    if client.is_empty() {
        return Err(t!("还没连上批准通道").into());
    }
    let result = json!({ "clientId": client, "eventId": event_id, "outcome": outcome });
    api.call("$events/result", result, TIMEOUT).map(|_| ())
}

/// 在会话最近的记录里找这次工具调用的参数。只读记录，不会唤醒会话；找不到就算了。
fn call_arguments(api: &mut HostApi, session_id: &str, call_id: &str) -> Option<Value> {
    let request = json!({ "request": { "address": { "kind": "session", "sessionId": session_id } } });
    let page = api.call("session/events", request, Duration::from_secs(2)).ok()?;
    page["records"].as_array()?.iter().rev().find_map(|record| {
        let event = &record["event"];
        let data = &event["data"];
        (event["type"] == "tool/call" && data["callId"] == call_id).then(|| match &data["arguments"] {
            Value::String(text) => serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.clone())),
            other => other.clone(),
        })
    })
}

/// 从工具参数里挑出给人看的那一项（命令、路径、网址），以及 AI 写的用途说明。
fn summarize(arguments: &Value) -> (String, String) {
    let cut = |text: &str, limit: usize| -> String {
        let text = text.trim();
        if text.chars().count() > limit {
            text.chars().take(limit).collect::<String>() + "…"
        } else {
            text.to_string()
        }
    };
    let field = |key: &str| arguments[key].as_str().map(str::trim).filter(|t| !t.is_empty()).map(|t| cut(t, 2000));
    let purpose = field("description").map(|t| cut(&t, 120)).unwrap_or_default();
    let input = ["command", "cmd", "script", "path", "file_path", "filePath", "url"]
        .iter()
        .find_map(|key| field(key))
        .or_else(|| arguments.as_str().map(|t| cut(t, 2000)))
        .unwrap_or_else(|| {
            // 认不出来就逐项列出参数，每项只留开头
            let Some(map) = arguments.as_object() else { return String::new() };
            let lines: Vec<String> = map
                .iter()
                .filter(|(key, _)| key.as_str() != "description")
                .map(|(key, value)| match value {
                    Value::String(text) => format!("{key}: {}", cut(text, 200)),
                    other => format!("{key}: {}", cut(&other.to_string(), 200)),
                })
                .collect();
            lines.join("\n")
        });
    (input, purpose)
}

fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Object(_) => localized(value).unwrap_or_default(),
        _ => String::new(),
    }
}

/// 多语言文字里挑中文，没有就用英文。
fn localized(value: &Value) -> Option<String> {
    let map = value.as_object()?;
    let pick = |key: &str| map.get(key).and_then(Value::as_str).filter(|t| !t.is_empty()).map(str::to_string);
    pick("zh-CN")
        .or_else(|| pick("zh"))
        .or_else(|| map.iter().find(|(k, _)| k.starts_with("zh")).and_then(|(_, v)| v.as_str()).map(str::to_string))
        .or_else(|| pick("en"))
}

fn session(item: &Value) -> Session {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    let title = [&item["title"], &item["projections"]["values"]["title"]]
        .into_iter()
        .map(text)
        .find(|t| !t.trim().is_empty())
        .unwrap_or_default();
    Session {
        id: text(&item["sessionId"]),
        title,
        running: item["running"] == json!(true),
        cwd: text(&item["cwd"]),
        updated: item["updatedAt"].as_u64().unwrap_or_default(),
        child: item["origin"] == json!("subagent") || item["parentSessionId"].is_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_chinese_text() {
        assert_eq!(localized(&json!({ "en": "Run", "zh-CN": "运行" })).as_deref(), Some("运行"));
        assert_eq!(localized(&json!({ "en": "Run", "zh-Hans": "运行" })).as_deref(), Some("运行"));
        assert_eq!(localized(&json!({ "en": "Run" })).as_deref(), Some("Run"));
        assert_eq!(localized(&json!("x")), None);
    }

    #[test]
    fn reads_session_titles() {
        let item = json!({ "sessionId": "a", "running": true, "cwd": "E:\\w", "updatedAt": 5, "projections": { "values": { "title": "修复登录" } } });
        let s = session(&item);
        assert_eq!((s.id.as_str(), s.title.as_str(), s.running, s.child), ("a", "修复登录", true, false));
        let child = session(&json!({ "sessionId": "b", "origin": "subagent" }));
        assert!(child.child && child.title.is_empty());
    }

    #[test]
    fn picks_what_needs_approval() {
        let shell = json!({ "description": "列出文件", "command": " Get-ChildItem ", "sandbox_permissions": "danger-full-access" });
        assert_eq!(summarize(&shell), ("Get-ChildItem".to_string(), "列出文件".to_string()));
        let write = json!({ "path": "a.txt", "content": "很长的内容" });
        assert_eq!(summarize(&write).0, "a.txt");
        let other = json!({ "query": "天气", "limit": 3 });
        assert_eq!(summarize(&other).0, "limit: 3\nquery: 天气");
        let long = json!({ "command": "x".repeat(2100) });
        assert_eq!(summarize(&long).0.chars().count(), 2001);
        assert_eq!(summarize(&json!(null)), (String::new(), String::new()));
    }
}
