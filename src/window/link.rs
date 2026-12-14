//! 窗口这一侧与守护的连接。单独一个线程，守护没起来就把它拉起来，断了就重连。

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use harness::ipc::{self, Connection};
use harness::paths::{guard_pipe, Paths};
use harness::proc;
use serde_json::{json, Value};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::app::{ACTIVE_PACE, WM_APP_LINK, WM_APP_LINK_DONE, WM_APP_TRIMMED};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Phase {
    #[default]
    Connecting,
    Starting,
    Ready,
    Recovering,
    Updating,
    Failed,
    Stopping,
}

#[derive(Clone, Default, PartialEq)]
pub struct Snapshot {
    pub phase: Phase,
    pub error: String,
    pub conflict: bool,
    pub note: String,
    pub url: String,
    pub port: u64,
    pub guard_pid: u64,
    pub node_pid: u64,
    pub node_memory: u64,
    pub node_version: String,
    pub dsh_version: String,
    pub workspace: String,
    pub elapsed_ms: u64,
    pub expected_ms: u64,
    pub startup_ms: u64,
    pub uptime_secs: u64,
    pub recoveries: u64,
    pub running: Option<u32>,
    pub tasks: Vec<String>,
    /// 可以更新到的版本，空表示没有。
    pub update: String,
    pub updating: String,
    pub update_error: String,
    /// 新版起不来时可以退回的版本。
    pub previous: String,
    /// 收到这份状态的时刻，两次更新之间界面自己往前推时间。
    pub received: Option<Instant>,
}

impl Snapshot {
    /// 除了内存、时长这些一直在走的数字，其余都没变。
    pub fn same_state(&self, other: &Snapshot) -> bool {
        let steady = |s: &Snapshot| Snapshot { node_memory: 0, elapsed_ms: 0, uptime_secs: 0, received: None, ..s.clone() };
        steady(self) == steady(other)
    }
}

fn strings(value: &Value) -> Vec<String> {
    value.as_array().into_iter().flatten().filter_map(|v| v.as_str()).map(str::to_string).collect()
}

pub enum Command {
    Restart { any_port: bool },
    Install { version: String },
    CancelUpdate,
    Shutdown,
    /// 让后端交还暂时用不着的内存。
    Trim,
    Pace(Duration),
    /// 换了界面语言，守护的日志也跟着换。
    Lang(&'static str),
}

#[derive(Default)]
pub struct Board {
    pub snapshot: Snapshot,
    pub log: VecDeque<String>,
}

pub struct Link {
    sender: Sender<Command>,
    board: Arc<Mutex<Board>>,
}

const LOG_LINES: usize = 500;

impl Link {
    pub fn start(window: HWND, paths: Paths) -> Link {
        let (sender, commands) = channel();
        let board = Arc::new(Mutex::new(Board::default()));
        let worker = Worker { window: window.0 as isize, paths, commands, board: board.clone(), pace: ACTIVE_PACE };
        std::thread::spawn(move || worker.run());
        Link { sender, board }
    }

    pub fn send(&self, command: Command) {
        let _ = self.sender.send(command);
    }

    pub fn board(&self) -> MutexGuard<'_, Board> {
        self.board.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

struct Worker {
    window: isize,
    paths: Paths,
    commands: Receiver<Command>,
    board: Arc<Mutex<Board>>,
    pace: Duration,
}

impl Worker {
    fn run(mut self) {
        let mut losses: Vec<Instant> = Vec::new();
        loop {
            let problem = match self.reach_guard() {
                Ok(connection) => match self.converse(connection) {
                    Ok(()) => break,
                    Err(e) => {
                        harness::log!("与守护的连接断开：{e}");
                        // 上一次的守护收尾结束也会走到这里，那不算意外
                        let expected = self.board().snapshot.phase == Phase::Stopping;
                        losses.retain(|t| t.elapsed() < Duration::from_secs(600));
                        if !expected {
                            losses.push(Instant::now());
                        }
                        if losses.len() <= 5 {
                            self.publish(|s| {
                                s.phase = if expected { Phase::Connecting } else { Phase::Recovering };
                                s.node_pid = 0;
                                s.running = None;
                                s.tasks.clear();
                            });
                            continue;
                        }
                        losses.clear();
                        t!("后台服务反复被结束，已停止自动恢复。").to_string()
                    }
                },
                Err(problem) => problem,
            };
            harness::log!("{}", problem.replace('\n', " "));
            self.publish(|s| {
                s.phase = Phase::Failed;
                s.conflict = false;
                s.error = problem.clone();
            });
            // 等用户点重试或退出
            loop {
                match self.commands.recv() {
                    Ok(Command::Restart { .. } | Command::Install { .. }) => break,
                    Ok(Command::CancelUpdate) => {}
                    Ok(Command::Pace(pace)) => self.pace = pace,
                    Ok(Command::Trim) => {}
                    Ok(Command::Lang(_)) => {}
                    Ok(Command::Shutdown) | Err(_) => {
                        self.post(WM_APP_LINK_DONE, 0);
                        return;
                    }
                }
            }
            self.publish(|s| s.phase = Phase::Connecting);
        }
        self.post(WM_APP_LINK_DONE, 0);
    }

