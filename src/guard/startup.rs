//! 记住最近几次启动用了多久，给启动进度一个靠谱的预估。
//! 开机后的第一次启动要从硬盘读几千个文件，比之后慢好几倍，所以分开统计。

use std::path::Path;
use std::time::{Duration, SystemTime};

use harness::util::system_uptime;
use serde_json::{json, Value};

const KEEP: usize = 16;

#[derive(Clone, Copy)]
struct Run {
    ms: u64,
    /// 那次开机的时刻（分钟），同一次开机的记录相等或只差一两分钟。
    boot: u64,
    first: bool,
}

fn current_boot() -> u64 {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    now.saturating_sub(system_uptime()).as_secs() / 60
}

fn load(file: &Path) -> Vec<Run> {
    let Ok(text) = std::fs::read_to_string(file) else { return Vec::new() };
    let value: Value = serde_json::from_str(&text).unwrap_or_default();
    let runs = value["runs"].as_array().cloned().unwrap_or_default();
    runs.iter()
        .filter_map(|r| Some(Run { ms: r["ms"].as_u64()?, boot: r["boot"].as_u64()?, first: r["first"].as_bool()? }))
        .collect()
}

fn is_first(runs: &[Run], boot: u64) -> bool {
    !runs.iter().any(|r| r.boot.abs_diff(boot) <= 3)
}

pub fn expected(file: &Path) -> Duration {
    estimate(&load(file), current_boot())
}

fn estimate(runs: &[Run], boot: u64) -> Duration {
    let first = is_first(runs, boot);
    let mut similar: Vec<u64> = runs.iter().rev().filter(|r| r.first == first).take(5).map(|r| r.ms).collect();
    if similar.is_empty() {
        return Duration::from_secs(if first { 25 } else { 8 });
    }
    similar.sort_unstable();
    Duration::from_millis(similar[similar.len() / 2])
}

pub fn record(file: &Path, took: Duration) {
    let mut runs = load(file);
    let boot = current_boot();
    let first = is_first(&runs, boot);
    runs.push(Run { ms: took.as_millis() as u64, boot, first });
    let skip = runs.len().saturating_sub(KEEP);
    let list: Vec<Value> = runs[skip..].iter().map(|r| json!({ "ms": r.ms, "boot": r.boot, "first": r.first })).collect();
    let _ = std::fs::write(file, json!({ "runs": list }).to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_start_after_boot_has_its_own_estimate() {
        let run = |ms, boot, first| Run { ms, boot, first };
        let runs = [run(50000, 100, true), run(7000, 101, false), run(6000, 100, false), run(20000, 900, true), run(6500, 900, false)];
        assert_eq!(estimate(&runs, 901), Duration::from_millis(6500));
        assert_eq!(estimate(&runs, 2000), Duration::from_millis(50000));
        assert_eq!(estimate(&[], 5), Duration::from_secs(25));
    }
}
