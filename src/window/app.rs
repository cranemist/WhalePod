//! 主窗口：上面一条标签栏，最左边固定是控制台，其余每个标签是一个 DSH 网页或 DeepSeek 网站。
//! 启动时只有控制台，不加载网页组件；打开第一个标签时才启动它，关掉最后一个就整个释放。
//! 标签页在 `app/tabs.rs`，批准请求在 `app/approvals.rs`，托盘在 `app/tray.rs`，
//! 控制台的 DeepSeek 账户卡片在 `app/balance.rs`。

mod approvals;
mod balance;
mod tabs;
mod tray;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use harness::config::{self, Config};
use harness::i18n::{self, Lang};
use harness::paths::{window_class, Paths};
use harness::{locate, logfile, proc};
use serde_json::{json, Value};
use windows::core::{w, BOOL, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::{ClientToScreen, InvalidateRect, ScreenToClient, UpdateWindow};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, FOS_PICKFOLDERS, SIGDN_FILESYSPATH};
use windows::Win32::UI::Controls::{
    SetWindowTheme, TTF_SUBCLASS, TTM_ADDTOOLW, TTM_NEWTOOLRECTW, TTM_UPDATETIPTEXTW, TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW, WM_MOUSELEAVE,
};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TRACKMOUSEEVENT_FLAGS, VK_F5,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::account::{self, Account, WM_APP_ACCOUNT};
use crate::bridge::{self, Bridge, Session, WM_APP_BRIDGE};
use crate::dialog::{self, Choice, Line, Spec, Style, Tone};
use crate::keys::{self, Shortcut};
use crate::link::{Command, Link, Phase, Snapshot};
use crate::paint::{area, buffered, contains, Area, Kit};
use crate::popup::{self, Place, Tag, WM_APP_POPUP};
use crate::shell::{self, Tray, WM_APP_TRAY};
use crate::ledger::Ledger;
use crate::view::{hit, icon, Action, Button, Cover, Memory, Scene, SetupLook, Site, Steps, Theme, View, STRIP};
use crate::web::{
    self, WM_APP_ADDRESS, WM_APP_CONTENT, WM_APP_KEY, WM_APP_LOADING, WM_APP_NAVIGATED, WM_APP_OPEN, WM_APP_OPEN_TAB, WM_APP_THEME, WM_APP_TITLE,
    WM_APP_WEB_FAILED,
    WM_APP_ZOOM,
};

use approvals::Request;
use balance::Balance;
use tabs::{Closed, Tab};

/// 守护的状态有更新。
pub const WM_APP_LINK: u32 = WM_APP + 1;
/// 守护压缩完内存了，参数是释放的 MB 数。
pub const WM_APP_TRIMMED: u32 = WM_APP + 2;
/// 连接线程已经结束，可以退出了。
pub const WM_APP_LINK_DONE: u32 = WM_APP + 3;
/// 用户又点了一次程序图标：把窗口叫出来。处理成功时返回 `SHOWN`。
pub const WM_APP_SHOW: u32 = WM_APP + 4;
pub const SHOWN: usize = 0x4453_4821;
/// 重新看一遍待批准的请求要不要弹出来。排进消息队列做，免得在弹窗里套弹窗。
const WM_APP_REVIEW: u32 = WM_APP + 5;
/// 自动安装运行环境有进度了。
const WM_APP_SETUP: u32 = WM_APP + 6;

const TIMER_TICK: usize = 1;
const TIMER_ANIMATE: usize = 2;
const TIMER_EXIT: usize = 4;

/// 多久问一次守护的状态。
pub const ACTIVE_PACE: Duration = Duration::from_millis(700);
const HIDDEN_PACE: Duration = Duration::from_secs(3);
/// 没有任务、没有页面多久之后压缩后端内存。
const IDLE_TRIM: Duration = Duration::from_secs(300);
/// 提示条显示多久。
const TOAST_TIME: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Confirm {
    Quit,
    Restart,
    Update,
}

/// 控制台任务列表里，每一行的按钮要做的事。
#[derive(Clone)]
enum Target {
    Tab(u32),
    Answer(String),
    Open,
}

/// 启动的几个步骤各自在第几秒完成，用来画启动页。
struct Startup {
    began: Instant,
    done: [Option<f32>; 3],
}

/// 自动安装 Node.js 和 DSH 的进度；安装线程和界面共用。
#[derive(Default)]
struct SetupState {
    running: bool,
    step: usize,
    percent: f32,
    message: String,
    error: String,
    /// 装好后待写回配置。
    config: Option<Config>,
}

impl Startup {
    fn new() -> Startup {
        Startup { began: Instant::now(), done: [None; 3] }
    }
}

pub struct App {
    window: HWND,
    instance: HINSTANCE,
    paths: Paths,
    /// 启动时读到的设置；改语言、改工作区时写回去。
    config: RefCell<Config>,
    link: Link,
    bridge: Bridge,
    account: Account,
    state: RefCell<Snapshot>,
    /// 自动安装运行环境的进度，安装线程也会写。
    setup: Arc<Mutex<SetupState>>,

    // ---- 标签页
    tabs: RefCell<Vec<Tab>>,
    /// 当前标签，0 是控制台。
    active: Cell<u32>,
    next_id: Cell<u32>,
    /// 最近关掉的标签，Ctrl+Shift+T 用。
    closed: RefCell<Vec<Closed>>,
    environment: RefCell<Option<web::Environment>>,
    env_starting: Cell<bool>,
    /// 每次释放网页组件都加一，迟到的创建结果据此作废。
    env_epoch: Cell<u32>,
    web_restarts: RefCell<Vec<Instant>>,
    zoom: Cell<f64>,

    // ---- 批准
    requests: RefCell<Vec<Request>>,
    bridge_up: Cell<bool>,
    sessions: RefCell<Vec<Session>>,
    /// 每个会话从什么时候开始在跑（窗口看到的时刻）。
    running_since: RefCell<HashMap<String, Instant>>,
    /// 上次看到的、连着后端的外部进程。
    outside: RefCell<Vec<u32>>,
    /// 浏览器里开着 DSH 页面。
    outside_pages: Cell<bool>,
    review_queued: Cell<bool>,
    /// 托盘提醒里显示的请求。
    alerted: RefCell<String>,

    // ---- 内存
    memory: Cell<Memory>,
    idle_since: Cell<Option<Instant>>,
    trimmed: Cell<bool>,
    /// 用户点了“立即释放”，完成后告诉他结果。
    trim_asked: Cell<bool>,

    // ---- DeepSeek 账户
    balance: RefCell<Balance>,
    /// 按余额变化估算的消耗。
    ledger: RefCell<Ledger>,

    // ---- 画面
    theme: Cell<Theme>,
    /// 在网页设置里选定的深浅色，空表示跟随系统。
    page_dark: Cell<Option<bool>>,
    dpi: Cell<u32>,
    kit: RefCell<Option<Rc<Kit>>>,
    tip: HWND,
    focused: Cell<bool>,
    born: Instant,
    buttons: RefCell<Vec<Button>>,
    /// 画面里正在动的几小块，动画只重画它们。
    moving: RefCell<Vec<Area>>,
    hover: Cell<Option<Action>>,
    pressed: Cell<Option<Action>>,
    scroll: Cell<f32>,
    content_height: Cell<f32>,
    log_area: Cell<Option<Area>>,
    log_lines: Cell<usize>,
    log_scroll: Cell<usize>,
    /// 失败页日志块用的原生只读编辑框。
    log_box: RefCell<Option<crate::logbox::LogBox>>,
    /// 正开着菜单的按钮，以及上一个菜单刚关掉的时刻（点同一个按钮来关菜单时不要又打开）。
    menu: Cell<Option<Action>>,
    menu_closed: Cell<Option<(Action, Instant)>>,
    /// 右键菜单是给哪个标签弹的。
    menu_tab: Cell<u32>,
    toast_until: Cell<Option<Instant>>,
    started: RefCell<Startup>,
    targets: RefCell<Vec<Target>>,
    last_log: RefCell<String>,
    /// 日志框对应哪个页面：0 不显示，1 失败页，2 更新页。
    log_kind: Cell<u8>,
    /// 用户把日志滚上去或选中了文字，暂时不要自动跟随。
    log_paused: Cell<bool>,
    /// 已经写进原生编辑框的那一份日志。
    shown_log: RefCell<String>,
    ticks: Cell<u32>,
    /// 上次写进文件的窗口位置，没变化就不重复写。
    saved: RefCell<String>,

    /// 页面最近一次打开的后端：地址和进程号。任一变了，页面就要重新打开。
    served: RefCell<(String, u64)>,

    // ---- 托盘与退出
    tray: RefCell<Option<Rc<Tray>>>,
    /// 托盘用的小图标：平时的和带橙点的。
    tray_icons: (HICON, HICON),
    tray_text: RefCell<String>,
    badged: Cell<bool>,
    /// 窗口收到了托盘里。
    hidden: Cell<bool>,
    /// 询问框正开着。
    asking: Cell<bool>,
    exiting: Cell<bool>,
    /// 启动时窗口在托盘里，就绪后要提醒一声。
    tell_ready: Cell<bool>,
    taskbar_created: u32,
}

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

fn app() -> Option<Rc<App>> {
    APP.with(|slot| slot.borrow().clone())
}

