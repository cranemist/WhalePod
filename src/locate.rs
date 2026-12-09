//! 找到 node.exe 和全局安装的 `@deepseek-ai/dsh`。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use windows::core::{w, HSTRING};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO};

use crate::config::Config;

type Version = (u32, u32, u32);

const MIN_NODE: Version = (24, 9, 0);

#[derive(Clone, Debug)]
pub struct Runtime {
    pub node: PathBuf,
    pub node_version: String,
    pub dsh_dir: PathBuf,
    pub dsh_version: String,
    pub entry: PathBuf,
}

pub fn locate(config: &Config) -> Result<Runtime, String> {
    let (node, node_version) = find_node(config)?;
    let dsh_dir = find_dsh(config)?;
    Ok(Runtime {
        entry: dsh_dir.join("lib\\bin.js"),
        dsh_version: package_version(&dsh_dir).unwrap_or_else(|| t!("未知版本").into()),
        node,
        node_version,
        dsh_dir,
    })
}

fn path_dirs() -> Vec<PathBuf> {
    std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default()
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn unique(paths: Vec<PathBuf>) -> impl Iterator<Item = PathBuf> {
    let mut seen = HashSet::new();
    paths.into_iter().filter(move |p| seen.insert(p.to_string_lossy().to_lowercase()))
}

fn find_node(config: &Config) -> Result<(PathBuf, String), String> {
    let mut candidates = Vec::new();
    candidates.extend(config.node_path.clone());
    candidates.extend(env_path("DSH_NODE_EXECUTABLE"));
    candidates.extend(env_path("ProgramFiles").map(|p| p.join("nodejs\\node.exe")));
    candidates.extend(path_dirs().into_iter().map(|d| d.join("node.exe")));

    let mut too_old = None;
    for path in unique(candidates).filter(|p| p.is_file()) {
        // 读不到版本号就先用，让 DSH 自己去判断
        let Some(version) = file_version(&path) else { return Ok((path, t!("未知版本").into())) };
        if version >= MIN_NODE {
            return Ok((path, format!("{}.{}.{}", version.0, version.1, version.2)));
        }
        too_old.get_or_insert((path, version));
    }
    match too_old {
        Some((path, v)) => Err(t!(
            "Node.js 版本太旧：{version}（{path}）。\n鲸舱需要 24.9 或更高版本。",
            version = format!("{}.{}.{}", v.0, v.1, v.2),
            path = path.display()
        )),
        None => Err(t!("找不到 node.exe。\n请安装 Node.js 24.9 或更高版本，或在 config.json 里填写 nodePath。").into()),
    }
}

fn find_dsh(config: &Config) -> Result<PathBuf, String> {
    const PACKAGE: &str = "node_modules\\@deepseek-ai\\dsh";
    let mut candidates = Vec::new();
    for base in config.dsh_dir.iter().cloned().chain(env_path("DSH_INSTALL_DIR")) {
        candidates.push(base.join(PACKAGE));
        candidates.push(base);
    }
    candidates.extend(env_path("APPDATA").map(|p| p.join("npm").join(PACKAGE)));
    candidates.extend(env_path("ProgramFiles").map(|p| p.join("nodejs").join(PACKAGE)));
    candidates.extend(path_dirs().into_iter().map(|d| d.join(PACKAGE)));

    unique(candidates)
        .find(|dir| dir.join("lib\\bin.js").is_file() && dir.join("package.json").is_file())
        .ok_or_else(|| {
            t!("找不到 DSH（DeepSeek Harness）。\n请确认已执行 npm install -g @deepseek-ai/dsh，或在 config.json 里填写 dshInstallDir。").into()
        })
}

fn package_version(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("package.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value["version"].as_str().map(str::to_string)
}

fn file_version(path: &Path) -> Option<Version> {
    let name = HSTRING::from(path.as_os_str());
    unsafe {
        let size = GetFileVersionInfoSizeW(&name, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&name, None, size, data.as_mut_ptr().cast()).ok()?;
        let mut block = std::ptr::null_mut();
        let mut length = 0u32;
        if !VerQueryValueW(data.as_ptr().cast(), w!("\\"), &mut block, &mut length).as_bool()
            || (length as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        let info = std::ptr::read_unaligned(block as *const VS_FIXEDFILEINFO);
        Some((info.dwFileVersionMS >> 16, info.dwFileVersionMS & 0xffff, info.dwFileVersionLS >> 16))
    }
}
