//! 界面文字的翻译。源码里直接写中文原文，其他语言按原文去查 `locale\*.json`。
//! 日文、韩文查不到时先退到英文，英文也没有就显示中文原文，界面不会出现空白。

use std::collections::HashMap;
use std::fmt::{Display, Write};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

use windows::Win32::Globalization::{GetUserDefaultLocaleName, GetUserDefaultUILanguage};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Zh = 0,
    En = 1,
    Ja = 2,
    Ko = 3,
}

impl Lang {
    pub const ALL: [Lang; 4] = [Lang::Zh, Lang::En, Lang::Ja, Lang::Ko];

    pub fn code(self) -> &'static str {
        match self {
            Lang::Zh => "zh",
            Lang::En => "en",
            Lang::Ja => "ja",
            Lang::Ko => "ko",
        }
    }

    /// 认 “zh”“zh-CN”“EN”“ja_JP” 这类写法。
    pub fn parse(text: &str) -> Option<Lang> {
        let head = text.trim().split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase();
        Lang::ALL.into_iter().find(|lang| lang.code() == head)
    }

    /// 用这种语言自己写的名字，列在菜单里给人挑。
    pub fn name(self) -> &'static str {
        match self {
            Lang::Zh => "简体中文",
            Lang::En => "English",
            Lang::Ja => "日本語",
            Lang::Ko => "한국어",
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(Lang::Zh as u8);

pub fn current() -> Lang {
    Lang::ALL[CURRENT.load(Ordering::Relaxed) as usize % Lang::ALL.len()]
}

pub fn set(lang: Lang) {
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

/// 系统界面语言：中日韩各用各的，其余一律英文。
pub fn system() -> Lang {
    from_system(unsafe { GetUserDefaultUILanguage() })
}

/// 把 Windows 的 LANGID 映射到我们有的四种语言；没有对应语言包的一律英文。
fn from_system(id: u16) -> Lang {
    const CHINESE: u16 = 0x04;
    const JAPANESE: u16 = 0x11;
    const KOREAN: u16 = 0x12;
    match id & 0x3ff {
        CHINESE => Lang::Zh,
        JAPANESE => Lang::Ja,
        KOREAN => Lang::Ko,
        _ => Lang::En,
    }
}

/// 启动时定下语言：环境变量（测试用）优先，其次是保存的设置，最后跟系统走。
pub fn choose(saved: Option<&str>) -> Lang {
    std::env::var("DSH_HARNESS_LANG")
        .ok()
        .as_deref()
        .and_then(Lang::parse)
        .or_else(|| saved.and_then(Lang::parse))
        .unwrap_or_else(system)
}

/// 程序的名字：中文界面叫“鲸舱”，其他语言叫 WhalePod。
pub fn app_name() -> &'static str {
    if current() == Lang::Zh {
        "鲸舱"
    } else {
        "WhalePod"
    }
}

/// 排字用的区域名，决定汉字、假名、谚文缺字时接哪种字体。
/// 英文界面跟系统区域走：中文系统上会话标题里的汉字仍按中文字形显示。
pub fn locale() -> String {
    match current() {
        Lang::Zh => "zh-CN".into(),
        Lang::Ja => "ja-JP".into(),
        Lang::Ko => "ko-KR".into(),
        Lang::En => {
            let mut buffer = [0u16; 85];
            let length = unsafe { GetUserDefaultLocaleName(&mut buffer) } as usize;
            let name = String::from_utf16_lossy(&buffer[..length.saturating_sub(1)]);
            if ["zh", "ja", "ko"].iter().any(|cjk| name.starts_with(cjk)) {
                name
            } else {
                "en-US".into()
            }
        }
    }
}

type Table = HashMap<&'static str, &'static str>;

fn load(source: &'static str) -> Table {
    let parsed: HashMap<String, String> = serde_json::from_str(source).unwrap_or_default();
    parsed
        .into_iter()
        .filter(|(_, text)| !text.is_empty())
        .map(|(key, text)| (leak(key), leak(text)))
        .collect()
}

/// 译文表整个程序期间都在用，只加载一次，直接交给静态区。
fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

fn table(lang: Lang) -> Option<&'static Table> {
    static EN: OnceLock<Table> = OnceLock::new();
    static JA: OnceLock<Table> = OnceLock::new();
    static KO: OnceLock<Table> = OnceLock::new();
    match lang {
        Lang::Zh => None,
        Lang::En => Some(EN.get_or_init(|| load(include_str!("../locale/en.json")))),
        Lang::Ja => Some(JA.get_or_init(|| load(include_str!("../locale/ja.json")))),
        Lang::Ko => Some(KO.get_or_init(|| load(include_str!("../locale/ko.json")))),
    }
}

