//! 控制台上的 DeepSeek 账户：通过 DSH 的账号接口查余额。
//!
//! 余额由 DSH 用你在它“设置 → 账号”里登录的 DeepSeek 账号去开放平台查，
//! 这里只拿到查询结果，碰不到登录令牌。开放平台没有提供用量的接口，
//! 所以“消耗”是窗口按余额变化自己记的（见 `ledger.rs`）。
//! 单独一个线程：开放平台慢的时候不耽误批准通道。

use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use harness::api::{CallError, HostApi};
use serde_json::{json, Value};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// 附带一个 `Event`，用 `received` 取出。
pub const WM_APP_ACCOUNT: u32 = WM_APP + 41;

/// 窗口开着时多久查一次。
pub const ACTIVE_PACE: Duration = Duration::from_secs(300);
/// 收在托盘里时多久查一次。
pub const HIDDEN_PACE: Duration = Duration::from_secs(900);
/// 切到控制台时顺便查一下，但两次之间至少隔这么久。
const SOFT_GAP: Duration = Duration::from_secs(60);
/// 点“刷新”也至少隔这么久，免得连点。
const HARD_GAP: Duration = Duration::from_secs(3);
const CALL: Duration = Duration::from_secs(8);
/// 余额和账号信息要 DSH 去开放平台查，它自己最多等 30 秒。
const REMOTE_CALL: Duration = Duration::from_secs(35);
/// 账号信息多久重新取一次。
const PROFILE_AGE: Duration = Duration::from_secs(1800);

#[derive(Clone, Debug, PartialEq)]
pub struct Wallet {
    /// “CNY” 或 “USD”。
    pub currency: String,
    pub amount: f64,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Profile {
    /// 开放平台的账号编号，只用来区分账号，不显示。
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// DSH 里没有登录 DeepSeek 账号。
    SignedOut,
    /// DSH 没有账号功能（版本太旧，或者账号插件没启用）。
    Missing,
    /// 查不到，带原因。
    Failed(String),
    Ready {
        /// 充值余额。
        wallets: Vec<Wallet>,
        /// 赠金余额。
        bonus: Vec<Wallet>,
        profile: Option<Profile>,
    },
}

pub enum Event {
    /// 开始查了。
    Checking,
    Done(Outcome),
}

pub enum Command {
    /// 后端的网址（带令牌）和 DSH 版本；网址为空表示后端没在运行。
    Backend { url: String, version: String },
    /// 马上查一次；`force` 表示是用户点的刷新。
    Refresh { force: bool },
    Pace(Duration),
}

pub struct Account {
    sender: Sender<Command>,
}

impl Account {
    pub fn start(window: HWND) -> Account {
        let (sender, commands) = channel();
        let worker = Worker { window: window.0 as isize, commands, url: String::new(), version: String::new(), pace: ACTIVE_PACE };
        std::thread::spawn(move || worker.run());
        Account { sender }
    }

    pub fn send(&self, command: Command) {
        let _ = self.sender.send(command);
    }
}

/// # Safety
/// 只能用在 `WM_APP_ACCOUNT` 消息上，且每条只取一次。
pub unsafe fn received(lparam: LPARAM) -> Option<Event> {
    (lparam.0 != 0).then(|| *Box::from_raw(lparam.0 as *mut Event))
}

struct Worker {
    window: isize,
    commands: Receiver<Command>,
    url: String,
    version: String,
    pace: Duration,
}

/// 一次查询里出的错。
enum Trouble {
    /// 本机接口的登录失效了，重新登录再试。
    Login,
    Missing,
    Other(String),
}

impl Worker {
    fn run(mut self) {
        let mut api: Option<HostApi> = None;
        let mut profile: Option<(Profile, Instant)> = None;
        let mut last: Option<Instant> = None;
        loop {
            let wait = if self.url.is_empty() {
                None
            } else {
                Some(last.map_or(Duration::ZERO, |at| self.pace.saturating_sub(at.elapsed())))
            };
            let command = match wait {
                None => match self.commands.recv() {
                    Ok(command) => Some(command),
                    Err(_) => return,
                },
                Some(wait) if wait.is_zero() => None,
                Some(wait) => match self.commands.recv_timeout(wait) {
                    Ok(command) => Some(command),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                },
            };
            match command {
                Some(Command::Backend { url, version }) => {
                    self.version = version;
                    if url == self.url {
                        continue;
                    }
                    // 后端重启过：重新登录，马上查一次
                    self.url = url;
                    api = None;
                    last = None;
                    continue;
                }
                Some(Command::Refresh { force }) => {
                    let gap = if force { HARD_GAP } else { SOFT_GAP };
                    if self.url.is_empty() || last.is_some_and(|at| at.elapsed() < gap) {
                        continue;
                    }
                }
                Some(Command::Pace(pace)) => {
                    self.pace = pace;
                    continue;
                }
                None => {}
            }
            self.post(Event::Checking);
            let outcome = self.check(&mut api, &mut profile);
            last = Some(Instant::now());
            self.post(Event::Done(outcome));
        }
    }

