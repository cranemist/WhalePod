//! 按余额变化记账，估算每天花了多少钱。
//!
//! 开放平台没有给出用量的接口，这里每次查到余额就和上一次比：少了算花掉的，多了算充值（不计入）。
//! 两次查询之间又花钱又充值时会少算，赠金过期会多算，所以只是估算；精确数字看开放平台的用量页面。
//! 窗口关着的那段时间花的钱，算到上一次查询的那天，不往今天上算。
//!
//! 记在数据目录的 `balance.json` 里，只有日期和金额。账号用编号的摘要区分，不存名字、手机号和邮箱。

use std::path::PathBuf;

use serde_json::{json, Map, Value};

/// 只留最近这么多天的记录。
const KEEP_DAYS: i64 = 70;

pub type Day = (i32, u32, u32);

pub struct Ledger {
    path: PathBuf,
    books: Map<String, Value>,
}

/// 某个账号某种货币的估算结果。
#[derive(Debug, PartialEq)]
pub struct Summary {
    pub today: f64,
    pub month: f64,
    /// 从哪天开始记的。
    pub since: Day,
}

impl Ledger {
    pub fn load(path: PathBuf) -> Ledger {
        let books = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|mut value| value["books"].as_object_mut().map(std::mem::take))
            .unwrap_or_default();
        Ledger { path, books }
    }

    /// 记下一次查到的余额（这种货币的充值和赠金加在一起）。
    pub fn record(&mut self, key: &str, total: f64, today: Day) {
        if self.update(key, total, today) {
            let text = json!({ "version": 1, "books": self.books }).to_string();
            if let Err(e) = std::fs::write(&self.path, text) {
                harness::log!("余额记录写不进去：{e}");
            }
        }
    }

    /// 只改内存里的账，返回有没有变化。
    fn update(&mut self, key: &str, total: f64, today: Day) -> bool {
        let date = day_text(today);
        let Some(book) = self.books.get_mut(key).and_then(Value::as_object_mut) else {
            self.books.insert(key.to_string(), json!({ "since": date, "last": total, "lastDay": date, "days": {} }));
            return true;
        };
        let last = book.get("last").and_then(Value::as_f64).unwrap_or(total);
        let last_day = book.get("lastDay").and_then(Value::as_str).unwrap_or(&date).to_string();
        let used = last - total;
        // 小于万分之一元的变化当作没变，免得浮点误差记成消耗
        let spent = used > 1e-4;
        if !spent && (total - last).abs() <= 1e-9 && last_day == date {
            return false;
        }
        if spent {
            // 上次也是今天查的就算今天；上次在更早，说明中间关过窗口，算到上次那天
            let target = if last_day.as_str() > date.as_str() { date.clone() } else { last_day.clone() };
            let days = book.entry("days").or_insert_with(|| json!({}));
            if !days.is_object() {
                *days = json!({});
            }
            if let Some(days) = days.as_object_mut() {
                let before = days.get(&target).and_then(Value::as_f64).unwrap_or(0.0);
                days.insert(target, json!(round(before + used)));
                let cutoff = day_text(shift(today, -KEEP_DAYS));
                days.retain(|day, _| day.as_str() >= cutoff.as_str());
            }
        }
        book.insert("last".into(), json!(total));
        book.insert("lastDay".into(), json!(date));
        true
    }

    pub fn summary(&self, key: &str, today: Day) -> Option<Summary> {
        let book = self.books.get(key)?;
        let date = day_text(today);
        let month = &date[..7];
        let days = book["days"].as_object();
        let amount = |pick: &dyn Fn(&str) -> bool| -> f64 {
            days.map(|d| d.iter().filter(|(day, _)| pick(day)).filter_map(|(_, v)| v.as_f64()).sum()).unwrap_or(0.0)
        };
        let since = book["since"].as_str().and_then(parse_day).unwrap_or(today);
        Some(Summary { today: amount(&|day: &str| day == date), month: amount(&|day: &str| day.starts_with(month)), since })
    }
}

