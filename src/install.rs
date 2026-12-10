//! 首次运行时把 Node.js（便携版）和 DeepSeek Harness 自动装到数据目录。
//! 不写系统目录，不需要管理员权限；下载支持断点续传和重试。

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::config::Config;
use crate::i18n::{self, Lang};
use crate::locate::{self, Missing};
use crate::paths::Paths;

#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub step: usize,
    pub percent: f32,
    pub message: String,
}

const NODE_OFFICIAL: &str = "https://nodejs.org/dist";
const NODE_MIRROR: &str = "https://cdn.npmmirror.com/binaries/node";
const NPM_MIRROR: &str = "https://registry.npmmirror.com";

pub fn install(paths: &Paths, config: &Config, report: &mut dyn FnMut(Progress)) -> Result<Config, String> {
    std::fs::create_dir_all(&paths.data).map_err(|e| format!("{}：{e}", t!("无法创建数据目录")))?;
    let mut config = config.clone();
    if locate::missing(&config).is_none() {
        report(Progress { step: 4, percent: 100.0, message: t!("运行环境已经就绪").into() });
        return Ok(config);
    }

    let node = if locate::missing(&config) == Some(Missing::Node) {
        download_node(paths, &config, report)?
    } else {
        locate::node_path(&config).ok_or_else(|| t!("找不到 node.exe").to_string())?
    };
    config.node_path = Some(node.clone());

    if locate::missing(&config) == Some(Missing::Dsh) {
        let dsh = install_dsh(paths, &node, &config, report)?;
        config.dsh_dir = Some(dsh);
    }
    if locate::missing(&config).is_some() {
        return Err(t!("安装完成后仍然找不到 Node.js 或 DSH").into());
    }
    report(Progress { step: 4, percent: 100.0, message: t!("安装完成").into() });
    Ok(config)
}

fn download_node(paths: &Paths, config: &Config, report: &mut dyn FnMut(Progress)) -> Result<PathBuf, String> {
    let (first, second) = if prefer_mirror() {
        (NODE_MIRROR, NODE_OFFICIAL)
    } else {
        (NODE_OFFICIAL, NODE_MIRROR)
    };
    let base = config.node_mirror.as_deref().unwrap_or(first);
    match download_node_from(paths, base, report) {
        Ok(node) => Ok(node),
        Err(first) if config.node_mirror.is_none() => {
            // 换源前把下了一半的包删掉，免得续传到错误的文件上
            let _ = std::fs::remove_file(paths.data.join("node.zip"));
            report(Progress { step: 1, percent: 0.0, message: t!("换一个下载源继续…").into() });
            download_node_from(paths, second, report).map_err(|_| first)
        }
        Err(e) => Err(e),
    }
}

fn download_node_from(paths: &Paths, base: &str, report: &mut dyn FnMut(Progress)) -> Result<PathBuf, String> {
    let data = &paths.data;
    let index_file = data.join("node-index.json");
    report(Progress { step: 1, percent: 0.0, message: t!("正在查找 Node.js 的最新版本…").into() });
    let index_url = format!("{base}/index.json");
    run(
        "curl.exe",
        &[
            "-fsSL",
            "--retry",
            "3",
            "--retry-delay",
            "2",
            "--connect-timeout",
            "30",
            "--max-time",
            "300",
            "-o",
            &index_file.to_string_lossy(),
            &index_url,
        ],
    )?;
    let text = std::fs::read_to_string(&index_file).map_err(|e| format!("{}：{e}", t!("读不到 Node.js 版本列表")))?;
    let index: Vec<Value> = serde_json::from_str(&text).map_err(|e| format!("{}：{e}", t!("Node.js 版本列表格式不对")))?;
    let version = pick_version(&index).ok_or_else(|| t!("找不到可以下载的 Node.js 版本").to_string())?;
    let file = format!("node-{version}-win-x64.zip");
    let url = format!("{base}/{version}/{file}");
    let zip = data.join("node.zip");

    let total = head_length(&url);
    if let Some(total) = total {
        if std::fs::metadata(&zip).map(|m| m.len()).unwrap_or(0) == total {
            report(Progress { step: 1, percent: 70.0, message: t!("Node.js 已经下载好").into() });
        } else {
            download(&url, &zip, total, report)?;
        }
    } else {
        download(&url, &zip, 0, report)?;
    }

    report(Progress { step: 2, percent: 72.0, message: t!("正在校验 Node.js 安装包…").into() });
    verify_sha(&zip, &format!("{base}/{version}/SHASUMS256.txt"), &file)?;

    report(Progress { step: 2, percent: 75.0, message: t!("正在解压 Node.js…").into() });
    let status = Command::new("tar.exe")
        .arg("-xf")
        .arg(&zip)
        .arg("-C")
        .arg(data)
        .status()
        .map_err(|e| format!("{}：{e}", t!("无法解压 Node.js")))?;
    if !status.success() {
        return Err(t!("解压 Node.js 失败").into());
    }
    let extracted = data.join(format!("node-{version}-win-x64"));
    let target = data.join("node");
    if target.exists() {
        let _ = std::fs::remove_dir_all(&target);
    }
    std::fs::rename(&extracted, &target).map_err(|e| format!("{}：{e}", t!("整理 Node.js 目录失败")))?;
    let node = target.join("node.exe");
    if !node.is_file() {
        return Err(t!("解压后找不到 node.exe").into());
    }
    let _ = std::fs::remove_file(&zip);
    let _ = std::fs::remove_file(&index_file);
    report(Progress { step: 2, percent: 80.0, message: t!("Node.js 已经装好").into() });
    Ok(node)
}

