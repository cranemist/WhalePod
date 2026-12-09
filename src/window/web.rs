//! 网页部分：WebView2，用的是系统自带的 Edge 内核，不另外打包浏览器。
//! 所有标签页共用一个网页环境（同一组浏览器进程），每个标签页一个控制器。
//! 没有标签页时环境也一并释放，内存降到最低。
//! 事件一律转成窗口消息再处理（参数里带标签编号），避免在网页组件的回调里再去调用它自己。
//!
//! 标签有两种，规矩不同：
//! - DSH 页面：只在本机后端里跳转，外面的网址一律交给系统浏览器。
//! - DeepSeek 网站（对话、开放平台）：可以在标签里跳到别的网站（登录要用），但不许跳到本机地址；
//!   新窗口里 DeepSeek 自己的网页在 APP 里另开标签，其他的交给系统浏览器，登录用的小弹窗照常弹出。
//!   这类页面不能给窗口发消息，也不认它的标题和深浅色。

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

use harness::proc;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    AcceleratorKeyPressedEventHandler, AddScriptToExecuteOnDocumentCreatedCompletedHandler, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler, DOMContentLoadedEventHandler, DocumentTitleChangedEventHandler,
    NavigationCompletedEventHandler, NavigationStartingEventHandler, NewWindowRequestedEventHandler, ProcessFailedEventHandler,
    TrySuspendCompletedHandler, WebMessageReceivedEventHandler, ZoomFactorChangedEventHandler,
};
use windows::core::{Interface, BOOL, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::keys;

/// 参数：标签编号。DeepSeek 网站的页面结构出来了，可以先显示。
pub const WM_APP_CONTENT: u32 = WM_APP + 9;
/// 参数：标签编号；附带 `成功 | 错误类型 << 1`。
pub const WM_APP_NAVIGATED: u32 = WM_APP + 10;
/// 参数：标签编号；附带出错类型。
pub const WM_APP_WEB_FAILED: u32 = WM_APP + 11;
/// 参数：标签编号；附带标题文字。
pub const WM_APP_TITLE: u32 = WM_APP + 12;
/// 附带要交给系统浏览器的网址。
pub const WM_APP_OPEN: u32 = WM_APP + 13;
/// 附带缩放比例乘 1000。
pub const WM_APP_ZOOM: u32 = WM_APP + 14;
/// 附带深浅色设置。
pub const WM_APP_THEME: u32 = WM_APP + 15;
/// 参数：标签编号。页面开始加载。
pub const WM_APP_LOADING: u32 = WM_APP + 16;
/// 附带快捷键编号（见 `keys::Shortcut::code`）。
pub const WM_APP_KEY: u32 = WM_APP + 17;
/// 附带网址：DeepSeek 网站要开新窗口，在 APP 里另开一个标签。
pub const WM_APP_OPEN_TAB: u32 = WM_APP + 18;
/// 参数：标签编号；附带网址。DeepSeek 网站的标签开始打开一个新地址。
pub const WM_APP_ADDRESS: u32 = WM_APP + 19;

/// 网页的深浅色一变就告诉窗口，标题栏才能和它保持一致。
/// 认的是 DSH 自己写在页面上的两个标记；没有标记的页面不理会。
const THEME_PROBE: &str = r"
if (window === top) addEventListener('DOMContentLoaded', () => {
  const [page, body] = [document.documentElement, document.body];
  const tell = () => {
    const choice = page.dataset.dsThemeSource;
    if (choice) chrome.webview.postMessage(choice + (body.hasAttribute('data-ds-dark-theme') ? ' dark' : ' light'));
  };
  const watch = new MutationObserver(tell);
  watch.observe(page, { attributeFilter: ['data-ds-theme-source'] });
  watch.observe(body, { attributeFilter: ['data-ds-dark-theme'] });
  tell();
});";

pub type Environment = ICoreWebView2Environment;

/// 启动一组浏览器进程。用 `data` 目录保存登录状态和缓存。
pub fn create_environment(data: &Path, done: Box<dyn FnOnce(Result<Environment, String>)>) {
    let done = Rc::new(Cell::new(Some(done)));
    let finish = move |result: Result<Environment, String>| {
        if let Some(done) = done.take() {
            done(result);
        }
    };
    let settings = CoreWebView2EnvironmentOptions::default();
    // 不加浏览器启动参数：实测省不了内存，微软也不建议正式程序使用
    unsafe { settings.set_language("zh-CN".into()) };
    let on_ready = {
        let finish = finish.clone();
        move |error: windows::core::Result<()>, environment: Option<Environment>| {
            finish(error.map_err(|e| e.to_string()).and(environment.ok_or_else(|| t!("没有返回环境对象").to_string())));
            Ok(())
        }
    };
    let started = unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            &HSTRING::from(data.as_os_str()),
            &ICoreWebView2EnvironmentOptions::from(settings),
            &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(on_ready)),
        )
    };
    if let Err(e) = started {
        finish(Err(e.to_string()));
    }
}

