//! 窗口程序和后台守护共用的代码。

/// 界面文字：源码写中文原文，运行时按当前语言换成译文。
/// 带参数时用 `{名字}` 占位：`t!("另有 {count} 个请求", count = n)`，返回 String；不带参数返回 &'static str。
#[macro_export]
macro_rules! t {
    ($text:literal) => {
        $crate::i18n::text($text)
    };
    ($text:literal, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::i18n::fill($crate::i18n::text($text), &[$((stringify!($name), &$value as &dyn ::std::fmt::Display)),+])
    };
}

pub mod api;
pub mod config;
pub mod i18n;
pub mod install;
pub mod ipc;
pub mod locate;
pub mod logfile;
pub mod paths;
pub mod proc;
pub mod util;
pub mod ws;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 往当天日志追加一行，用法同 `println!`。
#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => { $crate::logfile::write(&format!($($arg)*)) };
}
