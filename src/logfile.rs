//! 每天一个日志文件，窗口和守护写在一起，按真实时间排列，方便和系统日志对照。

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use crate::util::{local_time, redact};

struct Log {
    dir: PathBuf,
    role: &'static str,
    day: String,
    file: Option<File>,
}

static LOG: OnceLock<Mutex<Log>> = OnceLock::new();

const KEEP_DAYS: u64 = 14;

fn today() -> String {
    let t = local_time();
    format!("{:04}{:02}{:02}", t.wYear, t.wMonth, t.wDay)
}

pub fn init(dir: &Path, role: &'static str) {
    let _ = std::fs::create_dir_all(dir);
    let _ = LOG.set(Mutex::new(Log { dir: dir.to_path_buf(), role, day: String::new(), file: None }));
    remove_old(dir);
    std::panic::set_hook(Box::new(|info| write(&t!("程序内部错误: {info}", info = info))));
}

pub fn write(message: &str) {
    let Some(log) = LOG.get() else { return };
    let mut log = match log.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let day = today();
    if log.file.is_none() || log.day != day {
        let path = log.dir.join(format!("harness-{day}.log"));
        // 追加模式由系统保证两个进程同时写也不会互相覆盖
        log.file = OpenOptions::new().create(true).append(true).open(path).ok();
        log.day = day;
    }
    let t = local_time();
    let line = format!(
        "{:02}:{:02}:{:02}.{:03} [{} {}] {}\r\n",
        t.wHour,
        t.wMinute,
        t.wSecond,
        t.wMilliseconds,
        log.role,
        std::process::id(),
        redact(message)
    );
    if let Some(file) = log.file.as_mut() {
        let _ = file.write_all(line.as_bytes());
    }
}

pub fn current_file(dir: &Path) -> PathBuf {
    dir.join(format!("harness-{}.log", today()))
}

fn remove_old(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let limit = SystemTime::now() - Duration::from_secs(KEEP_DAYS * 86400);
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let old = entry.metadata().and_then(|m| m.modified()).map(|t| t < limit).unwrap_or(false);
        if old && name.starts_with("harness-") && name.ends_with(".log") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}
