use std::cmp::Ordering;
use std::ffi::OsString;
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use harness::locate::Runtime;
use harness::proc::{spawn_in_job, wait_exit, Job};
use serde_json::{json, Value};

use crate::backend::read_lines;
use crate::state::{Phase, Shared};

const PACKAGE: &str = "@deepseek-ai/dsh";
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);
const OFFICIAL: &str = "https://registry.npmjs.org";
const MIRROR: &str = "https://registry.npmmirror.com";

#[derive(Default)]
pub struct Cancel {
    canceled: AtomicBool,
    job: Mutex<Option<Arc<Job>>>,
}

impl Cancel {
    pub fn cancel(&self) {
        self.canceled.store(true, AtomicOrdering::SeqCst);
        if let Ok(job) = self.job.lock() {
            if let Some(job) = job.as_ref() {
                job.terminate();
            }
        }
    }

    pub fn is_canceled(&self) -> bool {
        self.canceled.load(AtomicOrdering::SeqCst)
    }

    fn attach(&self, job: &Arc<Job>) {
        if let Ok(mut slot) = self.job.lock() {
            *slot = Some(job.clone());
        }
    }

    fn detach(&self) {
        if let Ok(mut slot) = self.job.lock() {
            *slot = None;
        }
    }
}

struct Detach<'a>(&'a Cancel);

impl Drop for Detach<'_> {
    fn drop(&mut self) {
        self.0.detach();
    }
}

#[derive(Clone)]
pub struct Rollback {
    pub backup: PathBuf,
    pub dsh_dir: PathBuf,
    pub old_version: String,
    pub new_version: String,
}

pub fn backup(runtime: &Runtime, new_version: &str) -> Result<Rollback, String> {
    let dsh_dir = runtime.dsh_dir.clone();
    let backup = dsh_dir.with_file_name(format!("dsh.rollback-{}-{}", safe(&runtime.dsh_version), now()));
    if backup.exists() {
        let _ = std::fs::remove_dir_all(&backup);
    }
    std::fs::rename(&dsh_dir, &backup).map_err(|e| t!("无法备份当前 DSH：{e}", e = e))?;
    Ok(Rollback { backup, dsh_dir, old_version: runtime.dsh_version.clone(), new_version: new_version.to_string() })
}

pub fn restore(rollback: &Rollback) -> Result<(), String> {
    if rollback.dsh_dir.exists() {
        let _ = std::fs::remove_dir_all(&rollback.dsh_dir);
    }
    std::fs::rename(&rollback.backup, &rollback.dsh_dir).map_err(|e| t!("无法恢复旧版 DSH：{e}", e = e))
}

pub fn discard(rollback: &Rollback) {
    let _ = std::fs::remove_dir_all(&rollback.backup);
}

fn safe(version: &str) -> String {
    version.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' { c } else { '_' }).collect()
}

pub fn registries(configured: Option<&str>) -> Vec<String> {
    let probe = |host: &str| -> Option<u128> {
        let addr = (host, 443).to_socket_addrs().ok()?.next()?;
        let started = Instant::now();
        TcpStream::connect_timeout(&addr, Duration::from_secs(2)).ok()?;
        Some(started.elapsed().as_millis())
    };
    let mut choices = vec![(probe("registry.npmjs.org"), OFFICIAL.to_string()), (probe("registry.npmmirror.com"), MIRROR.to_string())];
    choices.sort_by_key(|(ms, _)| ms.unwrap_or(u128::MAX));
    if let Some(configured) = configured {
        let mut list = vec![configured.to_string()];
        for (_, url) in choices {
            if url != configured {
                list.push(url);
            }
        }
        return list;
    }
    choices.into_iter().map(|(_, url)| url).collect()
}

pub struct Npm {
    node: PathBuf,
    cli: PathBuf,
    prefix: PathBuf,
}

impl Npm {
    pub fn find(runtime: &Runtime) -> Option<Npm> {
        let prefix = runtime.dsh_dir.ancestors().nth(3)?.to_path_buf();
        if !runtime.dsh_dir.eq(&prefix.join("node_modules\\@deepseek-ai\\dsh")) {
            return None;
        }
        let home = runtime.node.parent()?;
        let cli = [home, prefix.as_path()].iter().map(|dir| dir.join("node_modules\\npm\\bin\\npm-cli.js")).find(|p| p.is_file())?;
        Some(Npm { node: runtime.node.clone(), cli, prefix })
    }

    pub fn latest(&self) -> Result<String, String> {
        self.latest_with(None)
    }

    pub fn latest_with(&self, registry: Option<&str>) -> Result<String, String> {
        let output = self.run(&["view", PACKAGE, "dist-tags.latest"], Duration::from_secs(60), |_| {}, registry, &Cancel::default())?;
        let version = output.lines().map(str::trim).rfind(|line| parse(line).is_some());
        version.map(str::to_string).ok_or_else(|| t!("没有查到版本号").into())
    }

