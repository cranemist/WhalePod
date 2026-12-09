//! “WhalePod.exe”：用户点击的程序。

#![windows_subsystem = "windows"]

#[macro_use]
extern crate harness;

mod account;
mod app;
mod bridge;
mod console;
mod dialog;
mod keys;
mod ledger;
mod link;
mod logbox;
mod paint;
mod popup;
mod shell;
mod view;
mod web;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use harness::paths::{mutex_name, window_class, Paths};
use harness::{config, i18n, logfile, proc};
use windows::core::{Owned, HSTRING, PCWSTR};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HANDLE, LPARAM, WAIT_ABANDONED, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, MessageBoxW, SendMessageTimeoutW, IDYES, MB_ICONERROR, MB_ICONWARNING,
    MB_OK, MB_YESNO, SMTO_ABORTIFHUNG,
};

fn main() {
    let app_dir = std::env::current_exe().ok().and_then(|exe| exe.parent().map(PathBuf::from)).unwrap_or_default();
    let recovered = std::env::args().any(|arg| arg == "--recovered");
    let paths = Paths::new(&app_dir);
    paths.create();
    let (settings, warning) = config::load(&paths);
    i18n::set(i18n::choose(settings.language.as_deref()));
    logfile::init(&paths.logs, t!("窗口"));
    if let Some(warning) = warning {
        harness::log!("{warning}");
    }

    let Some(_only) = claim() else {
        harness::log!("已有窗口，叫出来后退出");
        return;
    };
    harness::log!("窗口启动，版本 {}{}", harness::VERSION, if recovered { t!("（由守护恢复）") } else { "" });
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    if let Err(e) = app::run(paths, settings, recovered) {
        harness::log!("窗口无法打开：{e}");
        let text = HSTRING::from(t!("窗口无法打开：\n{e}", e = e));
        unsafe { MessageBoxW(None, &text, &HSTRING::from(i18n::app_name()), MB_OK | MB_ICONERROR) };
    }
    harness::log!("窗口退出");
}

/// 保证只有一个窗口，同时保证每次点击都有结果：
/// 已经开着就把它叫到前台；上一个正在退出就等它退完，接着启动。
fn claim() -> Option<Owned<HANDLE>> {
    unsafe {
        let mutex = match CreateMutexW(None, true, &HSTRING::from(mutex_name("Window"))) {
            Ok(mutex) => Owned::new(mutex),
            // 查不了就当没有别的窗口，守护那边还有一道单实例保护
            Err(_) => return Some(Owned::new(HANDLE::default())),
        };
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return Some(mutex);
        }
        let class = HSTRING::from(window_class());
        let mut owner = 0u32;
        let deadline = Instant::now() + Duration::from_secs(12);
        while Instant::now() < deadline {
            if let Ok(window) = FindWindowW(&class, PCWSTR::null()) {
                GetWindowThreadProcessId(window, Some(&mut owner));
                let _ = AllowSetForegroundWindow(owner);
                let mut answer = 0usize;
                let sent = SendMessageTimeoutW(window, app::WM_APP_SHOW, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 3000, Some(&mut answer));
                if sent.0 != 0 && answer == app::SHOWN {
                    return None;
                }
            }
            if acquired(&mutex, 150) {
                return Some(mutex);
            }
        }
        let text = HSTRING::from(t!("鲸舱的窗口没有响应。\n\n要关掉它重新打开吗？后端和正在工作的 AI 不受影响。"));
        if MessageBoxW(None, &text, &HSTRING::from(harness::i18n::app_name()), MB_YESNO | MB_ICONWARNING) != IDYES || owner == 0 {
            return None;
        }
        harness::log!("窗口无响应，按用户要求结束 PID {owner}");
        proc::kill(owner);
        acquired(&mutex, 5000).then_some(mutex)
    }
}

unsafe fn acquired(mutex: &Owned<HANDLE>, timeout_ms: u32) -> bool {
    let result = WaitForSingleObject(**mutex, timeout_ms);
    result == WAIT_OBJECT_0 || result == WAIT_ABANDONED
}