/// 网页组件的所有进程号。
pub fn processes(environment: &Environment) -> Vec<u32> {
    let mut ids = Vec::new();
    unsafe {
        let Ok(environment) = environment.cast::<ICoreWebView2Environment8>() else { return ids };
        let Ok(list) = environment.GetProcessInfos() else { return ids };
        let mut count = 0;
        let _ = list.Count(&mut count);
        for i in 0..count {
            let mut id = 0;
            if list.GetValueAtIndex(i).and_then(|info| info.ProcessId(&mut id)).is_ok() {
                ids.push(id as u32);
            }
        }
    }
    ids
}

pub fn memory(ids: &[u32]) -> u64 {
    ids.iter().map(|id| proc::memory(*id)).sum()
}

pub struct Options {
    pub zoom: f64,
    pub background: (u8, u8, u8),
    /// 开的是 DeepSeek 网站，不是 DSH 页面。
    pub site: bool,
}

/// 一个标签页里的网页。
pub struct Page {
    controller: ICoreWebView2Controller,
    view: ICoreWebView2,
}

pub fn create_page(window: HWND, environment: &Environment, tab: u32, options: Options, done: Box<dyn FnOnce(Result<Page, String>)>) {
    let done = Rc::new(Cell::new(Some(done)));
    let finish = move |result: Result<Page, String>| {
        if let Some(done) = done.take() {
            done(result);
        }
    };
    let on_ready = {
        let finish = finish.clone();
        move |error: windows::core::Result<()>, controller: Option<ICoreWebView2Controller>| {
            let result = error.and_then(|()| {
                let controller = controller.ok_or_else(windows::core::Error::empty)?;
                let view = unsafe { prepare(window, tab, &controller, &options)? };
                Ok(Page { controller, view })
            });
            finish(result.map_err(|e| e.to_string()));
            Ok(())
        }
    };
    let started =
        unsafe { environment.CreateCoreWebView2Controller(window, &CreateCoreWebView2ControllerCompletedHandler::create(Box::new(on_ready))) };
    if let Err(e) = started {
        finish(Err(e.to_string()));
    }
}

