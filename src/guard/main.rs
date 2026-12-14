//! 后台守护。
//!
//! 它没有窗口，只做一件事：看管 DSH 后端。窗口程序只是它的遥控器，所以窗口被关掉或
//! 被误杀都不影响正在工作的 AI。它自己若被结束，Job 会带走后端，不会留下孤儿进程。

#![windows_subsystem = "windows"]

#[macro_use]
extern crate harness;

mod backend;
mod server;
mod startup;
mod state;
mod update;

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use harness::api::HostApi;
use harness::config::{self, Config};
use harness::paths::{mutex_name, Paths};
use harness::{i18n, locate, logfile, proc};

use backend::{port_free, Backend};
use state::{Phase, Shared};

pub enum Event {
    Ready(u32, String),
    Exited(u32, u32),
    /// `any_port` 为真时不再纠结默认端口被占。
    Restart {
        any_port: bool,
    },
    /// 停下后端，把 DSH 换成指定版本再启动。更新和退回都用它。
    Install {
        version: String,
    },
    /// 取消正在进行的更新：杀掉 npm，并把备份的旧版本换回来。
    CancelUpdate,
    Shutdown,
}

/// 一次后端运行是怎么结束的。
enum Outcome {
    Restart { any_port: bool },
    Install { version: String },
    Shutdown,
    Crashed { was_ready: bool, reason: String },
    /// 重试也没用的问题，比如没装 Node。
    Blocked { reason: String, conflict: bool },
}

struct Guard {
    paths: Paths,
    shared: Arc<Shared>,
    sender: Sender<Event>,
    events: Receiver<Event>,
}

fn main() {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let value = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(PathBuf::from);
    let Some(app_dir) = value("--app-dir") else { return };
    let window = value("--window").unwrap_or_else(|| app_dir.join("WhalePod.exe"));

    if args.first().is_some_and(|a| a == "--detach") {
        // 由一个马上退出的中间进程来启动真正的守护。这样在系统看来它不是窗口的子进程，
        // 按“结束进程树”清理窗口时不会连带杀掉它。
        let exe = std::env::current_exe().unwrap_or_default();
        let code = if proc::spawn_free(&exe, &args[1..], &app_dir).is_ok() { 0 } else { 1 };
        std::process::exit(code);
    }

    let paths = Paths::new(&app_dir);
    paths.create();
    let (settings, warning) = config::load(&paths);
    i18n::set(i18n::choose(settings.language.as_deref()));
    logfile::init(&paths.logs, t!("守护"));
    if let Some(warning) = warning {
        harness::log!("{warning}");
    }
    let Some(_only) = only_one() else {
        harness::log!("已有守护在运行，退出");
        return;
    };
    harness::log!("守护启动，版本 {}，程序目录 {}", harness::VERSION, app_dir.display());

    let (sender, events) = channel();
    let shared = Arc::new(Shared::new(app_dir, window));
    if let Err(e) = server::start(shared.clone(), sender.clone()) {
        harness::log!("无法建立与窗口的通道：{e}");
        return;
    }
    server::start_sampling(shared.clone());
    if config::load(&paths).0.check_updates {
        update::watch(shared.clone(), paths.update_record.clone());
    }
    Guard { paths, shared, sender, events }.run();
    harness::log!("守护退出");
}