    /// 连上守护；没有就启动一个。
    fn reach_guard(&self) -> Result<Connection, String> {
        let pipe = guard_pipe();
        if let Ok(connection) = ipc::connect(&pipe) {
            return Ok(connection);
        }
        let guard = self.paths.app_dir.join("core\\dsh-guard.exe");
        if !guard.is_file() {
            return Err(t!("缺少后台程序：\n{path}\n\n请把整个文件夹一起复制，不要只拷主程序。", path = guard.display()));
        }
        let window = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("WhalePod.exe"));
        let args: Vec<OsString> =
            ["--detach".into(), "--app-dir".into(), self.paths.app_dir.clone().into(), "--window".into(), window.into()].into();
        let (_, helper) =
            proc::spawn_free(&guard, &args, &self.paths.app_dir).map_err(|e| t!("无法启动后台程序：\n{e}\n\n{path}", e = e, path = guard.display()))?;
        harness::log!("启动守护");
        // 开机后系统很忙，程序本身可能要好几秒才加载完
        let deadline = Instant::now() + Duration::from_secs(45);
        let mut failed = false;
        while Instant::now() < deadline {
            if let Ok(connection) = ipc::connect(&pipe) {
                return Ok(connection);
            }
            if !failed && proc::wait_exit(&helper, 0).is_some_and(|code| code != 0) {
                failed = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        Err(if failed { t!("后台程序启动失败。").into() } else { t!("后台程序没有响应。\n电脑可能正忙，请稍后点“重试”。").to_string() })
    }

    /// 正常对话，直到用户要求退出（返回 Ok）或连接断开。
    fn converse(&mut self, mut guard: Connection) -> io::Result<()> {
        guard.ask(&json!({ "cmd": "hello", "pid": std::process::id(), "lang": harness::i18n::current().code() }))?;
        self.board().log.clear();
        let mut since = 0;
        loop {
            let state = guard.ask(&json!({ "cmd": "state", "since": since }))?;
            since = state["logNext"].as_u64().unwrap_or(since);
            self.receive(state);
            // 启动过程中问得勤一些，一就绪就能打开页面
            let ready = self.board().snapshot.phase == Phase::Ready;
            let wait = if ready { self.pace } else { self.pace.min(Duration::from_millis(250)) };
            let mut command = match self.commands.recv_timeout(wait) {
                Ok(command) => Some(command),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => Some(Command::Shutdown),
            };
            while let Some(current) = command {
                match current {
                    Command::Restart { any_port } => {
                        guard.ask(&json!({ "cmd": "restart", "anyPort": any_port }))?;
                    }
                    Command::Install { version } => {
                        guard.ask(&json!({ "cmd": "install", "version": version }))?;
                    }
                    Command::CancelUpdate => {
                        let _ = guard.ask(&json!({ "cmd": "cancelUpdate" }));
                    }
                    Command::Trim => {
                        let reply = guard.ask(&json!({ "cmd": "trim" }))?;
                        let freed = reply["freed"].as_u64().unwrap_or_default();
                        self.post(WM_APP_TRIMMED, (freed / 1_048_576) as usize);
                    }
                    Command::Pace(pace) => self.pace = pace,
                    Command::Lang(lang) => {
                        guard.ask(&json!({ "cmd": "lang", "lang": lang }))?;
                    }
                    Command::Shutdown => {
                        guard.ask(&json!({ "cmd": "shutdown" }))?;
                        return Ok(());
                    }
                }
                command = self.commands.try_recv().ok();
            }
        }
    }

    fn receive(&self, state: Value) {
        let text = |key: &str| state[key].as_str().unwrap_or_default().to_string();
        let number = |key: &str| state[key].as_u64().unwrap_or_default();
        {
            let mut board = self.board();
            board.snapshot = Snapshot {
                phase: match state["phase"].as_str() {
                    Some("starting") => Phase::Starting,
                    Some("ready") => Phase::Ready,
                    Some("recovering") => Phase::Recovering,
                    Some("updating") => Phase::Updating,
                    Some("failed") => Phase::Failed,
                    _ => Phase::Stopping,
                },
                error: text("error"),
                conflict: state["conflict"] == json!(true),
                note: text("note"),
                url: text("url"),
                port: number("port"),
                guard_pid: number("guardPid"),
                node_pid: number("nodePid"),
                node_memory: number("nodeMemory"),
                node_version: text("nodeVersion"),
                dsh_version: text("dshVersion"),
                workspace: text("workspace"),
                elapsed_ms: number("elapsedMs"),
                expected_ms: number("expectedMs"),
                startup_ms: number("startupMs"),
                uptime_secs: number("uptimeSecs"),
                recoveries: number("recoveries"),
                running: state["running"].as_u64().map(|n| n as u32),
                tasks: strings(&state["tasks"]),
                update: text("update"),
                updating: text("updating"),
                update_error: text("updateError"),
                previous: text("previous"),
                received: Some(Instant::now()),
            };
            for line in state["log"].as_array().into_iter().flatten() {
                board.log.push_back(line.as_str().unwrap_or_default().to_string());
            }
            while board.log.len() > LOG_LINES {
                board.log.pop_front();
            }
        }
        self.post(WM_APP_LINK, 0);
    }

    fn publish(&self, change: impl FnOnce(&mut Snapshot)) {
        change(&mut self.board().snapshot);
        self.post(WM_APP_LINK, 0);
    }

    fn board(&self) -> MutexGuard<'_, Board> {
        self.board.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn post(&self, message: u32, value: usize) {
        let _ = unsafe { PostMessageW(Some(HWND(self.window as *mut _)), message, WPARAM(value), LPARAM(0)) };
    }
}
