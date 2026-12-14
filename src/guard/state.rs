//! 守护掌握的全部状态。窗口每次来问，就原样回一份。

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use harness::locate::Runtime;
use harness::proc::Job;
use harness::util::redact;
use serde_json::{json, Value};

use crate::update::Rollback;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Starting,
    Ready,
    Recovering,
    Updating,
    Failed,
    Stopping,
}

impl Phase {
    fn name(self) -> &'static str {
        match self {
            Phase::Starting => "starting",
            Phase::Ready => "ready",
            Phase::Recovering => "recovering",
            Phase::Updating => "updating",
            Phase::Failed => "failed",
            Phase::Stopping => "stopping",
        }
    }
}

const LOG_LINES: usize = 500;

pub struct State {
    pub phase: Phase,
    pub error: String,
    /// 另一个 DSH 占着端口，等用户决定。
    pub conflict: bool,
    pub note: String,
    pub url: String,
    pub port: u16,
    pub node_pid: u32,
    pub node_memory: u64,
    pub runtime: Option<Runtime>,
    pub workspace: PathBuf,
    pub launched: Instant,
    pub ready: Option<Instant>,
    pub startup: Duration,
    pub expected: Duration,
    pub recoveries: u32,
    /// 正在工作的会话数；`None` 表示还不知道。
    pub running: Option<u32>,
    /// AI 放在后台、仍在消耗 CPU 的程序，例如 ffmpeg.exe。
    pub tasks: Vec<String>,
    /// 后端和它启动的所有程序。
    pub job: Option<Arc<Job>>,
    /// 可以更新到的版本；空表示已是最新或还没查到。
    pub update: String,
    /// 正在安装的版本。
    pub updating: String,
    pub update_error: String,
    /// 刚更新完、新版还没证明能用时，记着可以退回的旧版本。
    pub previous: String,
    /// 更新时旧的 DSH 包备份；新版正常启动后删除，启动失败则换回来。
    pub rollback: Option<Rollback>,
    pub window: Window,
    log: VecDeque<String>,
    log_next: u64,
}

/// 窗口的连接情况，用来判断它是不是被误杀了。
pub struct Window {
    pub connections: u32,
    /// 窗口有没有连上来过。
    pub seen: bool,
    /// 最后一个窗口断开的时刻；刚启动、窗口还没连上时是守护自己的启动时刻。
    pub absent_since: Instant,
    pub exe: PathBuf,
    pub reopened: Vec<Instant>,
}

pub struct Shared(Mutex<State>);

impl Shared {
    pub fn new(workspace: PathBuf, window_exe: PathBuf) -> Shared {
        let now = Instant::now();
        Shared(Mutex::new(State {
            phase: Phase::Starting,
            error: String::new(),
            conflict: false,
            note: String::new(),
            url: String::new(),
            port: 0,
            node_pid: 0,
            node_memory: 0,
            runtime: None,
            workspace,
            launched: now,
            ready: None,
            startup: Duration::ZERO,
            expected: Duration::ZERO,
            recoveries: 0,
            running: None,
            tasks: Vec::new(),
            job: None,
            update: String::new(),
            updating: String::new(),
            update_error: String::new(),
            previous: String::new(),
            rollback: None,
            window: Window { connections: 0, seen: false, absent_since: now, exe: window_exe, reopened: Vec::new() },
            log: VecDeque::new(),
            log_next: 0,
        }))
    }

    pub fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl State {
    /// 记一行给控制台面板看的日志，同时写进日志文件。
    pub fn say(&mut self, line: &str) {
        harness::log!("{line}");
        let t = harness::util::local_time();
        self.log.push_back(format!("{:02}:{:02}:{:02}  {}", t.wHour, t.wMinute, t.wSecond, redact(line)));
        self.log_next += 1;
        while self.log.len() > LOG_LINES {
            self.log.pop_front();
        }
    }

    /// 最近几行后端输出，启动失败时给用户看。
    pub fn tail(&self, lines: usize) -> String {
        let skip = self.log.len().saturating_sub(lines);
        self.log.iter().skip(skip).cloned().collect::<Vec<_>>().join("\n")
    }

    pub fn to_json(&self, log_since: u64) -> Value {
        let first = self.log_next - self.log.len() as u64;
        let skip = log_since.clamp(first, self.log_next) - first;
        let runtime = self.runtime.as_ref();
        json!({
            "guardPid": std::process::id(),
            "phase": self.phase.name(),
            "error": self.error,
            "conflict": self.conflict,
            "note": self.note,
            "url": self.url,
            "port": self.port,
            "nodePid": self.node_pid,
            "nodeMemory": self.node_memory,
            "nodeVersion": runtime.map(|r| r.node_version.as_str()).unwrap_or_default(),
            "dshVersion": runtime.map(|r| r.dsh_version.as_str()).unwrap_or_default(),
            "workspace": self.workspace.to_string_lossy(),
            "elapsedMs": self.launched.elapsed().as_millis() as u64,
            "expectedMs": self.expected.as_millis() as u64,
            "startupMs": self.startup.as_millis() as u64,
            "uptimeSecs": self.ready.map(|t| t.elapsed().as_secs()).unwrap_or_default(),
            "recoveries": self.recoveries,
            "running": self.running,
            "tasks": self.tasks,
            "update": self.update,
            "updating": self.updating,
            "updateError": self.update_error,
            "previous": self.previous,
            "log": self.log.iter().skip(skip as usize).collect::<Vec<_>>(),
            "logNext": self.log_next,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_is_sent_once_and_never_leaks_the_token() {
        let shared = Shared::new(PathBuf::from("C:\\w"), PathBuf::from("w.exe"));
        let mut state = shared.lock();
        state.say("dsh web: http://127.0.0.1:3080/?token=secret");
        state.say("第二行");
        let first = state.to_json(0);
        assert_eq!(first["log"].as_array().unwrap().len(), 2);
        assert!(!first["log"].to_string().contains("secret"));
        let next = first["logNext"].as_u64().unwrap();
        assert_eq!(state.to_json(next)["log"].as_array().unwrap().len(), 0);
        for i in 0..LOG_LINES {
            state.say(&format!("行 {i}"));
        }
        // 窗口落后太多时，从还留着的第一行开始补
        assert_eq!(state.to_json(next)["log"].as_array().unwrap().len(), LOG_LINES);
        assert!(state.tail(1).ends_with(&format!("行 {}", LOG_LINES - 1)));
    }
}
