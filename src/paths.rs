use std::path::{Path, PathBuf};

use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;

/// 所有文件位置。数据都放在 `%LOCALAPPDATA%\WhalePod`，程序目录只读。
#[derive(Clone)]
pub struct Paths {
    /// “WhalePod.exe” 所在目录。
    pub app_dir: PathBuf,
    pub data: PathBuf,
    pub logs: PathBuf,
    /// 网页数据。固定不变，草稿、布局和缩放才能保留。
    pub webview: PathBuf,
    /// 设置文件，在数据目录里。
    pub config: PathBuf,
    /// 旧版放在程序旁边的设置文件，只读来当后备。
    pub legacy_config: PathBuf,
    pub window_state: PathBuf,
    pub startup_history: PathBuf,
    pub update_record: PathBuf,
}

impl Paths {
    pub fn new(app_dir: &Path) -> Paths {
        let data = data_dir();
        Paths {
            app_dir: app_dir.to_path_buf(),
            logs: data.join("logs"),
            webview: data.join("webview"),
            config: data.join("config.json"),
            legacy_config: app_dir.join("DeepSeekHarness.launcher.json"),
            window_state: data.join("window.json"),
            startup_history: data.join("startup.json"),
            update_record: data.join("update.json"),
            data,
        }
    }

    pub fn create(&self) {
        let _ = std::fs::create_dir_all(&self.logs);
        let _ = std::fs::create_dir_all(&self.webview);
    }

    /// AI 干活的地方，和程序目录分开，免得改动壳自己的文件。
    /// 位置从用户目录算出来，不写死；没有用户目录时放到数据目录下。
    pub fn default_workspace(&self) -> PathBuf {
        let base = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(|| self.data.clone());
        let dir = base.join("WhalePod-workspace");
        let _ = std::fs::create_dir_all(&dir);
        dir
    }
}

/// 数据目录。从旧版的 DeepSeekHarness 搬过来，改名失败就继续用旧目录。
fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("DSH_HARNESS_DATA") {
        return PathBuf::from(dir);
    }
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("AppData\\Local"));
    let fresh = local.join("WhalePod");
    let old = local.join("DeepSeekHarness");
    if !fresh.exists() && old.is_dir() && std::fs::rename(&old, &fresh).is_err() {
        // 旧版可能正开着，文件被占用；这一次先继续用旧目录
        return old;
    }
    fresh
}

/// 测试时用环境变量另起一套互不相干的实例；平时为空。
fn instance_suffix() -> String {
    match std::env::var("DSH_HARNESS_INSTANCE") {
        Ok(name) if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') => format!(".{name}"),
        _ => String::new(),
    }
}

pub fn mutex_name(role: &str) -> String {
    format!("Local\\DeepSeekHarness.{role}{}", instance_suffix())
}

pub fn window_class() -> String {
    format!("DeepSeekHarnessWindow{}", instance_suffix())
}

/// 管道名是全机共享的，带上会话号，多用户同时登录时互不干扰。
pub fn guard_pipe() -> String {
    let mut session = 0u32;
    let _ = unsafe { ProcessIdToSessionId(std::process::id(), &mut session) };
    format!("\\\\.\\pipe\\DeepSeekHarness.Guard.s{session}{}", instance_suffix())
}