    fn check(&self, api: &mut Option<HostApi>, profile: &mut Option<(Profile, Instant)>) -> Outcome {
        for attempt in 0..2 {
            if api.is_none() {
                match HostApi::connect(&self.url, CALL) {
                    Ok(connected) => *api = Some(connected),
                    Err(e) => return Outcome::Failed(t!("连不上 DSH 后端：{e}", e = e)),
                }
            }
            let Some(client) = api.as_mut() else { break };
            match self.query(client, profile) {
                Ok(outcome) => return outcome,
                Err(Trouble::Login) if attempt == 0 => *api = None,
                Err(Trouble::Login) => return Outcome::Failed(t!("DSH 后端拒绝了查询").into()),
                Err(Trouble::Missing) => return Outcome::Missing,
                Err(Trouble::Other(reason)) => return Outcome::Failed(reason),
            }
        }
        Outcome::Failed(t!("DSH 后端拒绝了查询").into())
    }

    fn query(&self, api: &mut HostApi, profile: &mut Option<(Profile, Instant)>) -> Result<Outcome, Trouble> {
        let state = api.request("account/getState", json!({}), CALL).map_err(trouble)?;
        if state["status"] == "signed-out" {
            *profile = None;
            return Ok(Outcome::SignedOut);
        }
        let client = self.client();
        let balance = api.request("account/getBalance", json!({ "client": client }), REMOTE_CALL).map_err(trouble)?;
        let (wallets, bonus) = match parse_balance(&balance) {
            Parsed::SignedOut => {
                *profile = None;
                return Ok(Outcome::SignedOut);
            }
            Parsed::Failed => return Ok(Outcome::Failed(t!("开放平台暂时查不到余额").into())),
            Parsed::Ready(wallets, bonus) => (wallets, bonus),
        };
        // 账号信息只用来区分账号和显示名字，取不到不影响余额
        if !profile.as_ref().is_some_and(|(_, at)| at.elapsed() < PROFILE_AGE) {
            if let Ok(value) = api.request("account/getProfile", json!({ "client": client }), REMOTE_CALL) {
                if let Some(found) = parse_profile(&value) {
                    *profile = Some((found, Instant::now()));
                }
            }
        }
        Ok(Outcome::Ready { wallets, bonus, profile: profile.as_ref().map(|(p, _)| p.clone()) })
    }

    /// 告诉开放平台是哪个界面在查：和 DSH 自己的网页一样，用 DSH 的版本号。
    fn client(&self) -> Value {
        let version = if self.version.is_empty() { harness::VERSION } else { self.version.as_str() };
        json!({ "version": version, "locale": "zh-CN", "timezoneOffsetSeconds": harness::util::timezone_offset() })
    }