pub fn run(paths: Paths, settings: Config, recovered: bool) -> windows::core::Result<()> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        // 图标资源编号为 1
        let icon = LoadIconW(Some(instance), PCWSTR(1 as *const u16)).unwrap_or_default();
        let class = HSTRING::from(window_class());
        let registered = RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hIcon: icon,
            hIconSm: icon,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        });
        if registered == 0 {
            return Err(windows::core::Error::from_win32());
        }
        let saved = std::fs::read_to_string(&paths.window_state).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        let (x, y, width, height) = default_place();
        let title = HSTRING::from(i18n::app_name());
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            &class,
            &title,
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            x,
            y,
            width,
            height,
            None,
            None,
            Some(instance),
            None,
        )?;

        let dpi = GetDpiForWindow(window);
        let page_dark = saved["dark"].as_bool();
        let app = Rc::new(App {
            window,
            instance,
            config: RefCell::new(settings),
            link: Link::start(window, paths.clone()),
            bridge: Bridge::start(window),
            account: Account::start(window),
            ledger: RefCell::new(Ledger::load(paths.data.join("balance.json"))),
            balance: RefCell::default(),
            paths,
            state: RefCell::default(),
            setup: Arc::new(Mutex::new(SetupState::default())),
            tabs: RefCell::default(),
            active: Cell::new(0),
            next_id: Cell::new(1),
            closed: RefCell::default(),
            environment: RefCell::default(),
            env_starting: Cell::new(false),
            env_epoch: Cell::new(0),
            web_restarts: RefCell::default(),
            zoom: Cell::new(saved["zoom"].as_f64().filter(|z| (0.25..=5.0).contains(z)).unwrap_or(1.0)),
            requests: RefCell::default(),
            bridge_up: Cell::new(false),
            sessions: RefCell::default(),
            running_since: RefCell::default(),
            outside: RefCell::default(),
            outside_pages: Cell::new(false),
            review_queued: Cell::new(false),
            alerted: RefCell::default(),
            memory: Cell::default(),
            idle_since: Cell::new(None),
            trimmed: Cell::new(false),
            trim_asked: Cell::new(false),
            theme: Cell::new(Theme::pick(page_dark)),
            page_dark: Cell::new(page_dark),
            dpi: Cell::new(dpi),
            kit: RefCell::default(),
            tip: create_tip(window, instance),
            focused: Cell::new(true),
            born: Instant::now(),
            buttons: RefCell::default(),
            moving: RefCell::default(),
            hover: Cell::new(None),
            pressed: Cell::new(None),
            scroll: Cell::new(0.0),
            content_height: Cell::new(0.0),
            log_area: Cell::new(None),
            log_lines: Cell::new(0),
            log_scroll: Cell::new(0),
            log_box: RefCell::default(),
            menu: Cell::new(None),
            menu_closed: Cell::new(None),
            menu_tab: Cell::new(0),
            toast_until: Cell::new(None),
            started: RefCell::new(Startup::new()),
            targets: RefCell::default(),
            last_log: RefCell::default(),
            log_kind: Cell::new(0),
            log_paused: Cell::new(false),
            shown_log: RefCell::default(),
            ticks: Cell::new(0),
            saved: RefCell::default(),
            served: RefCell::default(),
            tray: RefCell::default(),
            tray_icons: shell::tray_icons(instance),
            tray_text: RefCell::default(),
            badged: Cell::new(false),
            hidden: Cell::new(false),
            asking: Cell::new(false),
            exiting: Cell::new(false),
            tell_ready: Cell::new(false),
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
        });
        APP.with(|slot| *slot.borrow_mut() = Some(app.clone()));
        app.apply_theme();
        // 让系统按我们的规则重新计算边框，标题栏从这里开始由自己画
        let _ = SetWindowPos(window, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        app.show_tray();
        app.first_show(&saved, recovered);
        if recovered {
            app.say(t!("窗口刚才意外关闭，已自动恢复，AI 没有中断"));
        }
        SetTimer(Some(window), TIMER_TICK, 1000, None);
        drop(app);

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        popup::close_all();
        APP.with(|slot| *slot.borrow_mut() = None);
        Ok(())
    }
}

/// 图标按钮的文字提示，用系统自带的提示框。
unsafe fn create_tip(window: HWND, instance: HINSTANCE) -> HWND {
    let style = WS_POPUP | WINDOW_STYLE(TTS_ALWAYSTIP | TTS_NOPREFIX);
    let tip = CreateWindowExW(WS_EX_TOPMOST, w!("tooltips_class32"), None, style, 0, 0, 0, 0, Some(window), None, Some(instance), None).unwrap_or_default();
    let mut empty = [0u16];
    let info = tip_info(window, RECT::default(), &mut empty);
    SendMessageW(tip, TTM_ADDTOOLW, None, Some(LPARAM(&info as *const _ as isize)));
    tip
}

fn tip_info(window: HWND, rect: RECT, text: &mut [u16]) -> TTTOOLINFOW {
    TTTOOLINFOW {
        cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
        uFlags: TTF_SUBCLASS,
        hwnd: window,
        uId: 1,
        rect,
        lpszText: PWSTR(text.as_mut_ptr()),
        ..Default::default()
    }
}

/// 第一次打开时的大小：工作区的九成以内，居中。
fn default_place() -> (i32, i32, i32, i32) {
    unsafe {
        let mut work = RECT::default();
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&mut work as *mut RECT).cast()), Default::default());
        let (w, h) = (work.right - work.left, work.bottom - work.top);
        let scale = GetDpiForSystem() as i32;
        let width = (1440 * scale / 96).min(w * 92 / 100);
        let height = (900 * scale / 96).min(h * 92 / 100);
        (work.left + (w - width) / 2, work.top + (h - height) / 2, width, height)
    }
}

extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message == WM_DESTROY {
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    if let Some(app) = app().filter(|app| app.window == window) {
        if let Some(result) = app.handle(message, wparam, lparam) {
            return LRESULT(result);
        }
    }
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

/// 现在的时刻，写成“23:44:52”。
fn clock() -> String {
    let now = harness::util::local_time();
    format!("{:02}:{:02}:{:02}", now.wHour, now.wMinute, now.wSecond)
}

impl App {
    fn handle(&self, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<isize> {
        let (x, y) = (lparam.0 as i16 as i32, (lparam.0 >> 16) as i16 as i32);
        match message {
            WM_PAINT => buffered(self.window, |dc, part| self.draw(dc, part)),
            WM_CTLCOLOREDIT => {
                let hdc = windows::Win32::Graphics::Gdi::HDC(wparam.0 as *mut std::ffi::c_void);
                let child = HWND(lparam.0 as *mut std::ffi::c_void);
                return self.log_box_colors(hdc, child).map(|brush| brush.0 as isize);
            }
            WM_NCCALCSIZE if wparam.0 != 0 => return Some(self.frame(wparam, lparam)),
            WM_NCHITTEST => return Some(self.frame_hit(wparam, lparam)),
            WM_NCACTIVATE => {
                // 自己的菜单拿走焦点时，窗口仍显示成活动的样子
                self.focused.set(wparam.0 != 0 || popup::menu_open());
                self.redraw_strip();
                // 切到窗口上时，等着的批准请求可能要换个方式提醒
                self.review();
                // 末尾的 -1 让系统不要去画它自己的标题栏
                return Some(unsafe { DefWindowProcW(self.window, message, wparam, LPARAM(-1)) }.0);
            }
            WM_NCMOUSEMOVE => {
                self.track(TME_LEAVE | TME_NONCLIENT);
                self.set_hover(window_button(wparam.0).map(|action| Button { action, area: area(0.0, 0.0, 0.0, 0.0) }));
                return None;
            }
            WM_NCMOUSELEAVE => {
                self.pressed.set(None);
                self.set_hover(None);
            }
            // 连点时第二下会变成双击消息，同样算按下
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => {
                let action = window_button(wparam.0)?;
                self.pressed.set(Some(action));
                self.redraw_strip();
            }
            WM_NCLBUTTONUP => {
                let action = window_button(wparam.0)?;
                let pressed = self.pressed.take();
                self.redraw_strip();
                if pressed == Some(action) {
                    self.perform(action);
                }
            }
            WM_ERASEBKGND => return Some(1),
            WM_SIZE => self.resized(wparam.0 as u32 == SIZE_MINIMIZED),
            WM_MOVE => {
                for page in self.pages() {
                    page.moved();
                }
                popup::follow();
            }
            WM_SETFOCUS => self.focus_active(),
            WM_GETMINMAXINFO => {
                let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
                info.ptMinTrackSize = POINT { x: self.px(760), y: self.px(480) };
            }
            WM_DPICHANGED => {
                self.dpi.set((wparam.0 & 0xffff) as u32);
                let area = unsafe { *(lparam.0 as *const RECT) };
                let (width, height) = (area.right - area.left, area.bottom - area.top);
                let _ = unsafe { SetWindowPos(self.window, None, area.left, area.top, width, height, SWP_NOZORDER | SWP_NOACTIVATE) };
            }
            WM_SETTINGCHANGE => {
                // 系统显示语言变了（一般要重新登录才生效）。跟随系统时跟着换。
                if self.config.borrow().language.is_none() {
                    let lang = i18n::system();
                    if i18n::current() != lang {
                        self.apply_language(lang);
                    }
                }
                self.apply_theme();
                return None;
            }
            WM_APP_SETUP => {
                let config = {
                    let mut setup = self.setup.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    setup.config.take()
                };
                if let Some(config) = config {
                    {
                        let mut current = self.config.borrow_mut();
                        *current = config;
                        if let Err(e) = config::save(&self.paths, &current) {
                            harness::log!("设置存不下来：{e}");
                        }
                    }
                    self.link.send(Command::Restart { any_port: false });
                }
                self.redraw();
                return Some(0);
            }

            WM_MOUSEMOVE => {
                self.track(TME_LEAVE);
                self.set_hover(self.hit(x, y));
            }
            WM_MOUSELEAVE => self.set_hover(None),
            WM_LBUTTONDOWN => {
                let hit = self.hit(x, y).map(|b| b.action);
                self.pressed.set(hit);
                if hit.is_some() {
                    unsafe { SetCapture(self.window) };
                }
                self.redraw();
            }
            WM_LBUTTONUP => {
                let pressed = self.pressed.take();
                let _ = unsafe { ReleaseCapture() };
                self.redraw();
                if let Some(action) = pressed.filter(|a| self.hit(x, y).map(|b| b.action) == Some(*a)) {
                    self.perform(action);
                }
            }
            WM_MBUTTONUP => {
                // 中键点标签就关掉它，和浏览器一样
                if let Some(Action::Tab(id)) = self.hit(x, y).map(|b| b.action) {
                    self.close_tab(id);
                }
            }
            WM_RBUTTONUP => {
                // 右键点标签：用浏览器打开、复制链接、重新加载、关闭
                if let Some(Action::Tab(id) | Action::CloseTab(id)) = self.hit(x, y).map(|b| b.action) {
                    let mut point = POINT { x, y };
                    let _ = unsafe { ClientToScreen(self.window, &mut point) };
                    self.tab_menu(id, point);
                }
            }
            WM_MOUSEWHEEL => {
                let mut point = POINT { x, y };
                let _ = unsafe { ScreenToClient(self.window, &mut point) };
                self.wheel((wparam.0 >> 16) as i16 as i32, point);
            }
            WM_SETCURSOR if self.hover.get().is_some() && (lparam.0 & 0xffff) as u32 == HTCLIENT => {
                unsafe { SetCursor(LoadCursorW(None, IDC_HAND).ok()) };
                return Some(1);
            }
            WM_KEYDOWN => match keys::shortcut(wparam.0 as u32) {
                Some(shortcut) => self.shortcut(shortcut),
                // 网页没盖住画面时（打不开、正在打开），F5 重新打开
                None if wparam.0 == VK_F5.0 as usize && self.active.get() != 0 => self.retry_tab(self.active.get()),
                None => return None,
            },

            WM_TIMER => self.timer(wparam.0),
            WM_APP_LINK => self.update(),
            WM_APP_TRIMMED => self.trimmed(wparam.0),
            WM_APP_LINK_DONE => self.finish(),
            WM_APP_SHOW => {
                if self.exiting.get() {
                    return Some(0);
                }
                self.bring_up();
                return Some(SHOWN as isize);
            }
            WM_APP_TRAY => self.tray_event(lparam.0 as u32 & 0xffff),
            WM_APP_BRIDGE => {
                if let Some(event) = unsafe { bridge::received(lparam) } {
                    self.bridge_event(event);
                }
            }
            WM_APP_ACCOUNT => {
                if let Some(event) = unsafe { account::received(lparam) } {
                    self.account_event(event);
                }
            }
            WM_APP_REVIEW => self.review_now(),
            WM_APP_POPUP => {
                if let Some(tag) = Tag::from(lparam.0) {
                    self.popup_chosen(tag, wparam.0);
                }
            }

            WM_APP_NAVIGATED => self.navigated(wparam.0 as u32, lparam.0 & 1 != 0, lparam.0 >> 1),
            WM_APP_CONTENT => self.content_ready(wparam.0 as u32),
            WM_APP_LOADING => self.loading(wparam.0 as u32),
            WM_APP_WEB_FAILED => self.web_failed(wparam.0 as u32, lparam.0 as usize),
            WM_APP_TITLE => {
                let title = unsafe { web::received_text(lparam) };
                self.title_changed(wparam.0 as u32, &title);
            }
            WM_APP_OPEN => {
                let target = unsafe { web::received_text(lparam) };
                shell::open(&target);
            }
            WM_APP_OPEN_TAB => {
                // DeepSeek 网站里点了在新窗口打开的链接：像浏览器一样新开一个标签
                let target = unsafe { web::received_text(lparam) };
                if web::is_deepseek(&target) {
                    self.add_site_tab(&target);
                }
            }
            WM_APP_ADDRESS => {
                let address = unsafe { web::received_text(lparam) };
                self.address_changed(wparam.0 as u32, address);
            }
            WM_APP_ZOOM => self.zoom.set(lparam.0 as f64 / 1000.0),
            WM_APP_THEME => {
                // 形如 “system dark”：前面是设置里的选择，后面是实际效果
                if let Some((choice, shown)) = unsafe { web::received_text(lparam) }.split_once(' ') {
                    let dark = (choice != "system").then_some(shown == "dark");
                    if self.page_dark.replace(dark) != dark {
                        self.apply_theme();
                    }
                }
            }
            WM_APP_KEY => {
                if let Some(shortcut) = Shortcut::from_code(lparam.0 as usize) {
                    self.shortcut(shortcut);
                }
            }

            WM_CLOSE => self.request(Confirm::Quit),
            WM_QUERYENDSESSION => return Some(1),
            WM_ENDSESSION => {
                if wparam.0 != 0 {
                    harness::log!("系统正在关机或注销");
                    self.save_window();
                    self.link.send(Command::Shutdown);
                    // 返回之后进程随时会被结束，给后端留一点保存的时间
                    std::thread::sleep(Duration::from_millis(1500));
                }
            }
            other if other == self.taskbar_created => {
                // 资源管理器重启后托盘图标会丢，补回来
                self.show_tray();
            }
            _ => return None,
        }
        Some(0)
    }

    // ---------- 布局与绘制 ----------

    fn px(&self, value: i32) -> i32 {
        value * self.dpi.get() as i32 / 96
    }

    fn scale(&self) -> f32 {
        self.dpi.get() as f32 / 96.0
    }

    /// 绘制坐标换成像素，向外取整。
    fn pixels(&self, a: Area) -> RECT {
        let scale = self.scale();
        let (low, high) = (|v: f32| (v * scale).floor() as i32, |v: f32| (v * scale).ceil() as i32);
        RECT { left: low(a.left), top: low(a.top), right: high(a.right), bottom: high(a.bottom) }
    }

    /// 标签栏下面的整块区域，单位像素。
    fn content_rect(&self) -> RECT {
        let mut client = RECT::default();
        let _ = unsafe { GetClientRect(self.window, &mut client) };
        RECT { top: self.px(STRIP as i32).min(client.bottom), ..client }
    }

    fn redraw(&self) {
        let _ = unsafe { InvalidateRect(Some(self.window), None, false) };
    }

    fn redraw_strip(&self) {
        let strip = RECT { left: 0, top: 0, right: i16::MAX as i32, bottom: self.px(STRIP as i32) };
        let _ = unsafe { InvalidateRect(Some(self.window), Some(&strip), false) };
    }

    /// 控制台开着、看得见时才需要重画它。
    fn redraw_console(&self) {
        if self.active.get() == 0 && self.shown() {
            self.redraw();
        }
    }

    /// 去掉系统标题栏，左右和下边框保留，拖拽改大小、阴影和贴靠都还是系统的。
    fn frame(&self, wparam: WPARAM, lparam: LPARAM) -> isize {
        unsafe {
            let sizes = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
            let top = sizes.rgrc[0].top;
            let result = DefWindowProcW(self.window, WM_NCCALCSIZE, wparam, lparam);
            if result.0 != 0 {
                return result.0;
            }
            // 最大化时窗口会超出屏幕一圈边框，要让回来
            let hidden = if IsZoomed(self.window).as_bool() { self.edge() } else { 0 };
            sizes.rgrc[0].top = top + hidden;
            0
        }
    }

    fn edge(&self) -> i32 {
        let dpi = self.dpi.get();
        unsafe { GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) }
    }

    fn frame_hit(&self, wparam: WPARAM, lparam: LPARAM) -> isize {
        unsafe {
            let usual = DefWindowProcW(self.window, WM_NCHITTEST, wparam, lparam).0;
            if usual != HTCLIENT as isize {
                return usual;
            }
            let mut p = POINT { x: lparam.0 as i16 as i32, y: (lparam.0 >> 16) as i16 as i32 };
            let _ = ScreenToClient(self.window, &mut p);
            let mut client = RECT::default();
            let _ = GetClientRect(self.window, &mut client);
            let edge = self.edge();
            let code = if p.y < edge && !IsZoomed(self.window).as_bool() {
                if p.x < edge * 2 {
                    HTTOPLEFT
                } else if p.x > client.right - edge * 2 {
                    HTTOPRIGHT
                } else {
                    HTTOP
                }
            } else if p.y < self.px(STRIP as i32) {
                // 标签栏里没有东西的地方可以拖动窗口、双击最大化
                match self.hit(p.x, p.y).map(|b| b.action) {
                    Some(Action::Close) => HTCLOSE,
                    Some(Action::Maximize) => HTMAXBUTTON,
                    Some(Action::Minimize) => HTMINBUTTON,
                    Some(_) => HTCLIENT,
                    None => HTCAPTION,
                }
            } else {
                HTCLIENT
            };
            code as isize
        }
    }

    /// 绘制工具第一次用到时才创建；出错就丢掉重建。
    fn kit(&self) -> Option<Rc<Kit>> {
        if self.kit.borrow().is_none() {
            match Kit::new(self.instance) {
                Ok(kit) => {
                    self.kit.replace(Some(Rc::new(kit)));
                }
                Err(e) => harness::log!("绘图组件创建失败：{e}"),
            }
        }
        self.kit.borrow().clone()
    }

    fn draw(&self, dc: windows::Win32::Graphics::Gdi::HDC, part: RECT) {
        let Some(kit) = self.kit() else { return };
        let state = self.state.borrow().clone();
        let board = self.link.board();
        let looks = self.tab_looks();
        let (rows, targets, more_rows) = self.rows(&state);
        self.targets.replace(targets);
        let (running, running_note) = self.running_summary(&state);
        let (approvals, approvals_note) = self.approvals_summary();
        let started = self.started.borrow();
        let steps = Steps { done: started.done, since: started.began.elapsed().as_secs_f32() };
        drop(started);
        let memory = Memory { node: state.node_memory, ..self.memory.get() };
        let scale = self.scale();
        let content = self.content_rect();
        let page = area(content.left as f32 / scale, content.top as f32 / scale, content.right as f32 / scale, content.bottom as f32 / scale);
        // 窗口变大后内容可能不用再滚那么多
        let limit = (self.content_height.get() - (page.bottom - page.top)).max(0.0);
        if self.scroll.get() > limit {
            self.scroll.set(limit);
        }
        let missing = if state.phase == Phase::Failed { locate::missing(&self.config.borrow()) } else { None };
        let (setup_running, setup_step) = {
            let setup = self.setup.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            (setup.running, setup.step)
        };
        let (node_state, dsh_state) = if setup_running {
            match setup_step {
                1 | 2 => (2, 4),
                3 => (3, 2),
                4 => (3, 3),
                _ => (2, 4),
            }
        } else {
            match missing {
                Some(locate::Missing::Node) => (0, 4),
                Some(locate::Missing::Dsh) => (1, 0),
                None => (1, 1),
            }
        };
        let node = match node_state {
            0 => t!("需要安装"),
            1 => t!("已找到"),
            2 => t!("正在安装"),
            3 => t!("已安装"),
            _ => t!("等待安装"),
        };
        let dsh = match dsh_state {
            0 => t!("需要安装"),
            2 => t!("正在安装"),
            3 => t!("已安装"),
            _ => t!("等待安装"),
        };
        let setup = {
            let setup = self.setup.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            SetupLook {
                missing: missing.is_some(),
                node: node.to_string(),
                dsh: dsh.to_string(),
                node_state,
                dsh_state,
                running: setup.running,
                step: setup.step,
                percent: setup.percent,
                message: setup.message.clone(),
                error: setup.error.clone(),
            }
        };
        let scene = Scene {
            theme: self.theme.get(),
            state: &state,
            setup,
            log_paused: self.log_paused.get(),
            log: &board.log,
            tabs: &looks,
            active: self.active.get(),
            cover: self.cover(),
            running,
            running_note,
            approvals,
            approvals_note,
            waiting: self.waiting_label(),
            rows: &rows,
            more_rows,
            memory,
            pages_note: self.pages_note(),
            account: self.account_look(),
            steps,
            scroll: self.scroll.get(),
            log_scroll: self.log_scroll.get(),
            maximized: unsafe { IsZoomed(self.window) }.as_bool(),
            focused: self.focused.get(),
            clock: self.born.elapsed().as_secs_f32(),
            hover: self.hover.get(),
            pressed: self.pressed.get(),
            menu: self.menu.get(),
        };
        let (mut buttons, mut moving, mut height, mut log_area, mut log_lines, mut log_view) =
            (Vec::new(), Vec::new(), 0.0, None, 0, None);
        let result = kit.draw(dc, part, self.dpi.get(), |canvas| {
            let mut view = View::new(canvas, &scene);
            if scene.active == 0 {
                view.console(page);
            } else if !matches!(scene.cover, Cover::Web) {
                view.cover(page);
            }
            view.strip(page.right);
            (buttons, moving, height, log_area, log_lines, log_view) =
                (view.buttons, view.moving, view.height, view.log_area, view.log_lines, view.log_view.take());
        });
        self.buttons.replace(buttons);
        self.moving.replace(moving);
        if scene.active == 0 {
            self.content_height.set(height);
            self.log_area.set(log_area);
            self.log_lines.set(log_lines);
        }
        self.update_log_box(log_view);
        self.pace_animation();
        if let Err(e) = result {
            harness::log!("绘制失败，重建绘图组件：{e}");
            self.kit.replace(None);
        }
    }

    fn apply_theme(&self) {
        let theme = Theme::pick(self.page_dark.get());
        self.theme.set(theme);
        let dark = BOOL::from(theme.dark);
        unsafe {
            let _ = DwmSetWindowAttribute(self.window, DWMWA_USE_IMMERSIVE_DARK_MODE, (&dark as *const BOOL).cast(), 4);
            let _ = SetWindowTheme(self.tip, if theme.dark { w!("DarkMode_Explorer") } else { w!("Explorer") }, None);
        }
        popup::retheme(theme);
        self.redraw();
    }

    /// 只在有东西在动时才定时重画，空闲时完全安静。
    fn pace_animation(&self) {
        let still = self.moving.borrow().is_empty() || !self.shown();
        unsafe {
            if still {
                let _ = KillTimer(Some(self.window), TIMER_ANIMATE);
            } else {
                SetTimer(Some(self.window), TIMER_ANIMATE, 33, None);
            }
        }
    }

    // ---------- 鼠标和键盘 ----------

    fn hit(&self, x: i32, y: i32) -> Option<Button> {
        let scale = self.scale();
        hit(&self.buttons.borrow(), x as f32 / scale, y as f32 / scale)
    }

    fn track(&self, flags: TRACKMOUSEEVENT_FLAGS) {
        let size = std::mem::size_of::<TRACKMOUSEEVENT>() as u32;
        let mut track = TRACKMOUSEEVENT { cbSize: size, dwFlags: flags, hwndTrack: self.window, dwHoverTime: 0 };
        let _ = unsafe { TrackMouseEvent(&mut track) };
    }

    fn set_hover(&self, button: Option<Button>) {
        let action = button.map(|b| b.action);
        if self.hover.replace(action) == action {
            return;
        }
        self.redraw();
        let hint = action.map(Action::hint).unwrap_or_default();
        let mut text: Vec<u16> = hint.encode_utf16().chain(Some(0)).collect();
        let rect = button.filter(|_| !hint.is_empty()).map_or(RECT::default(), |b| self.pixels(b.area));
        let info = tip_info(self.window, rect, &mut text);
        unsafe {
            SendMessageW(self.tip, TTM_UPDATETIPTEXTW, None, Some(LPARAM(&info as *const _ as isize)));
            SendMessageW(self.tip, TTM_NEWTOOLRECTW, None, Some(LPARAM(&info as *const _ as isize)));
        }
    }

    /// 滚轮：在日志上滚日志，其余地方滚整个控制台。
    fn wheel(&self, delta: i32, point: POINT) {
        if self.active.get() != 0 {
            return;
        }
        let scale = self.scale();
        let (x, y) = (point.x as f32 / scale, point.y as f32 / scale);
        if self.log_area.get().is_some_and(|a| contains(&a, x, y)) {
            let total = self.link.board().log.len();
            let visible = self.log_lines.get();
            if total > visible {
                let lines = (delta.abs() / 40).max(1) as usize;
                let now = self.log_scroll.get();
                let next = if delta > 0 { (now + lines).min(total - visible) } else { now.saturating_sub(lines) };
                if next != now {
                    self.log_scroll.set(next);
                    self.redraw();
                }
                return;
            }
        }
        let content = self.content_rect();
        let viewport = (content.bottom - content.top) as f32 / scale;
        let limit = (self.content_height.get() - viewport).max(0.0);
        let next = (self.scroll.get() - delta as f32 / 120.0 * 56.0).clamp(0.0, limit);
        if next != self.scroll.get() {
            self.scroll.set(next);
            self.redraw();
        }
    }

    fn shortcut(&self, shortcut: Shortcut) {
        match shortcut {
            Shortcut::NewTab => {
                self.new_tab();
            }
            Shortcut::CloseTab => {
                let active = self.active.get();
                if active != 0 {
                    self.close_tab(active);
                }
            }
            Shortcut::NextTab => self.cycle(1),
            Shortcut::PreviousTab => self.cycle(-1),
            Shortcut::ReopenTab => self.reopen_tab(),
            Shortcut::Nth(n) => self.nth(n),
            Shortcut::LastTab => {
                let last = self.tabs.borrow().last().map_or(0, |t| t.id);
                self.activate(last);
            }
        }
    }

    /// 某个按钮在屏幕上的位置，菜单就弹在它下面。
    fn screen_rect(&self, action: Action) -> Option<RECT> {
        let button = self.buttons.borrow().iter().find(|b| b.action == action).copied()?;
        let r = self.pixels(button.area);
        let (mut a, mut b) = (POINT { x: r.left, y: r.top }, POINT { x: r.right, y: r.bottom });
        unsafe {
            let _ = ClientToScreen(self.window, &mut a);
            let _ = ClientToScreen(self.window, &mut b);
        }
        Some(RECT { left: a.x, top: a.y, right: b.x, bottom: b.y })
    }

    fn perform(&self, action: Action) {
        let url = self.state.borrow().url.clone();
        match action {
            Action::Console | Action::ToConsole => self.activate(0),
            Action::Tab(id) => self.activate(id),
            Action::CloseTab(id) => self.close_tab(id),
            Action::NewTab | Action::OpenInApp => {
                self.new_tab();
            }
            Action::Open(site) => {
                self.open_site(site);
            }
            Action::TabInBrowser(id) => self.tab_in_browser(id),
            Action::RefreshAccount => self.account.send(account::Command::Refresh { force: true }),
            Action::ChangeWorkspace => self.change_workspace(),
            Action::Language => self.show_lang_menu(),
            Action::CopyLog => self.copy_log(),
            Action::OpenLogFolder => self.open_log_folder(),
            Action::InstallRuntime => self.start_install(),
            Action::SignIn => self.sign_in(),
            Action::Pill => self.pill_clicked(),
            Action::OpenMenu | Action::MoreMenu => self.toggle_menu(action),
            Action::OpenBrowser => {
                if !shell::open(&url) {
                    self.say(t!("没能打开系统浏览器"));
                }
            }
            Action::Update => self.request(Confirm::Update),
            Action::Row(index) => self.row_clicked(index),
            Action::TrimNow => self.trim_now(),
            Action::OpenLogs => {
                shell::reveal(&logfile::current_file(&self.paths.logs));
            }
            Action::Restart => self.request(Confirm::Restart),
            Action::Retry => self.link.send(Command::Restart { any_port: false }),
            Action::GoBack => {
                let version = self.state.borrow().previous.clone();
                self.link.send(Command::Install { version });
            }
            Action::CancelUpdate => {
                self.link.send(Command::CancelUpdate);
                self.say(t!("正在取消更新…"));
            }
            Action::AnotherBackend => self.link.send(Command::Restart { any_port: true }),
            Action::ToTray => self.go_background(),
            Action::RetryTab(id) => self.retry_tab(id),
            Action::Close => self.request(Confirm::Quit),
            Action::Minimize => {
                let _ = unsafe { ShowWindow(self.window, SW_MINIMIZE) };
            }
            Action::Maximize => {
                let mode = if unsafe { IsZoomed(self.window) }.as_bool() { SW_RESTORE } else { SW_MAXIMIZE };
                let _ = unsafe { ShowWindow(self.window, mode) };
            }
        }
    }

    /// 状态胶囊：回到控制台；有等着批准的请求就直接拿出来问。
    fn pill_clicked(&self) {
        self.activate(0);
        let first = self.requests.borrow().iter().find(|r| !r.answering).map(|r| r.event_id.clone());
        if let Some(event_id) = first {
            self.ask_request(&event_id);
        }
    }

    fn row_clicked(&self, index: usize) {
        let target = self.targets.borrow().get(index).cloned();
        match target {
            Some(Target::Tab(id)) => self.activate(id),
            Some(Target::Answer(event)) => self.ask_request(&event),
            Some(Target::Open) => {
                self.new_tab();
            }
            None => {}
        }
    }

    // ---------- 菜单 ----------

    fn toggle_menu(&self, action: Action) {
        if self.menu.get() == Some(action) {
            popup::close(if action == Action::OpenMenu { Tag::OpenMenu } else { Tag::MoreMenu });
            return;
        }
        // 刚才那一下点击已经把菜单关掉了，不要又打开
        if self.menu_closed.get().is_some_and(|(a, at)| a == action && at.elapsed() < Duration::from_millis(300)) {
            return;
        }
        let (Some(kit), Some(anchor)) = (self.kit(), self.screen_rect(action)) else { return };
        let (tag, menu) = if action == Action::OpenMenu { (Tag::OpenMenu, self.open_menu()) } else { (Tag::MoreMenu, self.more_menu()) };
        popup::show(self.window, kit, self.theme.get(), tag, popup::Content::Menu(menu), Place::Below(anchor));
        self.menu.set(Some(action));
        self.redraw();
    }

    /// “在 APP 内打开”旁边的小箭头。
    fn open_menu(&self) -> popup::Menu {
        use popup::{Entry, Item};
        let t = self.theme.get();
        let mut items = vec![
            // 网页会自己回到上次看的会话，所以不叫“首页”
            Item::Entry(Entry { id: 1, icon: Some(icon::PLUS), label: t!("新标签页").into(), hint: "Ctrl+T".into(), ..Default::default() }),
            Item::Entry(Entry { id: 2, icon: Some(icon::EXTERNAL), label: t!("在浏览器中打开").into(), ..Default::default() }),
            Item::Entry(Entry { id: 3, icon: Some(icon::LINK), label: t!("复制访问链接").into(), hint: t!("仅限本机").into(), ..Default::default() }),
            Item::Line,
            // 点名字在 APP 里打开；行尾两个小按钮：用浏览器打开、复制链接（图标和上面两项一样）
            Item::Caption(t!("DeepSeek 网页").into(), t!("点名字在 APP 里打开").into()),
        ];
        for (id, site) in [(5, Site::Chat), (6, Site::Platform), (7, Site::Docs)] {
            let (path, label, hint) = site_entry(site);
            let extras = vec![(SITE_BROWSER + id, icon::EXTERNAL), (SITE_COPY + id, icon::LINK)];
            items.push(Item::Entry(Entry { id, icon: Some(path), label: label.into(), hint: hint.into(), extras, ..Default::default() }));
        }
        let looks = self.tab_looks();
        if !looks.is_empty() {
            items.push(Item::Line);
            items.push(Item::Caption(t!("已打开的标签页").into(), t!("点一下切过去").into()));
            for look in looks {
                let dot = match look.dot {
                    _ if look.asleep => t.faint,
                    crate::view::Dot::Running => t.good,
                    crate::view::Dot::Waiting => t.warn,
                    crate::view::Dot::None => t.line,
                };
                let hint = if look.asleep { t!("已休眠") } else if self.active.get() == look.id { t!("当前") } else { "" };
                // 网站标签用网站图标，DSH 标签用状态点
                let (icon, dot) = match look.mark {
                    Some(mark) => (Some(mark), None),
                    None => (None, Some(dot)),
                };
                items.push(Item::Entry(Entry { id: 100 + look.id as usize, icon, dot, label: look.title, hint: hint.into(), ..Default::default() }));
            }
        }
        if let Some(last) = self.closed.borrow().last() {
            items.push(Item::Line);
            let label = t!("重新打开「{label}」", label = short(&last.label, 14));
            items.push(Item::Entry(Entry { id: 4, icon: Some(icon::RESTART), label, hint: "Ctrl+Shift+T".into(), ..Default::default() }));
        }
        popup::Menu { header: None, items, width: 344.0, row: 36.0 }
    }

    /// 右键点标签弹出的菜单：用浏览器打开、复制链接、重新加载、关闭。
    fn tab_menu(&self, id: u32, point: POINT) {
        use popup::{Entry, Item};
        let Some(kit) = self.kit() else { return };
        let Some(dsh) = self.tabs.borrow().iter().find(|t| t.id == id).map(|t| t.is_dsh()) else { return };
        // DSH 页面的链接带登录令牌，和下拉菜单里一样提醒只在本机用
        let (copy, hint) = if dsh { (t!("复制访问链接"), t!("仅限本机")) } else { (t!("复制链接"), "") };
        let items = vec![
            Item::Entry(Entry { id: 1, icon: Some(icon::EXTERNAL), label: t!("在浏览器中打开").into(), ..Default::default() }),
            Item::Entry(Entry { id: 2, icon: Some(icon::LINK), label: copy.into(), hint: hint.into(), ..Default::default() }),
            Item::Line,
            Item::Entry(Entry { id: 3, icon: Some(icon::RESTART), label: t!("重新加载").into(), hint: "F5".into(), ..Default::default() }),
            Item::Entry(Entry { id: 4, icon: Some(icon::CLOSE), label: t!("关闭标签页").into(), hint: "Ctrl+W".into(), ..Default::default() }),
        ];
        self.menu_tab.set(id);
        let menu = popup::Menu { header: None, items, width: 248.0, row: 36.0 };
        popup::show(self.window, kit, self.theme.get(), Tag::TabMenu, popup::Content::Menu(menu), Place::At(point));
    }

    fn tab_menu_chosen(&self, choice: usize) {
        let id = self.menu_tab.get();
        match choice {
            1 => self.tab_in_browser(id),
            2 => match self.tab_link(id) {
                Some(address) => self.copy_site_link(&address, &tabs::site_label(&address)),
                None => self.copy_access_link(),
            },
            3 => self.reload_tab(id),
            4 => self.close_tab(id),
            _ => {}
        }
    }

    /// DSH 的访问链接带登录令牌，复制时提醒一句。
    fn copy_access_link(&self) {
        let url = self.state.borrow().url.clone();
        let done = !url.is_empty() && shell::copy(self.window, &url);
        self.say(if done { t!("访问链接已复制，里面带登录令牌，只在本机使用，不要发给别人") } else { t!("复制失败，剪贴板被其他程序占用") });
    }

    fn copy_site_link(&self, url: &str, name: &str) {
        if shell::copy(self.window, url) {
            self.say(&t!("已复制「{name}」的链接", name = name));
        } else {
            self.say(t!("复制失败，剪贴板被其他程序占用"));
        }
    }

    fn more_menu(&self) -> popup::Menu {
        use popup::{Entry, Item};
        let state = self.state.borrow();
        let mut items = vec![
            Item::Entry(Entry { id: 1, icon: Some(icon::TRAY), label: t!("收到托盘").into(), hint: t!("后端继续运行").into(), ..Default::default() }),
            Item::Entry(Entry { id: 2, icon: Some(icon::SQUEEZE), label: t!("立即释放内存").into(), ..Default::default() }),
            Item::Entry(Entry { id: 3, icon: Some(icon::FOLDER), label: t!("日志文件夹").into(), ..Default::default() }),
            Item::Entry(Entry { id: 4, icon: Some(icon::RESTART), label: t!("重启后端").into(), ..Default::default() }),
        ];
        if !state.update.is_empty() {
            let label = t!("更新到 DSH {update}", update = state.update);
            items.push(Item::Entry(Entry { id: 5, icon: Some(icon::TAG), label, ..Default::default() }));
        }
        items.push(Item::Line);
        items.push(Item::Entry(Entry {
            id: 7,
            icon: Some(icon::FOLDER),
            label: t!("更改工作区…").into(),
            hint: t!("AI 干活的地方").into(),
            ..Default::default()
        }));
        items.push(Item::Line);
        items.push(Item::Entry(Entry { id: 9, icon: Some(icon::POWER), label: t!("退出鲸舱").into(), ..Default::default() }));
        popup::Menu { header: None, items, width: 320.0, row: 36.0 }
    }

    /// “语言”子菜单：跟随系统，或者四种语言，当前的一种打勾。
    fn lang_menu(&self) -> popup::Menu {
        use popup::{Entry, Item};
        let now = i18n::current();
        let follow = self.config.borrow().language.is_none();
        let mut items = vec![Item::Entry(Entry {
            id: 1,
            icon: follow.then_some(icon::CHECK),
            label: t!("跟随系统").into(),
            hint: i18n::system().name().into(),
            strong: follow,
            ..Default::default()
        })];
        for (index, lang) in Lang::ALL.iter().enumerate() {
            let checked = !follow && *lang == now;
            items.push(Item::Entry(Entry {
                id: index + 2,
                icon: checked.then_some(icon::CHECK),
                label: lang.name().into(),
                hint: lang.code().to_uppercase(),
                strong: checked,
                ..Default::default()
            }));
        }
        popup::Menu { header: None, items, width: 240.0, row: 36.0 }
    }

    fn show_lang_menu(&self) {
        let (Some(kit), Some(anchor)) = (self.kit(), self.screen_rect(Action::Language)) else { return };
        popup::show(self.window, kit, self.theme.get(), Tag::LangMenu, popup::Content::Menu(self.lang_menu()), Place::Above(anchor));
    }

    /// 换界面语言：所有文字下次重画时按新语言走，绘图工具要重建（字体不同）。
    fn change_language(&self, lang: Lang) {
        {
            let mut config = self.config.borrow_mut();
            config.language = Some(lang.code().to_string());
            if let Err(e) = config::save(&self.paths, &config) {
                harness::log!("设置存不下来：{e}");
            }
        }
        self.apply_language(lang);
        self.note(&t!("界面语言已改成{language}", language = lang.name()));
    }

    /// 跟随系统：清掉保存的语言，立刻用系统界面语言，下次启动也跟系统。
    fn follow_system_language(&self) {
        {
            let mut config = self.config.borrow_mut();
            config.language = None;
            if let Err(e) = config::save(&self.paths, &config) {
                harness::log!("设置存不下来：{e}");
            }
        }
        let lang = i18n::system();
        self.apply_language(lang);
        self.note(&t!("界面语言跟随系统：{language}", language = lang.name()));
    }

    fn apply_language(&self, lang: Lang) {
        if i18n::current() == lang {
            self.redraw();
            return;
        }
        i18n::set(lang);
        // 菜单和询问框里还是旧字，先关掉
        popup::close_all();
        self.menu.set(None);
        self.kit.replace(None);
        let title = HSTRING::from(i18n::app_name());
        let _ = unsafe { SetWindowTextW(self.window, &title) };
        self.link.send(Command::Lang(lang.code()));
        self.show_tray();
        self.redraw();
    }

    /// 失败页和更新页的日志块交给原生编辑框；这一层负责摆放、主题和自动跟随。
    fn update_log_box(&self, log: Option<(Area, String)>) {
        let kind = match self.state.borrow().phase {
            Phase::Failed => 1,
            Phase::Updating => 2,
            _ => 0,
        };
        let mut slot = self.log_box.borrow_mut();
        let Some((area, text)) = log else {
            if let Some(box_) = slot.as_mut() {
                box_.hide();
            }
            self.log_kind.set(0);
            self.log_paused.set(false);
            self.shown_log.borrow_mut().clear();
            return;
        };
        let switched = self.log_kind.get() != kind;
        if switched {
            self.shown_log.borrow_mut().clear();
        }
        let rect = self.pixels(area);
        if slot.is_none() {
            *slot = crate::logbox::LogBox::new(self.window, self.instance);
        }
        let Some(box_) = slot.as_mut() else { return };
        let theme = self.theme.get();
        let background = if kind == 2 { theme.page } else { theme.card };
        box_.place(rect, theme, self.dpi.get(), background);
        let changed = *self.shown_log.borrow() != text;
        let follow = switched || (!box_.has_selection() && box_.at_bottom());
        if (changed || switched) && follow {
            box_.set_text(&text, true);
            self.shown_log.replace(text);
            self.log_paused.set(false);
        } else {
            // 用户正在看旧日志或选文字：先不覆盖，滚回底部或取消选区后自动追上
            self.log_paused.set(!box_.at_bottom() || box_.has_selection());
        }
        self.log_kind.set(kind);
    }

    fn log_box_colors(
        &self,
        hdc: windows::Win32::Graphics::Gdi::HDC,
        window: HWND,
    ) -> Option<windows::Win32::Graphics::Gdi::HBRUSH> {
        let slot = self.log_box.borrow();
        let box_ = slot.as_ref()?;
        (box_.window() == window).then(|| box_.colors(hdc))
    }

    /// 复制日志：失败页复制整段错误和最近的输出，正常页复制控制台日志。
    fn copy_log(&self) {
        let text = {
            let state = self.state.borrow();
            if state.error.is_empty() {
                self.link.board().log.iter().cloned().collect::<Vec<_>>().join("\n")
            } else {
                state.error.clone()
            }
        };
        if text.is_empty() {
            return;
        }
        if shell::copy(self.window, &text) {
            self.say(t!("日志已复制"));
        } else {
            self.say(t!("复制失败，剪贴板被其他程序占用"));
        }
    }

    fn open_log_folder(&self) {
        if !shell::open(&self.paths.logs.to_string_lossy()) {
            self.say(t!("没能打开日志文件夹"));
        }
    }

    /// 在后台线程里下载 Node、安装 DSH；进度通过 WM_APP_SETUP 回到界面。
    fn start_install(&self) {
        {
            let mut setup = self.setup.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if setup.running {
                return;
            }
            setup.running = true;
            setup.step = 0;
            setup.percent = 0.0;
            setup.message = t!("准备安装…").into();
            setup.error.clear();
            setup.config = None;
        }
        let state = self.setup.clone();
        let paths = self.paths.clone();
        let config = self.config.borrow().clone();
        let window = self.window.0 as isize;
        std::thread::spawn(move || {
            let result = {
                let mut report = |progress: harness::install::Progress| {
                    if let Ok(mut setup) = state.lock() {
                        setup.running = true;
                        setup.step = progress.step;
                        setup.percent = progress.percent;
                        setup.message = progress.message;
                    }
                    let _ = unsafe { PostMessageW(Some(HWND(window as *mut _)), WM_APP_SETUP, WPARAM(0), LPARAM(0)) };
                };
                harness::install::install(&paths, &config, &mut report)
            };
            if let Ok(mut setup) = state.lock() {
                setup.running = false;
                match result {
                    Ok(config) => {
                        setup.step = 4;
                        setup.percent = 100.0;
                        setup.message = t!("安装完成，正在启动…").into();
                        setup.config = Some(config);
                    }
                    Err(e) => setup.error = e,
                }
            }
            let _ = unsafe { PostMessageW(Some(HWND(window as *mut _)), WM_APP_SETUP, WPARAM(0), LPARAM(0)) };
        });
        self.redraw();
    }

    /// 选一个文件夹当 AI 的工作区。改了要重启后端才生效。
    fn change_workspace(&self) {
        let Some(dir) = self.pick_folder() else { return };
        let path = dir.display().to_string();
        let current = self.state.borrow().workspace.clone();
        if !current.is_empty() && current.eq_ignore_ascii_case(&path) {
            self.say(t!("工作区没有变"));
            return;
        }
        let lines = self.busy_lines();
        let detail = if lines.is_empty() {
            t!("新会话会在 {path} 里干活。后端要重启一次才会用新的工作区。", path = path)
        } else {
            t!(
                "新会话会在 {path} 里干活。后端要重启一次，下面 {count} 个正在运行的任务会被中断，对话记录会保留。",
                path = path,
                count = lines.len()
            )
        };
        let shown: Vec<Line> = lines.iter().take(6).map(|(dot, title, state)| Line { dot: *dot, title, state }).collect();
        let choices = [
            Choice { id: 1, text: t!("更改工作区"), style: Style::Primary },
            Choice { id: 0, text: t!("取消"), style: Style::Plain },
        ];
        let spec = Spec {
            width: 460.0,
            tone: if lines.is_empty() { Tone::Info } else { Tone::Warn },
            icon: icon::FOLDER,
            headline: t!("更改工作区？"),
            detail: &detail,
            block: "",
            facts: &[],
            lines: &shown,
            note: "",
            choices: &choices,
            bar: false,
            focus: if lines.is_empty() { 0 } else { 1 },
            foot: "",
            tag: 0,
        };
        if self.ask(&spec) == Some(1) {
            {
                let mut config = self.config.borrow_mut();
                config.workspace = Some(dir.clone());
                if let Err(e) = config::save(&self.paths, &config) {
                    self.note(&t!("设置存不下来：{e}", e = e));
                    return;
                }
            }
            self.note(&t!("工作区改成 {path}", path = path));
            self.link.send(Command::Restart { any_port: false });
        }
    }

    /// 系统的“选择文件夹”对话框。
    fn pick_folder(&self) -> Option<PathBuf> {
        unsafe {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let options = dialog.GetOptions().ok()?;
            dialog.SetOptions(options | FOS_PICKFOLDERS).ok()?;
            // 用户点了取消，这里返回错误
            dialog.Show(Some(self.window)).ok()?;
            let item = dialog.GetResult().ok()?;
            let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let text = name.to_string().ok();
            CoTaskMemFree(Some(name.0.cast()));
            text.map(PathBuf::from)
        }
    }

    fn popup_chosen(&self, tag: Tag, id: usize) {
        if id == popup::CLOSED {
            // 换内容时会先关掉旧的再开新的，旧的关掉的消息晚到，这时新的已经开着了
            if popup::is_open(tag) {
                return;
            }
            match tag {
                Tag::OpenMenu | Tag::MoreMenu => {
                    let action = if tag == Tag::OpenMenu { Action::OpenMenu } else { Action::MoreMenu };
                    if self.menu.get() == Some(action) {
                        self.menu.set(None);
                        self.menu_closed.set(Some((action, Instant::now())));
                        self.redraw();
                    }
                }
                Tag::Toast => self.toast_until.set(None),
                Tag::Alert => self.alerted.borrow_mut().clear(),
                Tag::TrayMenu | Tag::TabMenu | Tag::LangMenu => {}
            }
            return;
        }
        match (tag, id) {
            (Tag::OpenMenu, 1) => {
                self.new_tab();
            }
            (Tag::OpenMenu, 2) => self.perform(Action::OpenBrowser),
            (Tag::OpenMenu, 3) => self.copy_access_link(),
            (Tag::OpenMenu, 4) => self.reopen_tab(),
            (Tag::OpenMenu, n @ 5..=7) => self.perform(Action::Open(menu_site(n))),
            (Tag::OpenMenu, n) if (SITE_BROWSER + 5..=SITE_BROWSER + 7).contains(&n) => {
                if !shell::open(menu_site(n - SITE_BROWSER).url()) {
                    self.say(t!("没能打开系统浏览器"));
                }
            }
            (Tag::OpenMenu, n) if (SITE_COPY + 5..=SITE_COPY + 7).contains(&n) => {
                let site = menu_site(n - SITE_COPY);
                self.copy_site_link(site.url(), site_entry(site).1);
            }
            (Tag::OpenMenu, n) if n >= 100 => self.activate((n - 100) as u32),
            (Tag::TabMenu, n) => self.tab_menu_chosen(n),
            (Tag::MoreMenu, 1) => self.go_background(),
            (Tag::MoreMenu, 2) => self.trim_now(),
            (Tag::MoreMenu, 3) => self.perform(Action::OpenLogs),
            (Tag::MoreMenu, 4) => self.request(Confirm::Restart),
            (Tag::MoreMenu, 5) => self.request(Confirm::Update),
            (Tag::MoreMenu, 7) => self.change_workspace(),
            (Tag::MoreMenu, 9) => self.request(Confirm::Quit),
            (Tag::LangMenu, 1) => self.follow_system_language(),
            (Tag::LangMenu, n) if (2..=Lang::ALL.len() + 1).contains(&n) => self.change_language(Lang::ALL[n - 2]),
            (Tag::TrayMenu, _) => self.tray_menu_chosen(id),
            (Tag::Alert, _) => self.alert_chosen(id),
            (Tag::Toast, 1) => {
                popup::close(Tag::Toast);
                self.reopen_tab();
            }
            (Tag::Toast, _) => popup::close(Tag::Toast),
            _ => {}
        }
    }

    /// 窗口底部的提示条，几秒后自己消失。
    fn toast(&self, text: String, action: Option<(usize, String)>, keys: &str) {
        if !self.shown() {
            return;
        }
        let Some(kit) = self.kit() else { return };
        let content = popup::Content::Toast(popup::Toast { text, action, keys: keys.into() });
        popup::show(self.window, kit, self.theme.get(), Tag::Toast, content, Place::Bottom);
        self.toast_until.set(Some(Instant::now() + TOAST_TIME));
    }

    fn say(&self, text: &str) {
        harness::log!("{text}");
        self.toast(text.to_string(), None, "");
    }

    /// 记一笔：写进日志文件，也显示在控制台的日志里。
    fn note(&self, text: &str) {
        harness::log!("{text}");
        let mut board = self.link.board();
        board.log.push_back(format!("{}  {text}", clock()));
        while board.log.len() > 500 {
            board.log.pop_front();
        }
    }

    // ---------- 状态更新 ----------

    fn update(&self) {
        let new = self.link.board().snapshot.clone();
        let old = self.state.replace(new.clone());
        self.track_startup(&old, &new);
        if new.phase == Phase::Ready {
            if old.phase != Phase::Ready || old.url != new.url {
                self.bridge.send(bridge::Command::Url(new.url.clone()));
            }
            if old.phase != Phase::Ready || old.url != new.url || old.dsh_version != new.dsh_version {
                self.account.send(account::Command::Backend { url: new.url.clone(), version: new.dsh_version.clone() });
            }
            // 后端换了地址或者重启过，页面要重新打开；只是和守护的连接闪断一下就不用
            let serving = (new.url.clone(), new.node_pid);
            if *self.served.borrow() != serving {
                self.served.replace(serving);
                self.url_changed(&new.url);
            }
            if old.phase != Phase::Ready && self.tell_ready.replace(false) {
                if let Some(tray) = self.tray() {
                    tray.notify(t!("鲸舱已就绪"), t!("后端已经启动好了，单击托盘图标打开控制台"));
                }
            }
        } else if old.phase == Phase::Ready {
            self.bridge.send(bridge::Command::Url(String::new()));
            self.account.send(account::Command::Backend { url: String::new(), version: String::new() });
        }
        if old.phase != new.phase {
            self.sync_pages();
            self.review();
            self.redraw();
        }
        self.refresh_tray();
        let last = self.link.board().log.back().cloned().unwrap_or_default();
        let log_changed = *self.last_log.borrow() != last;
        if log_changed {
            self.last_log.replace(last);
        }
        if !new.same_state(&old) || log_changed {
            self.redraw_console();
            self.redraw_strip();
        }
    }

    fn track_startup(&self, old: &Snapshot, new: &Snapshot) {
        let mut started = self.started.borrow_mut();
        let again = !matches!(new.phase, Phase::Ready | Phase::Failed | Phase::Updating) && matches!(old.phase, Phase::Ready | Phase::Failed | Phase::Updating);
        if again {
            *started = Startup::new();
        }
        let now = started.began.elapsed().as_secs_f32();
        let ready = new.phase == Phase::Ready;
        if started.done[0].is_none() && (!new.dsh_version.is_empty() || new.node_pid != 0 || ready) {
            started.done[0] = Some(now);
        }
        if started.done[1].is_none() && started.done[0].is_some() && (new.node_pid != 0 || ready) {
            started.done[1] = Some(now);
        }
        if started.done[2].is_none() && started.done[1].is_some() && ready {
            started.done[2] = Some(now);
        }
    }

    fn timer(&self, id: usize) {
        match id {
            TIMER_TICK => {
                let tick = self.ticks.get().wrapping_add(1);
                self.ticks.set(tick);
                if self.toast_until.get().is_some_and(|until| Instant::now() >= until) {
                    self.toast_until.set(None);
                    popup::close(Tag::Toast);
                }
                self.retry_tabs();
                if tick % 2 == 0 {
                    self.check_outside();
                }
                if tick % 3 == 0 {
                    self.sample_memory();
                    self.check_idle();
                }
                if tick % 10 == 0 {
                    self.sleep_tabs();
                }
                if tick % 30 == 0 {
                    // “N 分钟前”这类文字要跟着变
                    self.refresh_alert();
                }
                if !self.shown() {
                    return;
                }
                // 随时记住位置，窗口被误杀后能原样恢复
                self.save_window();
                self.redraw_console();
            }
            TIMER_ANIMATE => {
                if !self.shown() {
                    self.pace_animation();
                    return;
                }
                // 逐块画完，合在一起会连中间不动的部分也重画
                let moving = self.moving.borrow().clone();
                for spot in moving {
                    unsafe {
                        let _ = InvalidateRect(Some(self.window), Some(&self.pixels(spot)), false);
                        let _ = UpdateWindow(self.window);
                    }
                }
            }
            TIMER_EXIT => self.finish(),
            _ => {}
        }
    }

    // ---------- 内存 ----------

    fn sample_memory(&self) {
        let ids = self.environment.borrow().as_ref().map(web::processes).unwrap_or_default();
        let pages = web::memory(&ids);
        let guard = self.state.borrow().guard_pid as u32;
        let shell = proc::memory(std::process::id()) + if guard != 0 { proc::memory(guard) } else { 0 };
        self.memory.set(Memory { node: 0, pages, shell });
    }

    /// 没有任务、没有批准、没有页面，空闲够久就让后端交还暂时用不着的内存。
    fn check_idle(&self) {
        let idle = {
            let state = self.state.borrow();
            let running = self.sessions.borrow().iter().any(|s| s.running);
            state.phase == Phase::Ready
                && self.bridge_up.get()
                && !running
                && state.running.unwrap_or(0) == 0
                && state.tasks.is_empty()
                && self.requests.borrow().is_empty()
                // DeepSeek 网站的标签不用后端，不算；休眠的 DSH 标签算开着
                && !self.tabs.borrow().iter().any(|t| t.is_dsh())
                && !self.outside_pages.get()
        };
        if !idle {
            self.idle_since.set(None);
            self.trimmed.set(false);
            return;
        }
        let since = self.idle_since.get().unwrap_or_else(Instant::now);
        self.idle_since.set(Some(since));
        if !self.trimmed.get() && since.elapsed() >= IDLE_TRIM {
            self.trimmed.set(true);
            self.note(t!("没有任务和页面已经 5 分钟，压缩后端内存"));
            self.link.send(Command::Trim);
        }
    }

    fn trim_now(&self) {
        if self.state.borrow().phase != Phase::Ready {
            return;
        }
        self.trim_asked.set(true);
        self.link.send(Command::Trim);
    }

    fn trimmed(&self, freed_mb: usize) {
        proc::trim(std::process::id());
        self.note(&t!("已压缩后端内存，释放约 {freed_mb} MB", freed_mb = freed_mb));
        if self.trim_asked.replace(false) {
            // 上面已经记过日志，这里只弹提示
            self.toast(t!("已释放约 {freed_mb} MB 内存，用到时会自动取回", freed_mb = freed_mb), None, "");
        }
        self.sample_memory();
        self.redraw_console();
    }

    // ---------- 显示、收起与退出 ----------

    /// 窗口看得见：没有收到托盘，也没有最小化。
    fn shown(&self) -> bool {
        !self.hidden.get() && !unsafe { IsIconic(self.window) }.as_bool()
    }

    fn first_show(&self, saved: &Value, recovered: bool) {
        unsafe {
            // 仅供自动测试：指定位置并且不抢焦点
            if let Ok(place) = std::env::var("DSH_HARNESS_WINDOW") {
                let n: Vec<i32> = place.split(',').filter_map(|p| p.trim().parse().ok()).collect();
                if let [x, y, width, height] = n[..] {
                    let _ = SetWindowPos(self.window, None, x, y, width, height, SWP_NOZORDER | SWP_NOACTIVATE);
                    let _ = ShowWindow(self.window, SW_SHOWNOACTIVATE);
                    let _ = ShowWindow(self.window, SW_SHOWNOACTIVATE);
                    return;
                }
            }
            let number = |key: &str| saved[key].as_i64().map(|n| n as i32);
            let maximized = saved["maximized"] == json!(true);
            if let (Some(left), Some(top), Some(right), Some(bottom)) = (number("left"), number("top"), number("right"), number("bottom")) {
                if right - left >= 300 && bottom - top >= 200 {
                    // 显示器变了、位置落到屏幕外时，系统会自动挪回来
                    let place = WINDOWPLACEMENT {
                        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                        showCmd: SW_HIDE.0 as u32,
                        rcNormalPosition: RECT { left, top, right, bottom },
                        ..Default::default()
                    };
                    let _ = SetWindowPlacement(self.window, &place);
                }
            }
            let mode = match (maximized, recovered) {
                (true, _) => SW_SHOWMAXIMIZED,
                // 自动恢复的窗口不抢焦点，用户可能正在别处打字
                (false, true) => SW_SHOWNOACTIVATE,
                (false, false) => SW_SHOWNORMAL,
            };
            // 启动它的程序可能指定了“隐藏”或“最小化”，而系统只在第一次调用时听它的，所以调两次
            let _ = ShowWindow(self.window, mode);
            let _ = ShowWindow(self.window, mode);
            if !recovered {
                let _ = SetForegroundWindow(self.window);
            }
        }
    }

    fn resized(&self, minimized: bool) {
        self.sync_pages();
        if minimized {
            popup::close(Tag::Toast);
        } else {
            self.place_pages();
            popup::follow();
            self.redraw();
        }
        self.review();
        self.pace_animation();
    }

    fn bring_up(&self) {
        unsafe {
            if self.hidden.replace(false) {
                harness::log!("从托盘恢复窗口");
                self.link.send(Command::Pace(ACTIVE_PACE));
                self.bridge.send(bridge::Command::Pace(Duration::from_secs(4)));
                self.account.send(account::Command::Pace(account::ACTIVE_PACE));
                let _ = ShowWindow(self.window, SW_SHOW);
            } else if IsIconic(self.window).as_bool() {
                let _ = ShowWindow(self.window, SW_RESTORE);
            }
            let _ = SetForegroundWindow(self.window);
        }
        self.sync_pages();
        self.place_pages();
        self.review();
        self.console_seen();
        self.redraw();
    }

    /// 只留托盘图标，后端和任务照常运行；标签页留着，回来时页面原样还在。
    fn go_background(&self) {
        if self.hidden.get() {
            return;
        }
        self.note(t!("窗口已收到托盘，后端和任务照常运行"));
        self.save_window();
        popup::close(Tag::Toast);
        popup::close(Tag::OpenMenu);
        popup::close(Tag::MoreMenu);
        let _ = unsafe { ShowWindow(self.window, SW_HIDE) };
        self.hidden.set(true);
        self.link.send(Command::Pace(HIDDEN_PACE));
        self.bridge.send(bridge::Command::Pace(Duration::from_secs(12)));
        self.account.send(account::Command::Pace(account::HIDDEN_PACE));
        self.sync_pages();
        self.pace_animation();
        self.review();
        // 自己也把画界面用的内存交出去
        proc::trim(std::process::id());
        if self.state.borrow().phase != Phase::Ready {
            self.tell_ready.set(true);
        }
    }

    /// 退出、重启和更新都会中断正在跑的任务，先问清楚。
    fn request(&self, what: Confirm) {
        if self.exiting.get() || self.asking.get() || dialog::showing().is_some() {
            return;
        }
        let phase = self.state.borrow().phase;
        if phase == Phase::Updating {
            // 装到一半被打断，DSH 可能就打不开了
            let choices = [Choice { id: 1, text: t!("知道了"), style: Style::Primary }];
            let spec = Spec {
                width: 440.0,
                tone: Tone::Info,
                icon: icon::INFO,
                headline: t!("正在安装 DSH，请等它完成"),
                detail: t!("中途退出可能导致 DSH 无法使用。装好后会自动启动，那时再关闭。"),
                block: "",
                facts: &[],
                lines: &[],
                note: "",
                choices: &choices,
                bar: false,
                focus: 0,
                foot: "",
                tag: 0,
            };
            self.ask(&spec);
            return;
        }
        match what {
            Confirm::Quit => self.confirm_quit(),
            Confirm::Restart => self.confirm_restart(),
            Confirm::Update => self.confirm_update(),
        }
    }

    /// 弹出询问框。窗口收在托盘里时询问框单独显示在屏幕中间。
    fn ask(&self, spec: &Spec) -> Option<i32> {
        let kit = self.kit()?;
        let owner = (!self.hidden.get()).then_some(self.window);
        // 最小化时从任务栏点关闭，先把窗口还原，否则询问框会跟着跑到屏幕外
        if owner.is_some() && unsafe { IsIconic(self.window) }.as_bool() {
            let _ = unsafe { ShowWindow(self.window, SW_RESTORE) };
        }
        self.asking.set(true);
        let answer = dialog::ask(owner, kit, self.theme.get(), spec);
        self.asking.set(false);
        // 问的期间可能来了新的批准请求
        self.review();
        answer
    }

    /// 正在跑的东西，列在退出和重启的询问框里。
    fn busy_lines(&self) -> Vec<(crate::paint::Color, String, String)> {
        let t = self.theme.get();
        let mut lines = Vec::new();
        let requests = self.requests.borrow();
        for request in requests.iter() {
            let state = if request.is_question() { t!("等你回答") } else { t!("等待批准") };
            lines.push((t.warn, self.session_title(&request.session_id), state.to_string()));
        }
        for session in self.sessions.borrow().iter().filter(|s| s.running && !s.child) {
            if !requests.iter().any(|r| r.session_id == session.id) {
                lines.push((t.good, display_title(session), t!("思考中").to_string()));
            }
        }
        let state = self.state.borrow();
        if !state.tasks.is_empty() {
            lines.push((t.brand, t!("后台程序：{tasks}", tasks = state.tasks.join(t!("、"))), t!("执行命令").to_string()));
        }
        lines
    }

    fn confirm_quit(&self) {
        const QUIT: i32 = 1;
        const TRAY: i32 = 2;
        let lines = self.busy_lines();
        let unknown = !self.bridge_up.get() && self.state.borrow().running.is_none() && self.state.borrow().phase == Phase::Ready;
        let detail = if unknown {
            t!("后端会一起停止。暂时无法确认 AI 是否在工作，如果有任务在跑，会被中断。").to_string()
        } else if lines.is_empty() {
            t!("后端会一起停止，现在没有正在运行的任务。").to_string()
        } else {
            t!("后端会一起停止，下面 {count} 个正在运行的任务会被中断。下次启动后，可以在会话里接着做。", count = lines.len())
        };
        let shown: Vec<Line> = lines.iter().take(6).map(|(dot, title, state)| Line { dot: *dot, title, state }).collect();
        let in_tray = self.hidden.get();
        let choices: Vec<Choice> = if in_tray {
            vec![Choice { id: QUIT, text: t!("退出"), style: Style::Danger }, Choice { id: 0, text: t!("取消"), style: Style::Plain }]
        } else {
            vec![
                Choice { id: QUIT, text: t!("退出"), style: Style::Danger },
                Choice { id: TRAY, text: t!("收到托盘"), style: Style::Plain },
                Choice { id: 0, text: t!("取消"), style: Style::Plain },
            ]
        };
        let foot = if in_tray { "" } else { t!("收到托盘：窗口隐藏，后端和任务照常运行，单击托盘图标就能回来。") };
        let spec = Spec {
            width: 440.0,
            tone: Tone::Danger,
            icon: icon::POWER,
            headline: t!("退出鲸舱？"),
            detail: &detail,
            block: "",
            facts: &[],
            lines: &shown,
            note: "",
            choices: &choices,
            bar: false,
            focus: 1,
            foot,
            tag: 0,
        };
        match self.ask(&spec) {
            Some(QUIT) => self.quit(),
            Some(TRAY) => self.go_background(),
            _ => {}
        }
    }

    fn confirm_restart(&self) {
        let lines = self.busy_lines();
        if lines.is_empty() && self.state.borrow().phase != Phase::Ready {
            self.link.send(Command::Restart { any_port: false });
            return;
        }
        let detail = if lines.is_empty() {
            t!("重启要十几秒，期间页面会暂时连不上。对话记录会保留。").to_string()
        } else {
            t!("下面 {count} 个正在运行的任务会被中断，对话记录会保留。", count = lines.len())
        };
        let shown: Vec<Line> = lines.iter().take(6).map(|(dot, title, state)| Line { dot: *dot, title, state }).collect();
        let choices = [Choice { id: 1, text: t!("重启"), style: Style::Danger }, Choice { id: 0, text: t!("取消"), style: Style::Plain }];
        let spec = Spec {
            width: 440.0,
            tone: Tone::Warn,
            icon: icon::RESTART,
            headline: t!("重启后端？"),
            detail: &detail,
            block: "",
            facts: &[],
            lines: &shown,
            note: "",
            choices: &choices,
            bar: false,
            focus: if lines.is_empty() { 0 } else { 1 },
            foot: "",
            tag: 0,
        };
        if self.ask(&spec) == Some(1) {
            self.note(t!("按你的要求重启后端"));
            self.link.send(Command::Restart { any_port: false });
        }
    }

    fn confirm_update(&self) {
        const GO: i32 = 1;
        const NOTES: i32 = 2;
        let (update, current) = {
            let state = self.state.borrow();
            (state.update.clone(), state.dsh_version.clone())
        };
        if update.is_empty() {
            return;
        }
        let busy = !self.busy_lines().is_empty();
        let mut detail = t!("当前是 {current}。更新要重启后端，通常需要几分钟。对话、插件和设置都会保留；如果新版启动不了，可以一键退回。", current = current);
        if busy {
            detail += t!("\n\n注意：现在更新会中断正在运行的任务。");
        }
        let headline = t!("DSH {update} 可以更新了", update = update);
        let choices = [
            Choice { id: GO, text: t!("现在更新"), style: Style::Primary },
            Choice { id: NOTES, text: t!("看看更新了什么"), style: Style::Plain },
            Choice { id: 0, text: t!("取消"), style: Style::Plain },
        ];
        let spec = Spec {
            width: 460.0,
            tone: Tone::Info,
            icon: icon::TAG,
            headline: &headline,
            detail: &detail,
            block: "",
            facts: &[],
            lines: &[],
            note: "",
            choices: &choices,
            bar: false,
            focus: if busy { 2 } else { 0 },
            foot: "",
            tag: 0,
        };
        match self.ask(&spec) {
            Some(GO) => self.link.send(Command::Install { version: update }),
            Some(NOTES) => {
                shell::open("https://github.com/deepseek-ai/deepseek-harness/releases");
            }
            _ => {}
        }
    }

    fn quit(&self) {
        harness::log!("退出");
        self.exiting.set(true);
        self.save_window();
        // 窗口立刻消失，收尾交给守护在后台完成
        let _ = unsafe { ShowWindow(self.window, SW_HIDE) };
        popup::close_all();
        drop(self.tray.take());
        self.link.send(Command::Shutdown);
        self.drop_web();
        unsafe { SetTimer(Some(self.window), TIMER_EXIT, 3000, None) };
    }

    fn finish(&self) {
        if self.exiting.get() {
            let _ = unsafe { DestroyWindow(self.window) };
        }
    }

    fn save_window(&self) {
        let mut place = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        if unsafe { GetWindowPlacement(self.window, &mut place) }.is_err() {
            return;
        }
        let r = place.rcNormalPosition;
        let maximized = place.showCmd == SW_SHOWMAXIMIZED.0 as u32 || place.flags.contains(WPF_RESTORETOMAXIMIZED);
        let state = json!({
            "left": r.left, "top": r.top, "right": r.right, "bottom": r.bottom,
            "maximized": maximized, "zoom": self.zoom.get(), "dark": self.page_dark.get(),
        });
        let text = state.to_string();
        if *self.saved.borrow() != text && std::fs::write(&self.paths.window_state, &text).is_ok() {
            *self.saved.borrow_mut() = text;
        }
    }

    /// 让当前标签拿到键盘焦点：网页标签给网页，控制台给窗口自己。
    fn focus_active(&self) {
        let page = self.active_page().filter(|_| self.shown());
        match page {
            Some(page) => page.focus(),
            None => {
                let _ = unsafe { SetFocus(Some(self.window)) };
            }
        }
    }
}

/// 标签栏右侧三个窗口按钮的点击位置代码。
fn window_button(code: usize) -> Option<Action> {
    match code as u32 {
        HTCLOSE => Some(Action::Close),
        HTMAXBUTTON => Some(Action::Maximize),
        HTMINBUTTON => Some(Action::Minimize),
        _ => None,
    }
}

/// 会话的名字；还没起名的叫“未命名会话”。
fn display_title(session: &Session) -> String {
    let title = session.title.trim();
    if title.is_empty() {
        t!("未命名会话").into()
    } else {
        title.into()
    }
}

/// ▾ 菜单里 DeepSeek 网页的几行：编号 5、6、7 是在 APP 里打开，加上这两个数是行尾的“用浏览器打开”“复制链接”。
const SITE_BROWSER: usize = 10;
const SITE_COPY: usize = 20;

fn menu_site(id: usize) -> Site {
    match id {
        5 => Site::Chat,
        6 => Site::Platform,
        _ => Site::Docs,
    }
}

/// 菜单里每个网站的图标、名字和右边的小字。
fn site_entry(site: Site) -> (&'static str, &'static str, &'static str) {
    match site {
        Site::Chat => (icon::CHAT, t!("DeepSeek 对话"), t!("网页版")),
        Site::Platform | Site::Usage | Site::TopUp => (icon::CODE, t!("DeepSeek 开放平台"), "API"),
        Site::Docs => (icon::BOOK, t!("DeepSeek API 文档"), t!("文档")),
    }
}

/// 太长的名字截短，末尾加省略号。
fn short(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        text.to_string()
    } else {
        format!("{}…", text.chars().take(limit).collect::<String>())
    }
}
