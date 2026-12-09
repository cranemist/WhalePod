use std::time::Duration;

use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime, GetTickCount64};

pub fn local_time() -> SYSTEMTIME {
    unsafe { GetLocalTime() }
}

/// 今天的日期（本地时间）：年、月、日。
pub fn today() -> (i32, u32, u32) {
    let now = local_time();
    (now.wYear as i32, now.wMonth as u32, now.wDay as u32)
}

/// 本地时间比 UTC 快多少秒，东边为正。
pub fn timezone_offset() -> i64 {
    let (local, utc) = unsafe { (GetLocalTime(), GetSystemTime()) };
    let seconds = |t: &SYSTEMTIME| {
        days_from_civil(t.wYear as i64, t.wMonth as i64, t.wDay as i64) * 86400 + t.wHour as i64 * 3600 + t.wMinute as i64 * 60 + t.wSecond as i64
    };
    // 两次取时间之间可能刚好跨过一秒，按 15 分钟取整
    ((seconds(&local) - seconds(&utc)) as f64 / 900.0).round() as i64 * 900
}

/// 公历日期离 1970-01-01 有多少天。
pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let of_era = year - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    era * 146097 + days - 719468
}

/// 开机到现在经过的时间。
pub fn system_uptime() -> Duration {
    Duration::from_millis(unsafe { GetTickCount64() })
}

/// 抹掉链接里的访问令牌。日志和界面上只出现处理过的文本。
pub fn redact(text: &str) -> String {
    const KEY: &str = "token=";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(KEY) {
        let (head, tail) = rest.split_at(at + KEY.len());
        out.push_str(head);
        out.push_str("<redacted>");
        let end = tail
            .find(|c: char| c.is_whitespace() || matches!(c, '&' | '"' | '\'' | '<' | '>' | ')'))
            .unwrap_or(tail.len());
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

pub fn format_mb(bytes: u64) -> String {
    let mb = bytes as f64 / 1048576.0;
    if mb >= 1024.0 {
        format!("{:.2} GB", mb / 1024.0)
    } else {
        format!("{mb:.0} MB")
    }
}

pub fn format_clock(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// 去掉终端颜色之类的控制序列，日志面板里只显示文字。
pub fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            if !c.is_control() || c == '\t' {
                out.push(c);
            }
            continue;
        }
        match chars.peek() {
            Some('[') => {
                chars.next();
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') => {
                chars.next();
                while let Some(c) = chars.next() {
                    if c == '\u{7}' {
                        break;
                    }
                    if c == '\u{1b}' {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {
                chars.next();
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_every_token() {
        assert_eq!(
            redact("dsh web: http://127.0.0.1:3080/?token=abc-DEF_1 next token=zz&x=1"),
            "dsh web: http://127.0.0.1:3080/?token=<redacted> next token=<redacted>&x=1"
        );
        assert_eq!(redact("没有令牌"), "没有令牌");
        assert_eq!(redact("token="), "token=<redacted>");
    }

    #[test]
    fn strips_colors_and_links() {
        assert_eq!(strip_ansi("\u{1b}[32m好\u{1b}[0m\u{1b}]8;;http://x\u{7}链接\u{1b}]8;;\u{7}"), "好链接");
    }

    #[test]
    fn counts_days() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11017);
        assert_eq!(days_from_civil(2026, 12, 8) - days_from_civil(2026, 11, 30), 8);
        assert_eq!(days_from_civil(2025, 1, 1) - days_from_civil(2024, 12, 31), 1);
        let offset = timezone_offset();
        assert!(offset % 900 == 0 && offset.abs() <= 14 * 3600);
    }

    #[test]
    fn formats_numbers() {
        assert_eq!(format_mb(300 * 1048576), "300 MB");
        assert_eq!(format_mb(1536 * 1048576), "1.50 GB");
        assert_eq!(format_clock(59), "00:59");
        assert_eq!(format_clock(3661), "1:01:01");
    }
}