/// 同一时间只能有一个守护。上一个可能正在收尾，最多等它 10 秒。
fn only_one() -> Option<windows::core::Owned<windows::Win32::Foundation::HANDLE>> {
    use windows::core::{Owned, HSTRING};
    use windows::Win32::Foundation::{WAIT_ABANDONED, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
    unsafe {
        let mutex = Owned::new(CreateMutexW(None, false, &HSTRING::from(mutex_name("Guard"))).ok()?);
        let result = WaitForSingleObject(*mutex, 10_000);
        (result == WAIT_OBJECT_0 || result == WAIT_ABANDONED).then_some(mutex)
    }
}

impl Guard {
    fn run(&self) {
        let mut generation = 0;
        let mut crashes: Vec<Instant> = Vec::new();
        let mut any_port = false;
        loop {
            generation += 1;
            let outcome = self.attempt(generation, any_port);
            if matches!(&outcome, Outcome::Crashed { .. } | Outcome::Blocked { .. }) {
                if let Some(rollback) = self.shared.lock().rollback.take() {
                    let restored = update::restore(&rollback);
                    {
                        let mut state = self.shared.lock();
                        state.phase = Phase::Starting;
                        state.previous.clear();
                        state.update_error.clear();
                        match &restored {
                            Ok(()) => state.say(&t!("新版本没有启动，已自动回退到 DSH {version}", version = rollback.old_version)),
                            Err(e) => state.say(&t!("新版本没有启动，回退失败：{e}", e = e)),
                        }
                    }
                    update::avoid(&self.paths.update_record, &rollback.new_version);
                    crashes.clear();
                    any_port = false;
                    continue;
                }
            }
            let (reason, conflict) = match outcome {
                Outcome::Shutdown => return,
                Outcome::Restart { any_port: next } => {
                    any_port |= next;
                    crashes.clear();
                    continue;
                }
                Outcome::Install { version } => {
                    self.install(&version);
                    crashes.clear();
                    continue;
                }
                Outcome::Blocked { reason, conflict } => (reason, conflict),
                Outcome::Crashed { was_ready, reason } => {
                    crashes.retain(|t| t.elapsed() < Duration::from_secs(600));
                    crashes.push(Instant::now());
                    // 跑起来之后才退出的多半是被误杀，多试几次；一启动就退出的重试两次就够了
                    if crashes.len() <= if was_ready { 5 } else { 1 } {
                        {
                            let mut state = self.shared.lock();
                            state.phase = Phase::Recovering;
                            state.recoveries += 1;
                            state.say(&t!("{reason}，正在自动恢复（第 {count} 次）", reason = reason, count = crashes.len()));
                        }
                        let pause = Duration::from_millis(300 << crashes.len().min(5));
                        match self.next(Some(pause)) {
                            Some(Event::Shutdown) => return,
                            Some(Event::Restart { any_port: next }) => any_port |= next,
                            Some(Event::Install { version }) => self.install(&version),
                            _ => {}
                        }
                        continue;
                    }
                    let tail = self.shared.lock().tail(12);
                    (t!("{reason}。\n\n最近的输出：\n{tail}", reason = reason, tail = tail), false)
                }
            };
            {
                let mut state = self.shared.lock();
                state.phase = Phase::Failed;
                state.conflict = conflict;
                state.error = reason;
                // 详情在界面上，日志里前面已经有了，只记一行结论
                let text = t!("后端没有运行：{reason}", reason = state.error.lines().next().unwrap_or_default());
                state.say(&text);
            }
            loop {
                match self.next(None) {
                    Some(Event::Shutdown) => return,
                    Some(Event::Restart { any_port: next }) => {
                        any_port |= next;
                        crashes.clear();
                        break;
                    }
                    Some(Event::Install { version }) => {
                        self.install(&version);
                        crashes.clear();
                        break;
                    }
                    _ => {}
                }
            }
        }
    }

    /// 停下后端，备份旧 DSH，后台跑 npm；期间可取消，失败/取消都换回旧版本。
    fn install(&self, version: &str) {
        let runtime = {
            let mut state = self.shared.lock();
            state.phase = Phase::Updating;
            state.updating = version.to_string();
            state.update_error.clear();
            state.launched = Instant::now();
            state.expected = Duration::from_secs(240);
            state.runtime.clone()
        };
        let Some(runtime) = runtime else {
            let mut state = self.shared.lock();
            state.updating.clear();
            state.phase = Phase::Starting;
            state.say(&t!("找不到正在使用的 DSH，无法更新"));
            return;
        };
        let from = runtime.dsh_version.clone();
        self.shared.lock().say(&t!("开始安装 DSH {version}（原来是 {from}）", version = version, from = from));
        let Some(npm) = update::Npm::find(&runtime) else {
            let mut state = self.shared.lock();
            state.updating.clear();
            state.phase = Phase::Starting;
            state.update_error = t!("DSH 不是用 npm 全局安装的，请手动更新").to_string();
            let reason = state.update_error.clone();
            state.say(&reason);
            return;
        };
        let rollback = match update::backup(&runtime, version) {
            Ok(rollback) => rollback,
            Err(e) => {
                let mut state = self.shared.lock();
                state.updating.clear();
                state.phase = Phase::Starting;
                state.update_error = e.clone();
                state.say(&t!("无法备份当前 DSH，更新没有开始：{e}", e = e));
                return;
            }
        };
        let settings = config::load(&self.paths).0;
        let registries = update::registries(settings.npm_registry.as_deref());
        self.shared.lock().say(&t!("更新源：{source}", source = registries.join(" / ")));

        let cancel = Arc::new(update::Cancel::default());
        let cancel_thread = cancel.clone();
        let (done, finished) = channel();
        let shared = self.shared.clone();
        let version_owned = version.to_string();
        let registries_owned = registries.clone();
        let dsh_dir = rollback.dsh_dir.clone();
        std::thread::spawn(move || {
            let mut last = t!("更新没有结果").to_string();
            for (index, registry) in registries_owned.iter().enumerate() {
                if cancel_thread.is_canceled() {
                    last = t!("已取消").to_string();
                    break;
                }
                if index > 0 {
                    let _ = std::fs::remove_dir_all(&dsh_dir);
                    shared.lock().say(&t!("换一个更新源重试…"));
                }
                shared.lock().say(&t!("使用 npm 源：{registry}", registry = registry));
                let result = npm.install(&version_owned, Some(registry), |line| shared.lock().say(line), &cancel_thread);
                match result {
                    Ok(()) => {
                        let _ = done.send(Ok(()));
                        return;
                    }
                    Err(_) if cancel_thread.is_canceled() => {
                        let _ = done.send(Err(t!("已取消").to_string()));
                        return;
                    }
                    Err(e) => last = e,
                }
            }
            let _ = done.send(Err(last));
        });

        let mut result = None;
        loop {
            match finished.recv_timeout(Duration::from_millis(200)) {
                Ok(value) => {
                    result = Some(value);
                    break;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    result = Some(Err(t!("更新进程退出了").into()));
                    break;
                }
            }
            while let Ok(event) = self.events.try_recv() {
                match event {
                    Event::CancelUpdate => {
                        if !cancel.is_canceled() {
                            cancel.cancel();
                            self.shared.lock().say(&t!("正在取消更新…"));
                        }
                    }
                    Event::Shutdown => cancel.cancel(),
                    _ => {}
                }
            }
        }
        let result = result.unwrap_or_else(|| Err(t!("更新没有结果").into()));
        let canceled = cancel.is_canceled();
        let mut state = self.shared.lock();
        state.updating.clear();
        state.phase = Phase::Starting;
        match result {
            Ok(()) => {
                if !rollback.dsh_dir.join("lib\\bin.js").is_file() || !rollback.dsh_dir.join("package.json").is_file() {
                    drop(state);
                    let _ = update::restore(&rollback);
                    let mut state = self.shared.lock();
                    state.phase = Phase::Starting;
                    state.update_error = t!("新版本文件不完整").to_string();
                    state.say(&t!("新版本文件不完整，已回退到 DSH {version}", version = from));
                    update::avoid(&self.paths.update_record, version);
                } else {
                    state.rollback = Some(rollback);
                    // 退回旧版之后不再提供“再退回”，避免来回倒
                    state.previous = if update::is_newer(version, &from) {
                        from
                    } else {
                        update::avoid(&self.paths.update_record, &from);
                        String::new()
                    };
                    state.update.clear();
                    state.say(&t!("DSH {version} 安装完成，正在启动验证", version = version));
                }
            }
            Err(reason) => {
                drop(state);
                let restored = update::restore(&rollback);
                let mut state = self.shared.lock();
                state.phase = Phase::Starting;
                state.previous.clear();
                state.update_error = reason.clone();
                if canceled {
                    state.say(&t!("已取消更新，回到 DSH {version}", version = from));
                } else if let Err(e) = restored {
                    state.say(&t!("{reason}；回退也没有完成：{e}", reason = reason, e = e));
                } else {
                    state.say(&t!("{reason}；已回退到 DSH {version}", reason = reason, version = from));
                    update::avoid(&self.paths.update_record, version);
                }
            }
        }
    }

    /// 启动一次后端，直到它退出或收到命令。
    fn attempt(&self, generation: u32, any_port: bool) -> Outcome {
        let (config, warning) = config::load(&self.paths);
        let workspace = config
            .workspace
            .clone()
            .filter(|dir| dir.is_dir())
            .unwrap_or_else(|| self.paths.default_workspace());
        {
            let mut state = self.shared.lock();
            if state.phase != Phase::Recovering {
                state.phase = Phase::Starting;
            }
            state.error.clear();
            state.conflict = false;
            state.note = warning.unwrap_or_default();
            state.launched = Instant::now();
            state.expected = startup::expected(&self.paths.startup_history);
            state.running = None;
            state.workspace = workspace.clone();
        }

        let runtime = match locate::locate(&config) {
            Ok(runtime) => runtime,
            Err(reason) => return Outcome::Blocked { reason, conflict: false },
        };
        self.shared.lock().runtime = Some(runtime.clone());

        let port = match self.choose_port(&config, any_port, generation) {
            Ok(port) => port,
            Err(reason) => return Outcome::Blocked { reason, conflict: true },
        };
        self.shared.lock().say(&t!(
            "启动后端：DSH {dsh}，Node {node}，端口 {port}",
            dsh = runtime.dsh_version,
            node = runtime.node_version,
            port = if port == 0 { t!("自动选择").to_string() } else { port.to_string() }
        ));
        let backend = match Backend::start(generation, &runtime, port, &workspace, &self.shared, &self.sender) {
            Ok(backend) => backend,
            Err(reason) => return Outcome::Crashed { was_ready: false, reason },
        };
        {
            let mut state = self.shared.lock();
            state.node_pid = backend.pid();
            state.job = Some(backend.job());
        }
        let outcome = self.supervise(generation, &config, &backend);
        {
            let mut state = self.shared.lock();
            state.node_pid = 0;
            state.node_memory = 0;
            state.running = None;
            state.tasks.clear();
            state.job = None;
            state.ready = None;
            if !matches!(outcome, Outcome::Crashed { .. }) {
                state.url.clear();
                state.phase = if matches!(outcome, Outcome::Shutdown) { Phase::Stopping } else { Phase::Starting };
            }
        }
        backend.stop();
        outcome
    }

    fn supervise(&self, generation: u32, config: &Config, backend: &Backend) -> Outcome {
        let deadline = Instant::now() + Duration::from_secs(config.startup_timeout_secs);
        let mut ready = false;
        loop {
            let wait = (!ready).then(|| deadline.saturating_duration_since(Instant::now()));
            match self.next(wait) {
                None => {
                    let reason = t!("{startup_timeout_secs} 秒内后端没有就绪", startup_timeout_secs = config.startup_timeout_secs);
                    return Outcome::Crashed { was_ready: false, reason };
                }
                Some(Event::Ready(id, url)) if id == generation => {
                    ready = true;
                    self.became_ready(url);
                }
                Some(Event::Exited(id, code)) if id == generation => {
                    let reason = t!("后端进程（PID {pid}）意外退出，退出码 {code}", pid = backend.pid(), code = exit_code(code));
                    return Outcome::Crashed { was_ready: ready, reason };
                }
                Some(Event::Restart { any_port }) => {
                    self.shared.lock().say(t!("按你的要求重启后端"));
                    return Outcome::Restart { any_port };
                }
                Some(Event::Install { version }) => return Outcome::Install { version },
                Some(Event::CancelUpdate) => {}
                Some(Event::Shutdown) => return Outcome::Shutdown,
                // 上一次运行留下的迟到消息
                Some(Event::Ready(..) | Event::Exited(..)) => {}
            }
        }
    }

    fn became_ready(&self, url: String) {
        let mut state = self.shared.lock();
        state.startup = state.launched.elapsed();
        state.ready = Some(Instant::now());
        state.phase = Phase::Ready;
        state.port = harness::api::split_url(&url).and_then(|(host, _)| host.rsplit(':').next()?.parse().ok()).unwrap_or(0);
        state.url = url;
        // 新版本能正常启动，更新算是成功了
        state.previous.clear();
        let rollback = state.rollback.take();
        let text = t!("后端就绪，用时 {seconds} 秒，端口 {port}", seconds = format!("{:.1}", state.startup.as_secs_f32()), port = state.port);
        state.say(&text);
        startup::record(&self.paths.startup_history, state.startup);
        drop(state);
        if let Some(rollback) = rollback {
            update::discard(&rollback);
        }
    }

    fn choose_port(&self, config: &Config, any_port: bool, generation: u32) -> Result<u16, String> {
        if config.port == 0 || any_port {
            return Ok(0);
        }
        let patience = Duration::from_millis(if generation > 1 { 2500 } else { 0 });
        if port_free(config.port, patience) {
            return Ok(config.port);
        }
        let owner = proc::port_owner(config.port).map(|pid| (pid, proc::process_name(pid).unwrap_or_else(|| t!("未知程序").into())));
        let who = owner.map(|(pid, name)| t!("{name}，PID {pid}", name = name, pid = pid)).unwrap_or_else(|| t!("未知程序").into());
        if is_dsh(config.port) {
            return Err(t!("它占用着端口 {port}（{who}），是从命令行或旧版启动器打开的。\n登录令牌只有它自己知道，所以这里没法直接接管。\n\n建议先关掉它，再点“重试”。也可以另开一个后端，但两个后端会同时使用同一份会话数据。", port = config.port, who = who));
        }
        self.shared.lock().note = t!("端口 {port} 被占用（{who}），本次自动换了一个", port = config.port, who = who);
        Ok(0)
    }

    /// 等下一个事件。等待期间每秒检查一次窗口是否还在。
    fn next(&self, timeout: Option<Duration>) -> Option<Event> {
        let deadline = timeout.map(|t| Instant::now() + t);
        loop {
            let tick = Duration::from_secs(1);
            let wait = deadline.map_or(tick, |d| d.saturating_duration_since(Instant::now()).min(tick));
            match self.events.recv_timeout(wait) {
                Ok(event) => return Some(event),
                Err(RecvTimeoutError::Disconnected) => return Some(Event::Shutdown),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if self.window_is_gone_for_good() {
                return Some(Event::Shutdown);
            }
            if deadline.is_some_and(|d| Instant::now() >= d) {
                return None;
            }
        }
    }

    /// 窗口没打招呼就消失了：AI 在干活就把窗口重新打开；空闲就一起退出，不在后台留东西。
    fn window_is_gone_for_good(&self) -> bool {
        const LIMIT: usize = 3;
        let (url, exe, tries) = {
            let mut state = self.shared.lock();
            let window = &mut state.window;
            if window.connections > 0 {
                return false;
            }
            window.reopened.retain(|t| t.elapsed() < Duration::from_secs(600));
            let tries = window.reopened.len();
            // 刚断开时给它一点重连时间；已经重开过的多等一会儿；超过次数后放慢到半分钟看一次
            let patience = match tries {
                // 开机后系统很忙，第一次连接要多给些时间
                0 if !window.seen => 30,
                0 => 3,
                n if n < LIMIT => 15,
                _ => 30,
            };
            if window.absent_since.elapsed() < Duration::from_secs(patience) {
                return false;
            }
            window.absent_since = Instant::now();
            let exe = window.exe.clone();
            let url = if state.phase == Phase::Ready { state.url.clone() } else { String::new() };
            (url, exe, tries)
        };
        if url.is_empty() {
            self.shared.lock().say(t!("窗口已关闭，后端还没有开始工作，一起退出"));
            return true;
        }
        let running = fresh_running(&url);
        let tasks = self.shared.lock().tasks.clone();
        if running == Some(0) && tasks.is_empty() {
            self.shared.lock().say(t!("窗口已关闭，AI 处于空闲，一起退出"));
            return true;
        }
        if tries < LIMIT {
            let mut state = self.shared.lock();
            state.window.reopened.push(Instant::now());
            state.say(t!("窗口意外消失，AI 仍在工作，正在重新打开窗口"));
            drop(state);
            if let Err(e) = proc::spawn_free(&exe, &["--recovered".into()], &self.paths.app_dir) {
                harness::log!("重新打开窗口失败：{e}");
            }
        } else if running.is_none() {
            self.shared.lock().say(t!("窗口反复消失，也无法确认 AI 状态，退出"));
            return true;
        }
        false
    }
}

/// 现问一次有几个会话在工作；问不到返回 `None`。
pub fn fresh_running(url: &str) -> Option<u32> {
    let timeout = Duration::from_millis(2500);
    let result = HostApi::connect(url, timeout).and_then(|mut api| api.running_sessions(timeout));
    result.map_err(|e| harness::log!("查询会话状态失败：{e}")).ok()
}

/// 没带令牌访问 DSH 首页会得到一句固定的提示，据此认出它。
fn is_dsh(port: u16) -> bool {
    use std::io::{Read, Write};
    let Ok(mut stream) = std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(1)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let request = format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    let mut reply = Vec::new();
    stream.write_all(request.as_bytes()).is_ok()
        && stream.take(4096).read_to_end(&mut reply).is_ok()
        && String::from_utf8_lossy(&reply).contains("dsh web authentication required")
}

/// 被强制结束时的退出码换成看得懂的说法。
fn exit_code(code: u32) -> String {
    match code {
        0xFFFF_FFFF => t!("-1（被其他程序强制结束）").into(),
        1 => t!("1（自身出错，或被其他程序强制结束）").into(),
        0xC000_013A => t!("被 Ctrl+C 或关闭窗口中断").into(),
        c if c > 0xFFFF => format!("0x{c:08X}"),
        c => c.to_string(),
    }
}