    fn post(&self, event: Event) {
        let pointer = Box::into_raw(Box::new(event));
        let sent = unsafe { PostMessageW(Some(HWND(self.window as *mut _)), WM_APP_ACCOUNT, WPARAM(0), LPARAM(pointer as isize)) };
        if sent.is_err() {
            drop(unsafe { Box::from_raw(pointer) });
        }
    }
}

fn trouble(error: CallError) -> Trouble {
    match error {
        CallError::Status(401 | 403) => Trouble::Login,
        CallError::Status(404) => Trouble::Missing,
        CallError::Failed(code) if missing_method(&code) => Trouble::Missing,
        CallError::Failed(code) => Trouble::Other(t!("DSH 返回错误（{code}）", code = code)),
        CallError::Status(status) => Trouble::Other(t!("DSH 返回 HTTP {status}", status = status)),
        CallError::Transport(text) => Trouble::Other(text),
    }
}

/// DSH 说没有这个接口。
fn missing_method(code: &str) -> bool {
    let code = code.to_ascii_lowercase();
    ["not-found", "not_found", "notfound", "unknown-method", "no-such", "unavailable"].iter().any(|word| code.contains(word))
}

enum Parsed {
    SignedOut,
    Failed,
    Ready(Vec<Wallet>, Vec<Wallet>),
}

fn parse_balance(value: &Value) -> Parsed {
    if value.is_null() {
        return Parsed::SignedOut;
    }
    if value["status"] != "ready" {
        return Parsed::Failed;
    }
    let list = |key: &str| -> Option<Vec<Wallet>> {
        let items = value[key].as_array()?;
        items
            .iter()
            .map(|item| {
                let currency = item["currency"].as_str()?.to_string();
                let amount: f64 = item["balance"].as_str()?.trim().parse().ok()?;
                amount.is_finite().then_some(Wallet { currency, amount })
            })
            .collect()
    };
    match (list("value"), list("bonusWallets")) {
        (Some(wallets), Some(bonus)) => Parsed::Ready(wallets, bonus),
        _ => Parsed::Failed,
    }
}

fn parse_profile(value: &Value) -> Option<Profile> {
    if value["status"] != "ready" {
        return None;
    }
    let profile = &value["value"];
    let text = |key: &str| profile[key].as_str().unwrap_or_default().trim().to_string();
    Some(Profile { id: text("id"), name: text("name") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_balances() {
        let ready = json!({
            "status": "ready",
            "value": [{ "currency": "CNY", "balance": "110.25" }],
            "bonusWallets": [{ "currency": "CNY", "balance": "0E-16" }, { "currency": "USD", "balance": "1e+1" }],
        });
        match parse_balance(&ready) {
            Parsed::Ready(wallets, bonus) => {
                assert_eq!(wallets, vec![Wallet { currency: "CNY".into(), amount: 110.25 }]);
                assert_eq!(bonus[0].amount, 0.0);
                assert_eq!(bonus[1], Wallet { currency: "USD".into(), amount: 10.0 });
            }
            _ => panic!("应该读得出来"),
        }
        assert!(matches!(parse_balance(&Value::Null), Parsed::SignedOut));
        assert!(matches!(parse_balance(&json!({ "status": "failed" })), Parsed::Failed));
        let broken = json!({ "status": "ready", "value": [{ "currency": "CNY", "balance": "很多" }], "bonusWallets": [] });
        assert!(matches!(parse_balance(&broken), Parsed::Failed));
    }

    #[test]
    fn reads_profiles() {
        let ready = json!({ "status": "ready", "value": { "id": "u1", "name": "测试", "contact": "1**@x.com" } });
        assert_eq!(parse_profile(&ready), Some(Profile { id: "u1".into(), name: "测试".into() }));
        let nameless = json!({ "status": "ready", "value": { "id": null, "name": null, "contact": null } });
        assert_eq!(parse_profile(&nameless), Some(Profile::default()));
        assert_eq!(parse_profile(&json!({ "status": "failed" })), None);
    }

    #[test]
    fn tells_missing_methods_apart() {
        assert!(matches!(trouble(CallError::Status(404)), Trouble::Missing));
        assert!(matches!(trouble(CallError::Failed("method-not-found".into())), Trouble::Missing));
        assert!(matches!(trouble(CallError::Status(401)), Trouble::Login));
        assert!(matches!(trouble(CallError::Failed("storage".into())), Trouble::Other(_)));
    }
}