unsafe fn prepare(window: HWND, tab: u32, controller: &ICoreWebView2Controller, options: &Options) -> windows::core::Result<ICoreWebView2> {
    let view = controller.CoreWebView2()?;
    // 页面出来之前先用和窗口一致的底色，不闪白
    if let Ok(controller) = controller.cast::<ICoreWebView2Controller2>() {
        let (r, g, b) = options.background;
        let _ = controller.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: 255, R: r, G: g, B: b });
    }
    controller.SetIsVisible(false)?;
    controller.SetZoomFactor(options.zoom)?;

    let target = window.0 as isize;
    let tab = tab as usize;
    let site = options.site;
    let mut token = 0i64;
    if site {
        // 外面的网站不能给窗口发消息
        view.Settings()?.SetIsWebMessageEnabled(false)?;
    }

    // 最近一次放行的导航编号。页面还没打开完又转去别处时，前一次会以“连接中断”结束，
    // 那不是网络故障：只认最近这一次的结果，旧的直接丢掉。
    let latest = Rc::new(Cell::new(0u64));
    let handler = NavigationCompletedEventHandler::create(Box::new({
        let latest = latest.clone();
        move |_, args| {
            if let Some(args) = args {
                let mut id = 0u64;
                args.NavigationId(&mut id)?;
                if !is_current(latest.get(), id) {
                    return Ok(());
                }
                let (mut ok, mut status) = (BOOL::default(), COREWEBVIEW2_WEB_ERROR_STATUS::default());
                args.IsSuccess(&mut ok)?;
                args.WebErrorStatus(&mut status)?;
                post(target, WM_APP_NAVIGATED, tab, ok.as_bool() as isize | (status.0 as isize) << 1);
            }
            Ok(())
        }
    }));
    view.add_NavigationCompleted(&handler, &mut token)?;

    // 网站页面大，等图片、脚本全部加载完才露出来要好几秒：页面结构一出来就先显示，像浏览器一样边加载边显示
    if site {
        if let Ok(view) = view.cast::<ICoreWebView2_2>() {
            let latest = latest.clone();
            let handler = DOMContentLoadedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut id = 0u64;
                    args.NavigationId(&mut id)?;
                    if is_current(latest.get(), id) {
                        post(target, WM_APP_CONTENT, tab, 0);
                    }
                }
                Ok(())
            }));
            view.add_DOMContentLoaded(&handler, &mut token)?;
        }
    }

    let handler = NavigationStartingEventHandler::create(Box::new(move |_, args| {
        if let Some(args) = args {
            let mut uri = PWSTR::null();
            args.Uri(&mut uri)?;
            let uri = take(uri);
            let allowed = if site {
                match site_step(&uri) {
                    Step::Go => {
                        post_text(target, WM_APP_ADDRESS, tab, uri);
                        post(target, WM_APP_LOADING, tab, 0);
                        true
                    }
                    Step::Stay => {
                        post(target, WM_APP_LOADING, tab, 0);
                        true
                    }
                    Step::Mail => {
                        args.SetCancel(true)?;
                        post_text(target, WM_APP_OPEN, 0, uri);
                        false
                    }
                    Step::Block => {
                        args.SetCancel(true)?;
                        false
                    }
                }
            } else if is_outside(&uri) {
                args.SetCancel(true)?;
                post_text(target, WM_APP_OPEN, 0, uri);
                false
            } else {
                post(target, WM_APP_LOADING, tab, 0);
                true
            };
            // 拦下的导航不算：页面原来那次还在加载，结果仍然要认
            if allowed {
                let mut id = 0u64;
                args.NavigationId(&mut id)?;
                latest.set(id);
            }
        }
        Ok(())
    }));
    view.add_NavigationStarting(&handler, &mut token)?;

    let handler = NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
        if let Some(args) = args {
            let mut uri = PWSTR::null();
            args.Uri(&mut uri)?;
            let uri = take(uri);
            if site {
                // 指定了大小的是登录、支付这类小弹窗，要和原页面连着，照常弹出
                let mut sized = BOOL::default();
                let popup = args.WindowFeatures().and_then(|f| f.HasSize(&mut sized)).is_ok() && sized.as_bool();
                match site_window(&uri, popup) {
                    Opening::Tab => {
                        args.SetHandled(true)?;
                        post_text(target, WM_APP_OPEN_TAB, 0, uri);
                    }
                    Opening::Browser => {
                        args.SetHandled(true)?;
                        post_text(target, WM_APP_OPEN, 0, uri);
                    }
                    Opening::Popup => {}
                    Opening::Block => args.SetHandled(true)?,
                }
            } else if is_outside(&uri) {
                // 外部网页交给系统浏览器；登录、预览这类本机弹窗留在程序里
                args.SetHandled(true)?;
                post_text(target, WM_APP_OPEN, 0, uri);
            }
        }
        Ok(())
    }));
    view.add_NewWindowRequested(&handler, &mut token)?;

    let handler = ProcessFailedEventHandler::create(Box::new(move |_, args| {
        if let Some(args) = args {
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            args.ProcessFailedKind(&mut kind)?;
            post(target, WM_APP_WEB_FAILED, tab, kind.0 as isize);
        }
        Ok(())
    }));
    view.add_ProcessFailed(&handler, &mut token)?;

    // DeepSeek 网站的标签按网站起名，不看标题
    if !site {
        let handler = DocumentTitleChangedEventHandler::create(Box::new(move |view, _| {
            if let Some(view) = view {
                let mut title = PWSTR::null();
                view.DocumentTitle(&mut title)?;
                post_text(target, WM_APP_TITLE, tab, take(title));
            }
            Ok(())
        }));
        view.add_DocumentTitleChanged(&handler, &mut token)?;
    }

    let handler = ZoomFactorChangedEventHandler::create(Box::new(move |controller, _| {
        if let Some(controller) = controller {
            let mut zoom = 1.0;
            controller.ZoomFactor(&mut zoom)?;
            post(target, WM_APP_ZOOM, tab, (zoom * 1000.0).round() as isize);
        }
        Ok(())
    }));
    controller.add_ZoomFactorChanged(&handler, &mut token)?;

    // 焦点在网页里时，标签页快捷键由这里转给窗口，网页本身不会收到
    let handler = AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
        if let Some(args) = args {
            let (mut kind, mut key) = (COREWEBVIEW2_KEY_EVENT_KIND::default(), 0u32);
            args.KeyEventKind(&mut kind)?;
            args.VirtualKey(&mut key)?;
            if kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN {
                if let Some(shortcut) = keys::shortcut(key) {
                    args.SetHandled(true)?;
                    post(target, WM_APP_KEY, tab, shortcut.code() as isize);
                }
            }
        }
        Ok(())
    }));
    controller.add_AcceleratorKeyPressed(&handler, &mut token)?;

    if !site {
        let handler = WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
            let mut text = PWSTR::null();
            if args.is_some_and(|args| args.TryGetWebMessageAsString(&mut text).is_ok()) {
                post_text(target, WM_APP_THEME, tab, take(text));
            }
            Ok(())
        }));
        view.add_WebMessageReceived(&handler, &mut token)?;
        let added = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|_, _| Ok(())));
        view.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(THEME_PROBE), &added)?;
    }
    Ok(view)
}