fn download(url: &str, file: &Path, total: u64, report: &mut dyn FnMut(Progress)) -> Result<(), String> {
    report(Progress { step: 1, percent: 5.0, message: t!("正在下载 Node.js…").into() });
    let mut child = Command::new("curl.exe")
        .args([
            "-L",
            "--fail",
            "--retry",
            "5",
            "--retry-delay",
            "2",
            "--retry-connrefused",
            "--connect-timeout",
            "30",
            "--max-time",
            "900",
            "-C",
            "-",
            "-o",
        ])
        .arg(file)
        .arg(url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{}：{e}", t!("无法运行 curl")))?;
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(|e| format!("{e}"))? {
            if !status.success() {
                return Err(t!("下载 Node.js 失败，请重试（会接着已下载的部分继续）").into());
            }
            break;
        }
        let got = std::fs::metadata(file).map(|m| m.len()).unwrap_or(0);
        let percent = if total > 0 { 5.0 + 65.0 * got as f32 / total as f32 } else { 5.0 };
        let message = format!("{} {:.0} MB（{:.0} 秒）", t!("正在下载 Node.js"), got as f64 / 1_048_576.0, started.elapsed().as_secs());
        report(Progress { step: 1, percent: percent.min(70.0), message });
        std::thread::sleep(Duration::from_millis(300));
    }
    Ok(())
}

fn head_length(url: &str) -> Option<u64> {
    let out = Command::new("curl.exe").args(["-sIL", "--retry", "2"]).arg(url).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines()
        .filter_map(|line| {
            let lower = line.to_ascii_lowercase();
            lower.strip_prefix("content-length:").and_then(|v| v.trim().parse::<u64>().ok())
        })
        .last()
}

fn verify_sha(zip: &Path, sums_url: &str, file: &str) -> Result<(), String> {
    let sums = zip.with_file_name("SHASUMS256.txt");
    run(
        "curl.exe",
        &[
            "-fsSL",
            "--retry",
            "3",
            "--retry-delay",
            "2",
            "--connect-timeout",
            "30",
            "--max-time",
            "300",
            "-o",
            &sums.to_string_lossy(),
            sums_url,
        ],
    )?;
    let text = std::fs::read_to_string(&sums).map_err(|e| format!("{e}"))?;
    let expected = text
        .lines()
        .find(|line| line.split_whitespace().nth(1) == Some(file))
        .and_then(|line| line.split_whitespace().next())
        .map(str::to_ascii_lowercase);
    let _ = std::fs::remove_file(&sums);
    let Some(expected) = expected else { return Err(t!("Node.js 校验文件里没有这一项").into()) };
    let actual = certutil_hash(zip).ok_or_else(|| t!("无法校验 Node.js 安装包").to_string())?;
    if actual != expected {
        let _ = std::fs::remove_file(zip);
        return Err(t!("Node.js 安装包校验不通过，已删除，请重试").into());
    }
    Ok(())
}