/// 账本的名字：账号编号的摘要加货币。不存编号本身。
pub fn book_key(account: &str, currency: &str) -> String {
    // FNV-1a，只为区分账号，不需要保密强度
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in account.bytes() {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}/{currency}")
}

fn round(value: f64) -> f64 {
    (value * 1e6).round() / 1e6
}

fn day_text((year, month, day): Day) -> String {
    format!("{year:04}-{month:02}-{day:02}")
}

fn parse_day(text: &str) -> Option<Day> {
    let mut parts = text.split('-');
    let year = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    Some((year, month, day))
}

/// 往前或往后挪几天。
fn shift((year, month, day): Day, days: i64) -> Day {
    let n = harness::util::days_from_civil(year as i64, month as i64, day as i64) + days;
    // 反过来由天数算日期（Howard Hinnant 的算法）
    let z = n + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let of_era = z - era * 146097;
    let year_of_era = (of_era - of_era / 1460 + of_era / 36524 - of_era / 146096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * of_year + 2) / 153;
    let d = of_year - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = year_of_era + era * 400 + i64::from(m <= 2);
    (y as i32, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty() -> Ledger {
        Ledger { path: PathBuf::new(), books: Map::new() }
    }

    #[test]
    fn counts_spending_not_top_ups() {
        let mut ledger = empty();
        let day = (2026, 12, 8);
        assert!(ledger.update("a/CNY", 100.0, day));
        assert!(!ledger.update("a/CNY", 100.0, day));
        ledger.update("a/CNY", 98.5, day);
        // 充值 50 不算消耗
        ledger.update("a/CNY", 148.5, day);
        ledger.update("a/CNY", 148.0, day);
        let summary = ledger.summary("a/CNY", day).unwrap();
        assert_eq!(summary, Summary { today: 2.0, month: 2.0, since: day });
        assert!(ledger.summary("b/CNY", day).is_none());
    }

    #[test]
    fn closed_window_spending_goes_to_the_earlier_day() {
        let mut ledger = empty();
        ledger.update("a/CNY", 50.0, (2026, 12, 6));
        ledger.update("a/CNY", 49.0, (2026, 12, 6));
        // 窗口关了两天，再打开时少了 3 元：算到 6 号，不算今天
        ledger.update("a/CNY", 46.0, (2026, 12, 8));
        ledger.update("a/CNY", 45.5, (2026, 12, 8));
        let summary = ledger.summary("a/CNY", (2026, 12, 8)).unwrap();
        assert_eq!(summary.today, 0.5);
        assert_eq!(summary.month, 4.5);
        assert_eq!(summary.since, (2026, 12, 6));
        // 换了月份，本月从零算
        let next = ledger.summary("a/CNY", (2027, 1, 1)).unwrap();
        assert_eq!((next.today, next.month), (0.0, 0.0));
    }

    #[test]
    fn old_days_are_dropped() {
        let mut ledger = empty();
        ledger.update("a/CNY", 10.0, (2026, 1, 1));
        ledger.update("a/CNY", 9.0, (2026, 1, 1));
        ledger.update("a/CNY", 9.0, (2026, 12, 8));
        ledger.update("a/CNY", 8.0, (2026, 12, 8));
        let days = ledger.books["a/CNY"]["days"].as_object().unwrap();
        assert_eq!(days.keys().collect::<Vec<_>>(), vec!["2026-12-08"]);
    }

    #[test]
    fn dates_move_correctly() {
        assert_eq!(shift((2026, 12, 8), -70), (2026, 9, 29));
        assert_eq!(shift((2024, 3, 1), -1), (2024, 2, 29));
        assert_eq!(shift((2026, 12, 31), 1), (2027, 1, 1));
        assert_eq!(parse_day("2026-12-08"), Some((2026, 12, 8)));
        assert_eq!(book_key("u1", "CNY"), book_key("u1", "CNY"));
        assert_ne!(book_key("u1", "CNY"), book_key("u2", "CNY"));
        assert!(!book_key("u1", "CNY").contains("u1"));
    }
}