impl Page {
    pub fn navigate(&self, url: &str) -> bool {
        unsafe { self.view.Navigate(&HSTRING::from(url)) }.is_ok()
    }

    pub fn reload(&self) {
        let _ = unsafe { self.view.Reload() };
    }

    /// 网页现在的地址。单页应用在站内换页不经过导航事件，要用的时候现取。
    pub fn source(&self) -> Option<String> {
        let mut uri = PWSTR::null();
        unsafe { self.view.Source(&mut uri) }.ok()?;
        Some(take(uri)).filter(|uri| !uri.is_empty())
    }

    pub fn place(&self, area: RECT) {
        let _ = unsafe { self.controller.SetBounds(area) };
    }

    pub fn moved(&self) {
        let _ = unsafe { self.controller.NotifyParentWindowPositionChanged() };
    }

    pub fn focus(&self) {
        let _ = unsafe { self.controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
    }

    pub fn show(&self, visible: bool) {
        let _ = unsafe { self.controller.SetIsVisible(visible) };
    }

    /// 看不见的页面交出用不着的内存，再看到时自动要回来。
    pub fn save_memory(&self, on: bool) {
        if let Ok(view) = self.view.cast::<ICoreWebView2_19>() {
            let level = if on { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW } else { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL };
            let _ = unsafe { view.SetMemoryUsageTargetLevel(level) };
        }
    }

    /// 让页面睡眠：脚本和定时器暂停，几乎不占 CPU，页面内容原样保留。必须先隐藏。
    pub fn suspend(&self) {
        if let Ok(view) = self.view.cast::<ICoreWebView2_3>() {
            let done = TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(())));
            let _ = unsafe { view.TrySuspend(&done) };
        }
    }

    pub fn resume(&self) {
        if let Ok(view) = self.view.cast::<ICoreWebView2_3>() {
            let _ = unsafe { view.Resume() };
        }
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        let _ = unsafe { self.controller.Close() };
    }
}