    pub fn install(&self, version: &str, registry: Option<&str>, each: impl FnMut(&str), cancel: &Cancel) -> Result<(), String> {
        if parse(version).is_none() {
            return Err(t!("版本号无效：{version}", version = version));
        }
        let package = format!("{PACKAGE}@{version}");
        let prefix = self.prefix.to_string_lossy();
        let args = ["install", "--global", "--prefix", &prefix, "--no-audit", "--no-fund", &package];
        self.run(&args, Duration::from_secs(30 * 60), each, registry, cancel).map(|_| ())
    }

    fn run(&self, args: &[&str], timeout: Duration, mut each: impl FnMut(&str), registry: Option<&str>, cancel: &Cancel) -> Result<String, String> {
        if cancel.is_canceled() {
            return Err(t!("已取消").into());
        }
        let fail = |e: windows::core::Error| t!("无法运行 npm：{e}", e = e);
        let job = Arc::new(Job::new().map_err(fail)?);
        let args: Vec<OsString> = std::iter::once(OsString::from(self.cli.clone()))
            .chain(args.iter().map(|arg| OsString::from(*arg)))
            .chain(registry.iter().flat_map(|registry| [OsString::from("--registry"), OsString::from(*registry)]))
            .collect();
        let child = spawn_in_job(&self.node, &args, &self.prefix, &[("NO_UPDATE_NOTIFIER", Some("1"))], job.as_ref()).map_err(fail)?;
        cancel.attach(&job);
        let _detach = Detach(cancel);
        let (sender, lines) = channel();
        let readers: [(bool, std::fs::File); 2] = [(false, child.stdout), (true, child.stderr)];
        for (is_error, stream) in readers {
            let sender = sender.clone();
            std::thread::spawn(move || {
                read_lines(stream, |line| {
                    let _ = sender.send((is_error, line.to_string()));
                })
            });
        }
        drop(sender);
        let deadline = Instant::now() + timeout;
        let (mut output, mut problems) = (String::new(), Vec::new());
        loop {
            if cancel.is_canceled() {
                job.terminate();
                let _ = wait_exit(&child.process, 5_000);
                return Err(t!("已取消").into());
            }
            match lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok((is_error, line)) => {
                    each(&line);
                    if !is_error {
                        output.push_str(&line);
                        output.push('\n');
                    } else if let Some(reason) = line.strip_prefix("npm error ") {
                        problems.push(reason.to_string());
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {
                    job.terminate();
                    return Err(t!("等待太久，已停止").into());
                }
            }
        }
        if cancel.is_canceled() {
            job.terminate();
            return Err(t!("已取消").into());
        }
        match wait_exit(&child.process, 10_000) {
            Some(0) => Ok(output),
            _ if problems.is_empty() => Err(t!("npm 没有成功，也没有说明原因").into()),
            _ => Err(explain(&problems)),
        }
    }
}

/// 把 npm 的常见错误换成看得懂的话。
fn explain(problems: &[String]) -> String {
    let all = problems.join("\n");
    let has = |codes: &[&str]| codes.iter().any(|code| all.contains(code));
    if has(&["EBUSY", "EPERM", "EACCES"]) {
        t!("DSH 的文件正被占用，请关掉其他正在运行的 DSH（比如命令行里的 dsh web）再试").into()
    } else if has(&["ENOTFOUND", "ETIMEDOUT", "ECONNRESET", "ECONNREFUSED", "EAI_AGAIN"]) {
        t!("连不上 npm 源，请检查网络").into()
    } else if has(&["E404", "ETARGET"]) {
        t!("npm 源上还下载不到这个版本，镜像可能还没同步，过几个小时再试").into()
    } else if has(&["ENOSPC"]) {
        t!("磁盘空间不足").into()
    } else {
        problems.iter().take(3).cloned().collect::<Vec<_>>().join(t!("；"))
    }
}

/// 定时看看有没有新版本，有就记到状态里，由窗口显示更新按钮。
pub fn watch(shared: Arc<Shared>, record: PathBuf) {
    std::thread::spawn(move || {
        let mut quiet = false;
        loop {
            // 等后端稳定下来再查，不和启动抢硬盘和网络
            let runtime = loop {
                std::thread::sleep(Duration::from_secs(5));
                let state = shared.lock();
                if state.phase == Phase::Ready && state.ready.is_some_and(|t| t.elapsed() > Duration::from_secs(20)) {
                    break state.runtime.clone();
                }
            };
            let Some((runtime, npm)) = runtime.and_then(|r| Npm::find(&r).map(|npm| (r, npm))) else {
                harness::log!("DSH 不是用 npm 全局安装的，不检查更新");
                return;
            };
            let pause = match recent(&record).map_or_else(|| npm.latest(), Ok) {
                Ok(latest) => {
                    quiet = false;
                    remember(&record, &latest);
                    let mut state = shared.lock();
                    let fresh = is_newer(&latest, &runtime.dsh_version) && latest != avoided(&record);
                    if fresh && state.update != latest {
                        state.say(&t!("DSH 有新版本 {latest}（当前 {dsh_version}）", latest = latest, dsh_version = runtime.dsh_version));
                    }
                    state.update = if fresh { latest } else { String::new() };
                    CHECK_EVERY
                }
                Err(e) => {
                    if !quiet {
                        harness::log!("检查 DSH 更新失败：{e}");
                        quiet = true;
                    }
                    Duration::from_secs(3600)
                }
            };
            std::thread::sleep(pause);
        }
    });
}

fn now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// 几小时内查过就不再打扰 npm 源，反复开关程序时尤其有用。
fn recent(record: &Path) -> Option<String> {
    let value = load(record);
    let age = now().checked_sub(value["checked"].as_u64()?)?;
    (age < CHECK_EVERY.as_secs()).then(|| value["latest"].as_str().map(str::to_string))?
}

fn load(record: &Path) -> Value {
    let text = std::fs::read_to_string(record).unwrap_or_default();
    serde_json::from_str(&text).ok().filter(Value::is_object).unwrap_or_else(|| json!({}))
}

fn remember(record: &Path, latest: &str) {
    if recent(record).as_deref() != Some(latest) {
        let mut value = load(record);
        value["checked"] = json!(now());
        value["latest"] = json!(latest);
        let _ = std::fs::write(record, value.to_string());
    }
}

/// 用户从这个版本退回来过，以后不再推荐它。
pub fn avoid(record: &Path, version: &str) {
    let mut value = load(record);
    value["avoid"] = json!(version);
    let _ = std::fs::write(record, value.to_string());
}

fn avoided(record: &Path) -> String {
    load(record)["avoid"].as_str().unwrap_or_default().to_string()
}

type Version<'a> = ([u64; 3], Vec<&'a str>);

