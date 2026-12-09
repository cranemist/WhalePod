//! 一次后端运行：启动 node、收集输出、优雅关闭。

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use harness::ipc::{accept, create_pipe, PrivateAccess};
use harness::locate::Runtime;
use harness::proc::{spawn_in_job, wait_exit, Child, Job};
use harness::util::strip_ansi;

use crate::state::Shared;
use crate::Event;

/// DSH 自己最多用 5 秒收尾，这里多留一点余量。
const GRACE_MS: u32 = 6500;

/// 随 node 一起加载的几行脚本：收到通知就触发 DSH 官方的 SIGTERM 退出流程。
/// Windows 没有真正的 SIGTERM，强杀又会让 DSH 来不及保存，所以绕一下。
const PRELOAD: &str = r#"import net from "node:net";
const pipe=process.env.DSH_LAUNCHER_PIPE;delete process.env.DSH_LAUNCHER_PIPE;
if(pipe){const s=net.connect(pipe);s.setEncoding("utf8");s.on("data",t=>{if(t.includes("shutdown"))process.emit("SIGTERM")});s.on("error",()=>{});s.unref()}"#;

pub struct Backend {
    child: Child,
    job: Arc<Job>,
    control: Arc<Mutex<Option<File>>>,
    control_name: String,
}

impl Backend {
    pub fn start(
        generation: u32,
        runtime: &Runtime,
        port: u16,
        workspace: &Path,
        shared: &Arc<Shared>,
        events: &Sender<Event>,
    ) -> Result<Backend, String> {
        let job = Arc::new(Job::new().map_err(|e| t!("无法创建进程组：{e}", e = e))?);
        let control_name = format!("\\\\.\\pipe\\DeepSeekHarness.Stop.{}.{generation}", std::process::id());
        let control = listen_for_backend(&control_name)?;

        let args: Vec<OsString> = [
            "--import".into(),
            OsString::from(format!("data:text/javascript,{}", percent_encode(PRELOAD))),
            runtime.entry.clone().into(),
            "--profile".into(),
            "web".into(),
            "--no-open".into(),
            "--host".into(),
            "127.0.0.1".into(),
            "--port".into(),
            port.to_string().into(),
        ]
        .into();
        let env = [("DSH_LAUNCHER", Some("1")), ("DSH_LAUNCHER_PIPE", Some(control_name.as_str())), ("DSH_WEB_URL", None)];
        harness::log!(
            "启动 node：{} {}（工作目录 {}）",
            runtime.node.display(),
            runtime.entry.display(),
            workspace.display()
        );
        let child = spawn_in_job(&runtime.node, &args, workspace, &env, &job).map_err(|e| t!("无法启动 Node：{e}", e = e))?;

        let mut backend = Backend { child, job, control, control_name };
        backend.watch(generation, shared, events).map_err(|e| t!("无法监视后端进程：{e}", e = e))?;
        Ok(backend)
    }

    pub fn pid(&self) -> u32 {
        self.child.pid
    }

    pub fn job(&self) -> Arc<Job> {
        self.job.clone()
    }

    fn watch(&mut self, generation: u32, shared: &Arc<Shared>, events: &Sender<Event>) -> std::io::Result<()> {
        for stream in [self.child.stdout.try_clone()?, self.child.stderr.try_clone()?] {
            let (shared, events) = (shared.clone(), events.clone());
            std::thread::spawn(move || {
                read_lines(stream, |line| {
                    shared.lock().say(line);
                    if let Some(url) = ready_url(line) {
                        let _ = events.send(Event::Ready(generation, url.to_string()));
                    }
                });
            });
        }
        let (process, events) = (self.child.process.try_clone()?, events.clone());
        std::thread::spawn(move || {
            let code = wait_exit(&process, u32::MAX).unwrap_or_default();
            let _ = events.send(Event::Exited(generation, code));
        });
        Ok(())
    }

    /// 先请后端自己收尾，不行再强制结束，最后清掉它留下的所有子进程。
    pub fn stop(self) {
        if wait_exit(&self.child.process, 0).is_some() {
            // 已经意外退出，只剩清理它的子进程
            self.job.terminate();
            return;
        }
        let started = Instant::now();
        let asked = match self.control.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
            Some(pipe) => pipe.write_all(b"shutdown\n").is_ok(),
            None => false,
        };
        let exited = asked && wait_exit(&self.child.process, GRACE_MS).is_some();
        harness::log!(
            "后端{}，用时 {} 毫秒",
            if exited { t!("已自行退出") } else if asked { t!("没有按时退出，强制结束") } else { t!("尚未就绪，直接结束") },
            started.elapsed().as_millis()
        );
        self.job.terminate();
        wait_exit(&self.child.process, 2000);
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        // 后端可能从没连上关闭通道，自己连一次，让等待的线程结束
        let _ = OpenOptions::new().read(true).open(&self.control_name);
    }
}

fn listen_for_backend(name: &str) -> Result<Arc<Mutex<Option<File>>>, String> {
    let fail = |e: windows::core::Error| t!("无法创建关闭通道：{e}", e = e);
    let access = PrivateAccess::new().map_err(fail)?;
    let pipe = create_pipe(name, &access, true, 1).map_err(fail)?;
    let control = Arc::new(Mutex::new(None));
    let slot = control.clone();
    std::thread::spawn(move || {
        if accept(&pipe).is_ok() {
            *slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(pipe);
        }
    });
    Ok(control)
}

pub fn read_lines(stream: impl Read, mut each: impl FnMut(&str)) {
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {
                let text = strip_ansi(&String::from_utf8_lossy(&line));
                let text = text.trim_end();
                if !text.trim().is_empty() {
                    each(text);
                }
            }
        }
    }
}

fn ready_url(line: &str) -> Option<&str> {
    let url = line.trim().strip_prefix("dsh web:")?.trim();
    (url.starts_with("http://") && url.contains("token=")).then_some(url)
}

fn percent_encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// 端口能不能用。刚重启时旧连接可能还没释放，稍等一会儿。
pub fn port_free(port: u16, patience: Duration) -> bool {
    let deadline = Instant::now() + patience;
    loop {
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_only_the_ready_line() {
        assert_eq!(ready_url("dsh web: http://127.0.0.1:3080/?token=x"), Some("http://127.0.0.1:3080/?token=x"));
        assert_eq!(ready_url("dsh web: listening on 0.0.0.0 over plain HTTP"), None);
        assert_eq!(ready_url("dsh web: opening the default browser; pass --no-open to disable"), None);
    }

    #[test]
    fn preload_survives_encoding() {
        let encoded = percent_encode(PRELOAD);
        assert!(!encoded.contains([' ', '"', '\n', '&', '%']) || encoded.contains("%22"));
        assert!(encoded.starts_with("import%20net%20from%20%22node%3Anet%22"));
    }
}