/// http(s) 网址的主机名，小写；别的网址没有。
pub fn host_of(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("http://").or_else(|| uri.strip_prefix("https://"))?;
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    let name = if host.starts_with('[') { host.split(']').next().unwrap_or_default() } else { host.split(':').next().unwrap_or_default() };
    Some(name.to_ascii_lowercase())
}

fn is_local(host: &str) -> bool {
    host.is_empty() || matches!(host, "127.0.0.1" | "localhost" | "[::1") || host.ends_with(".localhost")
}

/// 网站标签不许去的地址：凡是指向这台电脑自己的都算（整个 127.x.x.x、0.0.0.0、末尾带点的写法），
/// IPv6 字面地址也一律不去，DeepSeek 的网页用不到它们。
fn is_this_computer(host: &str) -> bool {
    let host = host.trim_end_matches('.');
    if is_local(host) || host.starts_with('[') {
        return true;
    }
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4 && parts.iter().all(|p| p.parse::<u8>().is_ok()) && matches!(parts[0], "127" | "0")
}

/// 不是本机页面的网址，应当交给系统浏览器。
fn is_outside(uri: &str) -> bool {
    host_of(uri).is_some_and(|host| !is_local(&host))
}

/// DeepSeek 自己的网站（deepseek.com 和它的子域名），只认 https。
pub fn is_deepseek(uri: &str) -> bool {
    uri.starts_with("https://") && host_of(uri).is_some_and(|host| host == "deepseek.com" || host.ends_with(".deepseek.com"))
}

/// DeepSeek 网站的标签要跳到一个地址时怎么办。
#[derive(Debug, PartialEq)]
enum Step {
    /// 去别的网页，记下新地址。
    Go,
    /// 页面内部用的空白页、数据网址，地址不变。
    Stay,
    /// 写邮件的链接交给系统。
    Mail,
    /// 本机地址、文件和其他程序的链接一律不开。
    Block,
}

fn site_step(uri: &str) -> Step {
    let lower = uri.to_ascii_lowercase();
    if let Some(host) = host_of(uri) {
        if is_this_computer(&host) {
            Step::Block
        } else {
            Step::Go
        }
    } else if ["about:", "blob:", "data:"].iter().any(|p| lower.starts_with(p)) {
        Step::Stay
    } else if lower.starts_with("mailto:") {
        Step::Mail
    } else {
        Step::Block
    }
}

/// DeepSeek 网站要开新窗口时怎么办。
#[derive(Debug, PartialEq)]
enum Opening {
    /// DeepSeek 自己的网页，在 APP 里另开标签。
    Tab,
    Browser,
    /// 登录、支付这类小弹窗，照常弹出。
    Popup,
    Block,
}

fn site_window(uri: &str, popup: bool) -> Opening {
    match host_of(uri) {
        Some(host) if is_this_computer(&host) => Opening::Block,
        Some(_) if popup => Opening::Popup,
        Some(_) if is_deepseek(uri) => Opening::Tab,
        Some(_) => Opening::Browser,
        // 先开空白窗口、再由脚本填网址的，只能照常弹出
        None if uri.is_empty() || uri.to_ascii_lowercase().starts_with("about:blank") => Opening::Popup,
        None => Opening::Block,
    }
}

/// 导航结束的消息是不是最近这一次的（还没记下过任何一次时都算）。
fn is_current(latest: u64, id: u64) -> bool {
    latest == 0 || id == latest
}

fn take(text: PWSTR) -> String {
    if text.is_null() {
        return String::new();
    }
    unsafe {
        let value = text.to_string().unwrap_or_default();
        CoTaskMemFree(Some(text.0.cast()));
        value
    }
}

fn post(window: isize, message: u32, wparam: usize, lparam: isize) {
    let _ = unsafe { PostMessageW(Some(HWND(window as *mut _)), message, WPARAM(wparam), LPARAM(lparam)) };
}