fn parse(text: &str) -> Option<Version<'_>> {
    let text = text.split('+').next()?;
    let (core, pre) = text.split_once('-').map_or((text, None), |(core, pre)| (core, Some(pre)));
    let mut numbers = core.split('.').map(|part| part.parse::<u64>().ok());
    let version = [numbers.next()??, numbers.next()??, numbers.next()??];
    if numbers.next().is_some() || pre.is_some_and(|p| p.split('.').any(str::is_empty)) {
        return None;
    }
    Some((version, pre.map(|p| p.split('.').collect()).unwrap_or_default()))
}

/// 按语义化版本规则比较，例如 0.2.2-rc.5 < 0.2.2 < 0.2.3-alpha.1。
pub fn is_newer(candidate: &str, current: &str) -> bool {
    let (Some((a, a_pre)), Some((b, b_pre))) = (parse(candidate), parse(current)) else { return false };
    let order = a.cmp(&b).then_with(|| match (a_pre.is_empty(), b_pre.is_empty()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => compare_pre(&a_pre, &b_pre),
    });
    order == Ordering::Greater
}

fn compare_pre(a: &[&str], b: &[&str]) -> Ordering {
    for (x, y) in a.iter().zip(b) {
        let order = match (x.parse::<u64>(), y.parse::<u64>()) {
            (Ok(x), Ok(y)) => x.cmp(&y),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => x.cmp(y),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    a.len().cmp(&b.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions_like_npm() {
        for (new, old) in [
            ("0.2.2", "0.2.2-rc.5"),
            ("0.2.2-rc.10", "0.2.2-rc.9"),
            ("0.2.3-alpha.1", "0.2.2"),
            ("0.2.2-rc.1", "0.2.2-alpha.3"),
            ("1.0.0-rc.1.1", "1.0.0-rc.1"),
            ("0.10.0", "0.9.9"),
        ] {
            assert!(is_newer(new, old), "{new} 应当比 {old} 新");
            assert!(!is_newer(old, new), "{old} 不应比 {new} 新");
        }
        assert!(!is_newer("0.2.2-rc.5", "0.2.2-rc.5"));
        assert!(!is_newer("latest", "0.2.2"));
        assert!(!is_newer("0.2.3", "未知版本"));
    }

    #[test]
    fn rejects_anything_that_is_not_a_version() {
        for text in ["", "1.2", "1.2.3.4", "1.2.x", "1.2.3-", "1.2.3 --force", "file:..\\x"] {
            assert!(parse(text).is_none(), "{text}");
        }
        assert!(parse("1.2.3-rc.5+build.7").is_some());
    }

    #[test]
    fn explains_common_failures() {
        let line = |text: &str| vec![text.to_string()];
        assert!(explain(&line("code EBUSY")).contains("占用"));
        assert!(explain(&line("code ENOTFOUND")).contains("网络"));
        assert!(explain(&line("code E404")).contains("同步"));
        assert_eq!(explain(&line("code EWEIRD")), "code EWEIRD");
    }

    #[test]
    fn remembers_the_version_to_avoid() {
        let file = std::env::temp_dir().join(format!("harness-update-{}.json", std::process::id()));
        avoid(&file, "1.2.0");
        remember(&file, "1.2.0");
        assert_eq!(recent(&file).as_deref(), Some("1.2.0"));
        remember(&file, "1.3.0");
        assert_eq!((recent(&file).as_deref(), avoided(&file).as_str()), (Some("1.3.0"), "1.2.0"));
        std::fs::write(&file, "坏掉的内容").unwrap();
        assert_eq!((recent(&file), avoided(&file)), (None, String::new()));
        std::fs::remove_file(&file).unwrap();
    }
}
