//! 读取和保存设置。新的位置是数据目录里的 `config.json`；程序旁边的
//! `DeepSeekHarness.launcher.json` 是旧版的位置，还能读，升级时不用手动搬。

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use windows::core::HSTRING;
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;

use crate::paths::Paths;

#[derive(Clone, Debug)]
pub struct Config {
    pub port: u16,
    pub node_path: Option<PathBuf>,
    pub dsh_dir: Option<PathBuf>,
    /// 新会话的默认工作目录；不填就用用户目录下的 WhalePod-workspace。
    pub workspace: Option<PathBuf>,
    pub startup_timeout_secs: u64,
    /// 定时检查 DSH 有没有新版本。
    pub check_updates: bool,
    /// 界面语言。空表示跟系统走。
    pub language: Option<String>,
    /// Node.js 下载地址前缀。空表示官方 nodejs.org。
    pub node_mirror: Option<String>,
    /// npm 源。空表示 npm 官方源。
    pub npm_registry: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            port: 3080,
            node_path: None,
            dsh_dir: None,
            workspace: None,
            startup_timeout_secs: 180,
            check_updates: true,
            language: None,
            node_mirror: None,
            npm_registry: None,
        }
    }
}

/// 正在用的配置文件：优先数据目录里的新文件，找不到再用程序旁边的旧文件。
pub fn effective(paths: &Paths) -> Option<PathBuf> {
    if paths.config.is_file() {
        Some(paths.config.clone())
    } else if paths.legacy_config.is_file() {
        Some(paths.legacy_config.clone())
    } else {
        None
    }
}

/// 返回配置；文件有问题时用默认值，并带上一句给用户看的说明。
pub fn load(paths: &Paths) -> (Config, Option<String>) {
    let Some(file) = effective(paths) else {
        return (Config::default(), None);
    };
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) => return (Config::default(), Some(t!("配置文件读不出来，已用默认设置：{e}", e = e))),
    };
    parse(&text)
}

/// 把设置写回数据目录。以当前生效的那份为底，不认识的字段原样保留。
pub fn save(paths: &Paths, config: &Config) -> std::io::Result<()> {
    let mut value = effective(paths)
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|text| serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    value.insert("port".into(), json!(config.port));
    value.insert("startupTimeoutSeconds".into(), json!(config.startup_timeout_secs));
    value.insert("checkUpdates".into(), json!(config.check_updates));
    put_path(&mut value, "nodePath", config.node_path.as_deref());
    put_path(&mut value, "dshInstallDir", config.dsh_dir.as_deref());
    put_path(&mut value, "workspace", config.workspace.as_deref());
    put_text(&mut value, "nodeMirror", config.node_mirror.as_deref());
    put_text(&mut value, "npmRegistry", config.npm_registry.as_deref());
    match &config.language {
        Some(language) => value.insert("language".into(), json!(language)),
        None => value.remove("language"),
    };
    let text = serde_json::to_string_pretty(&Value::Object(value))?;
    if let Some(dir) = paths.config.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&paths.config, text)
}

fn put_path(value: &mut Map<String, Value>, key: &str, path: Option<&Path>) {
    match path {
        Some(path) => {
            value.insert(key.into(), json!(path.to_string_lossy()));
        }
        None => {
            value.remove(key);
        }
    }
}

fn put_text(value: &mut Map<String, Value>, key: &str, text: Option<&str>) {
    match text {
        Some(text) => {
            value.insert(key.into(), json!(text));
        }
        None => {
            value.remove(key);
        }
    }
}

fn parse(text: &str) -> (Config, Option<String>) {
    let mut config = Config::default();
    let value: Value = match serde_json::from_str(text.trim_start_matches('\u{feff}')) {
        Ok(value) => value,
        Err(e) => return (config, Some(t!("配置文件格式有误，已用默认设置：{e}", e = e))),
    };
    if let Some(port) = value["port"].as_u64().and_then(|p| u16::try_from(p).ok()) {
        config.port = port;
    }
    if let Some(secs) = value["startupTimeoutSeconds"].as_u64() {
        config.startup_timeout_secs = secs.clamp(30, 900);
    }
    if let Some(on) = value["checkUpdates"].as_bool() {
        config.check_updates = on;
    }
    config.node_path = path_field(&value, "nodePath");
    config.dsh_dir = path_field(&value, "dshInstallDir");
    config.workspace = path_field(&value, "workspace");
    config.language = value["language"].as_str().map(str::to_string).filter(|text| !text.is_empty());
    config.node_mirror = value["nodeMirror"].as_str().map(str::to_string).filter(|text| !text.is_empty());
    config.npm_registry = value["npmRegistry"].as_str().map(str::to_string).filter(|text| !text.is_empty());
    (config, None)
}

fn path_field(value: &Value, key: &str) -> Option<PathBuf> {
    let text = value[key].as_str()?.trim();
    if text.is_empty() {
        return None;
    }
    Some(PathBuf::from(expand(text)))
}

fn expand(text: &str) -> String {
    let source = HSTRING::from(text);
    let mut buffer = vec![0u16; 4096];
    let length = unsafe { ExpandEnvironmentStringsW(&source, Some(&mut buffer)) } as usize;
    if length == 0 || length > buffer.len() {
        return text.to_string();
    }
    String::from_utf16_lossy(&buffer[..length - 1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_fields_keep_defaults() {
        let (config, warning) = parse("\u{feff}{\"port\": 4000, \"nodePath\": null, \"frontendMode\": \"dedicated\"}");
        assert!(warning.is_none());
        assert_eq!(config.port, 4000);
        assert_eq!(config.node_path, None);
        assert_eq!(config.language, None);
    }

    #[test]
    fn broken_file_is_reported() {
        let (config, warning) = parse("{ port: }");
        assert_eq!(config.port, 3080);
        assert!(warning.unwrap().contains("格式有误"));
    }

    #[test]
    fn expands_variables() {
        std::env::set_var("HARNESS_TEST_DIR", "D:\\x");
        assert_eq!(expand("%HARNESS_TEST_DIR%\\node.exe"), "D:\\x\\node.exe");
    }
}