/// 文字随消息一起寄出去，由 `received_text` 取回并释放。
fn post_text(window: isize, message: u32, wparam: usize, text: String) {
    let pointer = Box::into_raw(Box::new(text));
    let sent = unsafe { PostMessageW(Some(HWND(window as *mut _)), message, WPARAM(wparam), LPARAM(pointer as isize)) };
    if sent.is_err() {
        drop(unsafe { Box::from_raw(pointer) });
    }
}

/// # Safety
/// 只能用在本模块 `post_text` 寄出的消息上，且每条只取一次。
pub unsafe fn received_text(lparam: LPARAM) -> String {
    if lparam.0 == 0 {
        return String::new();
    }
    *Box::from_raw(lparam.0 as *mut String)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_pages_stay_inside() {
        for inside in ["http://127.0.0.1:3080/?token=x", "http://localhost:3080/a", "about:blank", "blob:http://127.0.0.1:3080/1", "http://[::1]:3080/"] {
            assert!(!is_outside(inside), "{inside}");
        }
        for outside in ["https://www.deepseek.com/", "http://127.0.0.1.evil.com/", "http://127.0.0.1@evil.com/", "https://evil.com?127.0.0.1"] {
            assert!(is_outside(outside), "{outside}");
        }
    }

    #[test]
    fn knows_deepseek_sites() {
        for yes in ["https://chat.deepseek.com/", "https://platform.deepseek.com/usage", "https://deepseek.com", "https://x@platform.deepseek.com/"] {
            assert!(is_deepseek(yes), "{yes}");
        }
        for no in [
            "http://chat.deepseek.com/",
            "https://deepseek.com.evil.com/",
            "https://evil.com/?deepseek.com",
            "https://deepseek.com@evil.com/",
            "https://evil-deepseek.com/",
            "https://evil.com\\@chat.deepseek.com/",
        ] {
            assert!(!is_deepseek(no), "{no}");
        }
        assert_eq!(host_of("https://Platform.DeepSeek.com:443/top_up").as_deref(), Some("platform.deepseek.com"));
    }

    #[test]
    fn site_tabs_stay_off_this_computer() {
        assert_eq!(site_step("https://accounts.google.com/o/oauth2"), Step::Go);
        assert_eq!(site_step("about:blank"), Step::Stay);
        assert_eq!(site_step("mailto:api-service@deepseek.com"), Step::Mail);
        for blocked in [
            "http://127.0.0.1:3080/?token=x",
            "http://localhost/",
            "http://localhost.:3080/",
            "http://127.0.0.2:3080/",
            "http://0.0.0.0:3080/",
            "http://[::1]:3080/",
            "http://[::ffff:7f00:1]:3080/",
            "http://a.localhost/",
            "file:///C:/Windows/win.ini",
            "ms-settings:privacy",
            "javascript:alert(1)",
        ] {
            assert_eq!(site_step(blocked), Step::Block, "{blocked}");
        }
        // 长得像 IP、其实是域名的照常打开
        assert_eq!(site_step("https://127.0.0.1.nip.example.com/"), Step::Go);
        assert_eq!(site_step("https://1.2.3.4/"), Step::Go);
        assert_eq!(site_window("https://api-docs.deepseek.com/", false), Opening::Tab);
        assert_eq!(site_window("https://github.com/deepseek-ai", false), Opening::Browser);
        assert_eq!(site_window("https://open.weixin.qq.com/connect", true), Opening::Popup);
        assert_eq!(site_window("", false), Opening::Popup);
        assert_eq!(site_window("http://127.0.0.1:3080/", true), Opening::Block);
        assert_eq!(site_window("http://127.8.9.10/", false), Opening::Block);
    }

    #[test]
    fn only_the_latest_navigation_counts() {
        assert!(is_current(0, 7));
        assert!(is_current(7, 7));
        // 被新导航取代的那次（编号小）不算
        assert!(!is_current(8, 7));
        assert_eq!(site_window("ms-settings:privacy", false), Opening::Block);
    }
}