/// 按当前语言翻译一句原文。
pub fn text(source: &'static str) -> &'static str {
    translate(current(), source)
}

pub fn translate(lang: Lang, source: &'static str) -> &'static str {
    let find = |lang: Lang| table(lang).and_then(|table| table.get(source).copied());
    match lang {
        Lang::Zh => source,
        Lang::En => find(Lang::En).unwrap_or(source),
        other => find(other).or_else(|| find(Lang::En)).unwrap_or(source),
    }
}

/// 把译文里的 `{名字}` 换成对应的值；没给值的占位原样保留。
pub fn fill(template: &str, values: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let tail = &rest[open + 1..];
        let value = tail.find('}').and_then(|close| values.iter().find(|(name, _)| *name == &tail[..close]).map(|(_, v)| (close, v)));
        match value {
            Some((close, value)) => {
                let _ = write!(out, "{value}");
                rest = &tail[close + 1..];
            }
            None => {
                out.push('{');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

/// 日志行的轻重。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Info,
    Notice,
    Trouble,
}

/// 从一行日志的文字看出轻重。四种语言的关键词都认，切换语言前后留下的行都能分对。
pub fn tone(text: &str) -> Tone {
    const TROUBLE: &[&str] = &[
        "失败", "意外", "错误", "没有运行", "没有装上", "无法", "出错", "异常", "连不上",
        "error", "fail", "unexpected", "not running", "not installed", "unable", "can't", "cannot", "couldn't", "could not",
        "失敗", "予期", "実行されていません", "インストールできません", "できません", "できない", "できず", "エラー", "異常",
        "실패", "예기치", "실행되고 있지 않", "설치하지 못", "수 없", "오류", "비정상",
    ];
    const NOTICE: &[&str] = &[
        "批准", "超时", "重试", "暂时", "断开", "恢复", "提醒",
        "approv", "timed out", "timeout", "retry", "temporar", "disconnect", "restor", "recover", "remind",
        "承認", "タイムアウト", "再試行", "一時", "切断", "復元", "回復", "復旧", "リマインド",
        "승인", "시간 초과", "재시도", "다시 시도", "일시", "끊", "복구", "복원", "알림",
    ];
    let text = text.to_lowercase();
    if TROUBLE.iter().any(|word| text.contains(word)) {
        Tone::Trouble
    } else if NOTICE.iter().any(|word| text.contains(word)) {
        Tone::Notice
    } else {
        Tone::Info
    }
}

/// 某种语言的全部译文（原文, 译文），检查翻译用。
pub fn entries(lang: Lang) -> Vec<(&'static str, &'static str)> {
    table(lang).map(|table| table.iter().map(|(k, v)| (*k, *v)).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_named_values() {
        let count = 3;
        assert_eq!(fill("另有 {count} 个请求", &[("count", &count)]), "另有 3 个请求");
        assert_eq!(fill("{a}{b}{a}", &[("a", &"x"), ("b", &1.5)]), "x1.5x");
        assert_eq!(fill("没有 {missing} 和 { 括号", &[]), "没有 {missing} 和 { 括号");
    }

    #[test]
    fn parses_codes() {
        assert_eq!(Lang::parse("zh-CN"), Some(Lang::Zh));
        assert_eq!(Lang::parse("EN"), Some(Lang::En));
        assert_eq!(Lang::parse("ja_JP"), Some(Lang::Ja));
        assert_eq!(Lang::parse("fr"), None);
    }

    /// 跟随系统时：中日韩用各自的语言，其余语言一律英文。
    #[test]
    fn unsupported_system_languages_fall_back_to_english() {
        assert_eq!(from_system(0x0804), Lang::Zh);
        assert_eq!(from_system(0x0411), Lang::Ja);
        assert_eq!(from_system(0x0412), Lang::Ko);
        assert_eq!(from_system(0x0409), Lang::En);
        assert_eq!(from_system(0x040c), Lang::En);
        assert_eq!(from_system(0x0419), Lang::En);
        assert_eq!(from_system(0x0407), Lang::En);
    }

    /// 每种语言的译文都要能解析，占位符和原文一一对应，不能多也不能少。
    #[test]
    fn translations_keep_placeholders() {
        fn names(text: &str) -> Vec<String> {
            let mut found: Vec<String> = text
                .split('{')
                .skip(1)
                .filter_map(|part| part.split_once('}').map(|(name, _)| name.to_string()))
                .filter(|name| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
                .collect();
            found.sort();
            found.dedup();
            found
        }
        for lang in [Lang::En, Lang::Ja, Lang::Ko] {
            let table = table(lang).unwrap();
            assert!(table.len() > 100, "{lang:?} 的译文表是空的或解析失败");
            for (source, text) in table {
                assert_eq!(names(source), names(text), "{lang:?}：{source} → {text}");
            }
        }
    }

    /// 同一句话在四种语言里判出的轻重必须一样，否则控制台日志的颜色会随语言变。
    #[test]
    fn tones_match_across_languages() {
        for lang in [Lang::En, Lang::Ja, Lang::Ko] {
            for (source, text) in entries(lang) {
                assert_eq!(tone(source), tone(text), "{lang:?}：{source} → {text}");
            }
        }
    }
}
