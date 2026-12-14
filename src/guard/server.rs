//! 回答窗口的请求，并定时采样后端的内存和工作状态。

use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

use harness::api::HostApi;
use harness::ipc::{accept, create_pipe, Connection, PrivateAccess};
use harness::{i18n, paths, proc};
use serde_json::{json, Value};
use windows::Win32::System::Pipes::PIPE_UNLIMITED_INSTANCES;

use crate::state::{Phase, Shared};
use crate::{fresh_running, Event};

pub fn start(shared: Arc<Shared>, sender: Sender<Event>) -> windows::core::Result<()> {
    let name = paths::guard_pipe();
    let access = PrivateAccess::new()?;
    let mut pipe = create_pipe(&name, &access, true, PIPE_UNLIMITED_INSTANCES)?;
    std::thread::spawn(move || loop {
        let accepted = accept(&pipe);
        // 先备好下一个实例再处理这一个，窗口随时来都连得上
        let next = loop {
            match create_pipe(&name, &access, false, PIPE_UNLIMITED_INSTANCES) {
                Ok(next) => break next,
                Err(e) => {
                    harness::log!("无法创建管道实例：{e}");
                    std::thread::sleep(Duration::from_millis(500));
                }
            }
        };
        let current = std::mem::replace(&mut pipe, next);
        if accepted.is_ok() {
            let (shared, sender) = (shared.clone(), sender.clone());
            std::thread::spawn(move || serve(Connection::new(current), &shared, &sender));
        }
    });
    Ok(())
}

fn serve(mut connection: Connection, shared: &Shared, sender: &Sender<Event>) {
    let mut is_window = false;
    while let Ok(Some(request)) = connection.read() {
        if request["cmd"] == "hello" && !is_window {
            is_window = true;
            let mut state = shared.lock();
            state.window.connections += 1;
            state.window.seen = true;
            drop(state);
            harness::log!("窗口已连接（PID {}）", request["pid"]);
        }
        if connection.write(&answer(&request, shared, sender)).is_err() {
            break;
        }
    }
    if is_window {
        let mut state = shared.lock();
        state.window.connections -= 1;
        state.window.absent_since = Instant::now();
        drop(state);
        harness::log!("窗口已断开");
    }
}

fn answer(request: &Value, shared: &Shared, sender: &Sender<Event>) -> Value {
    match request["cmd"].as_str() {
        Some("hello") => {
            // 窗口启动时把界面语言带过来，守护的日志和窗口用同一种语言
            set_lang(request["lang"].as_str());
            json!({ "version": harness::VERSION, "lang": i18n::current().code() })
        }
        Some("lang") => json!({ "ok": set_lang(request["lang"].as_str()) }),
        Some("state") => shared.lock().to_json(request["since"].as_u64().unwrap_or_default()),
        Some("running") => {
            let url = shared.lock().url.clone();
            let running = fresh_running(&url);
            shared.lock().running = running;
            let tasks = shared.lock().tasks.clone();
            json!({ "running": running, "tasks": tasks })
        }
        Some("restart") => {
            let any_port = request["anyPort"] == json!(true);
            json!({ "ok": sender.send(Event::Restart { any_port }).is_ok() })
        }
        Some("install") => {
            let version = request["version"].as_str().unwrap_or_default().to_string();
            json!({ "ok": sender.send(Event::Install { version }).is_ok() })
        }
        Some("cancelUpdate") => json!({ "ok": sender.send(Event::CancelUpdate).is_ok() }),
        Some("trim") => json!({ "ok": true, "freed": trim(shared) }),
        Some("shutdown") => {
            shared.lock().phase = Phase::Stopping;
            harness::log!("窗口要求全部退出");
            json!({ "ok": sender.send(Event::Shutdown).is_ok() })
        }
        _ => json!({ "ok": false }),
    }
}

fn set_lang(code: Option<&str>) -> bool {
    match code.and_then(i18n::Lang::parse) {
        Some(lang) => {
            i18n::set(lang);
            true
        }
        None => false,
    }
}