fn certutil_hash(file: &Path) -> Option<String> {
    let out = Command::new("certutil.exe").arg("-hashfile").arg(file).arg("SHA256").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let hash: String = line.chars().filter(|c| c.is_ascii_hexdigit()).collect();
        if hash.len() == 64 {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn pick_version(index: &[Value]) -> Option<String> {
    let mut best: Option<(String, (u64, u64, u64))> = None;
    for entry in index {
        let version = entry["version"].as_str()?;
        let files = entry["files"].as_array()?;
        if !files.iter().any(|f| f.as_str() == Some("win-x64-zip")) {
            continue;
        }
        let Some(number) = version_number(version) else { continue };
        if number < (24, 9, 0) {
            continue;
        }
        if best.as_ref().is_none_or(|(_, known)| number > *known) {
            best = Some((version.to_string(), number));
        }
    }
    best.map(|(version, _)| version)
}

fn version_number(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.trim_start_matches('v').split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    Some((major, minor, patch))
}

fn install_dsh(paths: &Paths, node: &Path, config: &Config, report: &mut dyn FnMut(Progress)) -> Result<PathBuf, String> {
    let npm = node.parent().map(|dir| dir.join("npm.cmd")).ok_or_else(|| t!("找不到 npm.cmd").to_string())?;
    if !npm.is_file() {
        return Err(t!("找不到 npm.cmd").into());
    }
    let target = paths.data.join("dsh");
    std::fs::create_dir_all(&target).map_err(|e| format!("{e}"))?;
    report(Progress { step: 3, percent: 82.0, message: t!("正在安装 DeepSeek Harness…").into() });
    let registries: Vec<Option<String>> = match &config.npm_registry {
        Some(registry) => vec![Some(registry.clone())],
        None if prefer_mirror() => vec![Some(NPM_MIRROR.to_string()), None],
        None => vec![None, Some(NPM_MIRROR.to_string())],
    };
    let mut last = String::new();
    for (index, registry) in registries.iter().enumerate() {
        if index > 0 {
            report(Progress { step: 3, percent: 82.0, message: t!("换一个 npm 源继续安装…").into() });
        }
        for attempt in 0..2 {
            match run_npm(&npm, &target, registry.as_deref(), report) {
                Ok(()) => return Ok(target),
                Err(e) => {
                    last = e;
                    if attempt == 0 {
                        report(Progress { step: 3, percent: 82.0, message: t!("安装没有成功，正在重试…").into() });
                        std::thread::sleep(Duration::from_secs(2));
                    }
                }
            }
        }
    }
    Err(if last.is_empty() { t!("安装 DeepSeek Harness 失败").to_string() } else { last })
}

fn run_npm(npm: &Path, target: &Path, registry: Option<&str>, report: &mut dyn FnMut(Progress)) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let registry = registry.map(|registry| format!(" --registry \"{registry}\"")).unwrap_or_default();
    let line = format!(
        "/c \"\"{}\" install @deepseek-ai/dsh@latest --prefix \"{}\" --no-audit --no-fund --loglevel=error{}\"",
        npm.display(),
        target.display(),
        registry
    );
    let mut child = Command::new("cmd.exe")
        .raw_arg(line)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{}：{e}", t!("无法运行 npm")))?;
    let (sender, receiver) = channel();
    for stream in [child.stdout.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>), child.stderr.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>)]
        .into_iter()
        .flatten()
    {
        let sender = sender.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                let _ = sender.send(line);
            }
        });
    }
    drop(sender);
    let started = Instant::now();
    let mut tail = String::new();
    loop {
        if started.elapsed() > Duration::from_secs(1200) {
            // npm 是 cmd.exe 的子进程，单杀 cmd 会留下孤儿；整棵树一起收掉
            let _ = Command::new("taskkill.exe")
                .args(["/T", "/F", "/PID", &child.id().to_string()])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            let _ = child.kill();
            return Err(t!("安装超时，已停止").into());
        }
        if let Some(status) = child.try_wait().map_err(|e| format!("{e}"))? {
            if !status.success() {
                return Err(format!("{}：{}", t!("安装 DeepSeek Harness 失败"), tail));
            }
            break;
        }
        while let Ok(line) = receiver.try_recv() {
            if !line.trim().is_empty() {
                tail = line.trim().to_string();
            }
        }
        let seconds = started.elapsed().as_secs();
        let percent = 82.0 + (seconds as f32 / 3.0).min(17.0);
        let message = if tail.is_empty() {
            format!("{}（{} 秒）", t!("正在安装 DeepSeek Harness…"), seconds)
        } else {
            format!("{}（{} 秒）· {}", t!("正在安装 DeepSeek Harness…"), seconds, tail)
        };
        report(Progress { step: 3, percent, message });
        std::thread::sleep(Duration::from_millis(400));
    }
    let entry = target.join("node_modules\\@deepseek-ai\\dsh\\lib\\bin.js");
    if !entry.is_file() {
        return Err(t!("安装 DeepSeek Harness 失败").into());
    }
    Ok(())
}

fn run(program: &str, args: &[&str]) -> Result<(), String> {
    let status = Command::new(program).args(args).status().map_err(|e| format!("{} {program}：{e}", t!("无法运行")))?;
    if !status.success() {
        return Err(format!("{} {program}", t!("下载失败")));
    }
    Ok(())
}

/// 中文系统优先用国内镜像；其他系统优先用官方源。两边都能用，失败会自动换。
fn prefer_mirror() -> bool {
    i18n::system() == Lang::Zh
}