/// 让后端和它启动的程序、还有守护自己，把暂时用不着的内存交还给系统。返回大约释放了多少字节。
/// 之后真用到时系统会自动换回来，只是第一下稍慢，所以只在空闲时或用户要求时做。
fn trim(shared: &Shared) -> u64 {
    let (node, job) = {
        let state = shared.lock();
        (state.node_pid, state.job.clone())
    };
    let mut ids = job.map(|job| job.process_ids()).unwrap_or_default();
    if node != 0 && !ids.contains(&node) {
        ids.push(node);
    }
    ids.push(std::process::id());
    let before: u64 = ids.iter().map(|id| proc::memory(*id)).sum();
    for id in &ids {
        proc::trim(*id);
    }
    let after: u64 = ids.iter().map(|id| proc::memory(*id)).sum();
    if node != 0 {
        shared.lock().node_memory = proc::memory(node);
    }
    let freed = before.saturating_sub(after);
    harness::log!("压缩内存：{} 个进程，释放约 {} MB", ids.len(), freed / 1_048_576);
    freed
}

/// 后端启动的程序里，上次检查以来明显用过 CPU 的那些。
/// 常驻但闲着的（MCP 服务、空闲终端）不算，否则每次关窗口都会误报。
fn busy_programs(ids: &[u32], backend: u32, last: &mut HashMap<u32, u64>) -> Vec<String> {
    const BUSY_MS: u64 = 150;
    let now: HashMap<u32, u64> = ids.iter().filter(|id| **id != backend).filter_map(|id| Some((*id, proc::cpu_ms(*id)?))).collect();
    let mut names: Vec<String> = now
        .iter()
        .filter(|(id, cpu)| last.get(id).is_some_and(|before| cpu.saturating_sub(*before) >= BUSY_MS))
        .filter_map(|(id, _)| proc::process_name(*id))
        // node 是后端自己的命令转接程序，conhost 是系统附带的
        .filter(|name| !["node.exe", "conhost.exe"].contains(&name.to_lowercase().as_str()))
        .collect();
    names.sort();
    names.dedup();
    *last = now;
    names
}

pub fn start_sampling(shared: Arc<Shared>) {
    const STEP: Duration = Duration::from_secs(2);
    // 会话列表比内存贵得多，十秒问一次足够
    const RUNNING_EVERY: u32 = 5;
    const TASKS_EVERY: u32 = 4;
    std::thread::spawn(move || {
        let mut api: Option<(String, HostApi)> = None;
        let mut reported = false;
        let mut cpu = HashMap::new();
        for tick in 0u32.. {
            std::thread::sleep(STEP);
            let (pid, url, watched) = {
                let state = shared.lock();
                let url = if state.phase == Phase::Ready { state.url.clone() } else { String::new() };
                (state.node_pid, url, state.window.connections > 0)
            };
            if pid != 0 {
                let memory = proc::memory(pid);
                shared.lock().node_memory = memory;
            }
            if tick % TASKS_EVERY == 0 {
                let job = shared.lock().job.clone();
                let tasks = job.map(|job| busy_programs(&job.process_ids(), pid, &mut cpu)).unwrap_or_default();
                shared.lock().tasks = tasks;
            }
            if url.is_empty() || !watched || tick % RUNNING_EVERY != 0 {
                continue;
            }
            let timeout = Duration::from_secs(4);
            if api.as_ref().is_none_or(|(known, _)| *known != url) {
                api = HostApi::connect(&url, timeout).ok().map(|api| (url.clone(), api));
            }
            let result = match api.as_mut() {
                Some((_, api)) => api.running_sessions(timeout),
                None => Err(t!("无法登录本机接口").into()),
            };
            match result {
                Ok(count) => {
                    let mut state = shared.lock();
                    if state.url == url {
                        state.running = Some(count);
                    }
                    reported = false;
                }
                Err(e) => {
                    api = None;
                    shared.lock().running = None;
                    if !reported {
                        harness::log!("暂时查不到会话状态：{e}");
                        reported = true;
                    }
                }
            }
        }
    });
}
