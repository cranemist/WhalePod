//! 外壳的样子：标签栏、按钮这些小部件，以及画面要用的数据。
//! 配色取自官方 DSH 网页的颜色变量，让外壳看起来是它的一部分，而不是另一个程序。
//! 控制台页面本身在 `console.rs`。

use std::collections::VecDeque;

use windows::core::w;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};

use crate::link::{Phase, Snapshot};
use crate::paint::{area, contains, fade, rgb, Align, Area, Canvas, Color, Font};

#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    /// 标签栏。
    pub strip: Color,
    /// 页面底色，和网页正文同色。
    pub page: Color,
    /// 弹窗底部的按钮区。
    pub side: Color,
    pub card: Color,
    pub line: Color,
    pub text: Color,
    pub dim: Color,
    pub faint: Color,
    pub brand: Color,
    /// 内存条里“页面”那一段。
    pub brand2: Color,
    pub link: Color,
    pub good: Color,
    pub good_text: Color,
    pub good_bg: Color,
    pub warn: Color,
    pub warn_text: Color,
    pub warn_bg: Color,
    pub blue_bg: Color,
    pub bad: Color,
    pub bad_bg: Color,
    /// 主按钮：浅色主题近黑，深色主题近白，和官方一致。
    pub button: Color,
    pub button_text: Color,
    /// 菜单和弹窗。
    pub pop: Color,
    /// 安装/更新页的深色品牌头。
    pub hero: Color,
    pub hero_text: Color,
    pub hero_dim: Color,
    pub hero_track: Color,
}

const LIGHT: Theme = Theme {
    dark: false,
    strip: rgb(0xeceef2),
    page: rgb(0xffffff),
    side: rgb(0xf9fafb),
    card: rgb(0xf5f7fa),
    line: rgb(0xe9ecf2),
    text: rgb(0x0f1115),
    dim: rgb(0x61666b),
    faint: rgb(0x81858c),
    brand: rgb(0x4176e6),
    brand2: rgb(0xa9c0f2),
    link: rgb(0x2f62cc),
    good: rgb(0x1f9d63),
    good_text: rgb(0x17784b),
    good_bg: rgb(0xe7f5ee),
    warn: rgb(0xb4690e),
    warn_text: rgb(0x9a5a0b),
    warn_bg: rgb(0xfcf1e2),
    blue_bg: rgb(0xecf1fd),
    bad: rgb(0xc8393a),
    bad_bg: rgb(0xfbeaea),
    button: rgb(0x0f1115),
    button_text: rgb(0xffffff),
    pop: rgb(0xffffff),
    hero: rgb(0x141518),
    hero_text: rgb(0xf7fafc),
    hero_dim: rgb(0xa4a7ac),
    hero_track: rgb(0x2b2d31),
};

const DARK: Theme = Theme {
    dark: true,
    strip: rgb(0x0d0d0e),
    page: rgb(0x151517),
    side: rgb(0x1b1b1c),
    card: rgb(0x232324),
    line: rgb(0x2c2c2e),
    text: rgb(0xf9fafb),
    dim: rgb(0xadb2b8),
    faint: rgb(0x81858c),
    brand: rgb(0x6f9bff),
    brand2: rgb(0x3d5a96),
    link: rgb(0x8fb0ff),
    good: rgb(0x4cc38a),
    good_text: rgb(0x5fd09a),
    good_bg: rgb(0x16301f),
    warn: rgb(0xe2a64a),
    warn_text: rgb(0xebb565),
    warn_bg: rgb(0x36291a),
    blue_bg: rgb(0x1b2640),
    bad: rgb(0xff7a76),
    bad_bg: rgb(0x3a1f1f),
    button: rgb(0xf9fafb),
    button_text: rgb(0x0f1115),
    pop: rgb(0x262628),
    hero: rgb(0x0e0f10),
    hero_text: rgb(0xf2f6fb),
    hero_dim: rgb(0x9a9da2),
    hero_track: rgb(0x26282b),
};

impl Theme {
    /// 网页里选定了深浅色就照着来，否则跟随系统。
    pub fn pick(page_dark: Option<bool>) -> Theme {
        match page_dark {
            Some(true) => DARK,
            Some(false) => LIGHT,
            None => Theme::system(),
        }
    }

    fn system() -> Theme {
        // 调试版可以直接指定，方便检查两套配色
        #[cfg(debug_assertions)]
        if std::env::var("DSH_HARNESS_THEME").is_ok_and(|t| t == "dark") {
            return DARK;
        }
        let (mut value, mut size) = (0u32, 4u32);
        let read = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
                w!("AppsUseLightTheme"),
                RRF_RT_REG_DWORD,
                None,
                Some((&mut value as *mut u32).cast()),
                Some(&mut size),
            )
        };
        if read.is_ok() && value == 0 {
            DARK
        } else {
            LIGHT
        }
    }

    pub fn background(&self) -> (u8, u8, u8) {
        let byte = |v: f32| (v * 255.0).round() as u8;
        (byte(self.page.r), byte(self.page.g), byte(self.page.b))
    }

    /// 鼠标悬停和按下时叠在控件上的一层。
    pub fn overlay(&self, hover: bool, pressed: bool) -> Option<Color> {
        match (hover, pressed) {
            (_, true) => Some(fade(self.text, 0.11)),
            (true, _) => Some(fade(self.text, 0.06)),
            _ => None,
        }
    }
}

/// 线条图标，20×20 坐标里的 SVG 路径，和效果图一致。
pub mod icon {
    pub const CONSOLE: &str = "M3.5 14a6.5 6.5 0 1 1 13 0M10 14l3-4";
    pub const PLUS: &str = "M10 4.5v11M4.5 10h11";
    pub const CLOSE: &str = "M5 5l10 10M15 5L5 15";
    pub const MOON: &str = "M15.5 12.5A6.5 6.5 0 0 1 7.5 4.5a6.5 6.5 0 1 0 8 8z";
    pub const CHEVRON: &str = "M6 8l4 4 4-4";
    pub const EXTERNAL: &str = "M11.5 4H16v4.5M16 4l-6.5 6.5M14 11.5V15a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h3.5";
    pub const LINK: &str = "M8.6 11.4l2.8-2.8M7.2 9.2l-1.6 1.6a2.6 2.6 0 0 0 3.7 3.7l1.6-1.6M12.8 10.8l1.6-1.6a2.6 2.6 0 0 0-3.7-3.7l-1.6 1.6";
    pub const MORE: &str = "M5 10h.01M10 10h.01M15 10h.01";
    pub const SHIELD: &str = "M10 2.8l6 2.4V10c0 3.6-2.6 6-6 7.2C6.6 16 4 13.6 4 10V5.2z";
    pub const SHIELD_ALERT: &str = "M10 2.8l6 2.4V10c0 3.6-2.6 6-6 7.2C6.6 16 4 13.6 4 10V5.2zM10 7v3.2M10 12.8v.2";
    pub const QUESTION: &str = "M4 5h12a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1H9l-4 3v-3H4a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1zM8 8.6a2 2 0 1 1 2.8 1.8c-.5.2-.8.6-.8 1.1M10 13v.01";
    pub const TAG: &str = "M3.5 10.2V4.5a1 1 0 0 1 1-1h5.7l6.3 6.3-6.7 6.7zM7 7h.01";
    pub const TERMINAL: &str = "M5 6.5l3.5 3.5L5 13.5M10.5 14H15";
    pub const FOLDER: &str = "M3 6a1 1 0 0 1 1-1h3.8l1.8 2H16a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1z";
    pub const RESTART: &str = "M4.5 10a5.5 5.5 0 1 0 1.8-4.1M4.5 3.8v3h3";
    pub const CHECK: &str = "M5 10.5l3 3 7-7";
    pub const POWER: &str = "M10 3v7M6 5.5a6 6 0 1 0 8 0";
    pub const PULSE: &str = "M3 10h3l2-5 3 10 2-5h4";
    pub const BACKEND: &str = "M5 4h10a1.5 1.5 0 0 1 1.5 1.5v2A1.5 1.5 0 0 1 15 9H5a1.5 1.5 0 0 1-1.5-1.5v-2A1.5 1.5 0 0 1 5 4zM5 11h10a1.5 1.5 0 0 1 1.5 1.5v2A1.5 1.5 0 0 1 15 16H5a1.5 1.5 0 0 1-1.5-1.5v-2A1.5 1.5 0 0 1 5 11z";
    pub const WINDOW: &str = "M5 4h10a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2zM3 7.5h14";
    pub const INFO: &str = "M17 10a7 7 0 1 1-14 0a7 7 0 1 1 14 0zM10 9v4.5M10 6.5v.01";
    pub const TRAY: &str = "M10 3v8M6.5 7.5L10 11l3.5-3.5M4 13.5V15a1.5 1.5 0 0 0 1.5 1.5h9A1.5 1.5 0 0 0 16 15v-1.5";
    pub const SQUEEZE: &str = "M6 4l4 4 4-4M6 16l4-4 4 4M4 10h12";
    /// 对话气泡：DeepSeek 对话。
    pub const CHAT: &str = "M4 4.5h12a1 1 0 0 1 1 1v7.5a1 1 0 0 1-1 1H9.5L6 16.5V14H4a1 1 0 0 1-1-1V5.5a1 1 0 0 1 1-1zM7 9.25h.01M10 9.25h.01M13 9.25h.01";
    /// 尖括号：开放平台（API）。
    pub const CODE: &str = "M7.5 6L3.5 10l4 4M12.5 6l4 4-4 4";
    /// 卡片：账户余额。
    pub const WALLET: &str = "M4.5 5h11A1.5 1.5 0 0 1 17 6.5v7a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 3 13.5v-7A1.5 1.5 0 0 1 4.5 5zM3 8.5h14M6 12h3";
    /// 柱状图：用量。
    pub const CHART: &str = "M4 16.5h12M6 13.5V10M10 13.5V5.5M14 13.5V8";
    /// 打开的书：API 文档。
    pub const BOOK: &str = "M10 6.2C8.6 5 6.6 4.5 3.5 4.5v10c3.1 0 5.1.5 6.5 1.7c1.4-1.2 3.4-1.7 6.5-1.7v-10c-3.1 0-5.1.5-6.5 1.7zM10 6.2v10";
    /// 地球：其他网站。
    pub const GLOBE: &str = "M17 10a7 7 0 1 1-14 0a7 7 0 1 1 14 0zM3 10h14M10 3c1.9 1.9 2.9 4.4 2.9 7c0 2.6-1 5.1-2.9 7c-1.9-1.9-2.9-4.4-2.9-7c0-2.6 1-5.1 2.9-7z";
    /// 两张纸：复制。
    pub const COPY: &str = "M7.5 7.5V5.5a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1h-2M5.5 7.5h6a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1h-6a1 1 0 0 1-1-1v-6a1 1 0 0 1 1-1z";
}

/// DeepSeek 的网页，在 APP 的标签里打开。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Site {
    /// 网页版对话。
    Chat,
    /// 开放平台首页（API key、余额）。
    Platform,
    /// 开放平台的用量信息。
    Usage,
    /// 开放平台的充值页面。
    TopUp,
    /// API 文档。
    Docs,
}

impl Site {
    pub fn url(self) -> &'static str {
        match self {
            Site::Chat => "https://chat.deepseek.com/",
            Site::Platform => "https://platform.deepseek.com/",
            Site::Usage => "https://platform.deepseek.com/usage",
            Site::TopUp => "https://platform.deepseek.com/top_up",
            Site::Docs => "https://api-docs.deepseek.com/zh-cn/",
        }
    }

    /// 已经开着这个网站时，是不是还要转到这一页（首页就不用，免得打断正在看的内容）。
    pub fn exact(self) -> bool {
        matches!(self, Site::Usage | Site::TopUp)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Minimize,
    Maximize,
    Close,
    /// 控制台标签。
    Console,
    Tab(u32),
    CloseTab(u32),
    NewTab,
    /// 标签栏右侧的状态胶囊。
    Pill,
    OpenInApp,
    /// “在 APP 内打开”右边的小箭头。
    OpenMenu,
    OpenBrowser,
    /// “⋯” 更多操作。
    MoreMenu,
    Update,
    /// 控制台任务列表里第几行的按钮。
    Row(usize),
    TrimNow,
    OpenLogs,
    Restart,
    Retry,
    GoBack,
    AnotherBackend,
    ToTray,
    RetryTab(u32),
    ToConsole,
    /// 在 APP 里打开 DeepSeek 的网页。
    Open(Site),
    /// 用系统浏览器打开这个标签正在看的网页。
    TabInBrowser(u32),
    /// 马上重新查余额。
    RefreshAccount,
    /// 去 DSH 页面里登录 DeepSeek 账号。
    SignIn,
    /// 换 AI 干活的工作区。
    ChangeWorkspace,
    /// 控制台右下角的地球按钮，打开语言菜单。
    Language,
    /// 把日志复制到剪贴板。
    CopyLog,
    /// 打开日志所在的文件夹。
    OpenLogFolder,
    /// 首次运行时自动安装 Node.js 和 DSH。
    InstallRuntime,
    /// 取消正在进行的 DSH 更新。
    CancelUpdate,
}

impl Action {
    /// 只有图标的按钮靠它说明用途。
    pub fn hint(self) -> &'static str {
        match self {
            Action::NewTab => t!("新建标签页（Ctrl+T）"),
            Action::CloseTab(_) => t!("关闭标签页（Ctrl+W），任务会在后台继续"),
            Action::OpenMenu => t!("更多打开方式"),
            Action::MoreMenu => t!("更多操作"),
            Action::Pill => t!("回到控制台"),
            Action::RefreshAccount => t!("重新查余额"),
            Action::Language => t!("切换语言"),
            Action::CopyLog => t!("复制日志"),
            Action::OpenLogFolder => t!("日志文件夹"),
            Action::InstallRuntime => t!("自动安装运行环境"),
            Action::CancelUpdate => t!("取消正在进行的更新"),
            _ => "",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Button {
    pub action: Action,
    pub area: Area,
}

pub fn hit(buttons: &[Button], x: f32, y: f32) -> Option<Button> {
    buttons.iter().rev().find(|b| contains(&b.area, x, y)).copied()
}

/// 标签栏的高度。
pub const STRIP: f32 = 40.0;
const WINDOW_BUTTON: f32 = 46.0;

mod glyph {
    pub const MINIMIZE: &str = "\u{E921}";
    pub const MAXIMIZE: &str = "\u{E922}";
    pub const RESTORE: &str = "\u{E923}";
    pub const CLOSE: &str = "\u{E8BB}";
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dot {
    None,
    Running,
    Waiting,
}

pub struct TabLook {
    pub id: u32,
    pub title: String,
    pub dot: Dot,
    pub asleep: bool,
    pub loading: bool,
    /// 网站标签的图标（像浏览器的网站图标）；DSH 标签没有。
    pub mark: Option<&'static str>,
}

/// 当前是网页标签、网页又没盖住画面时，下面显示什么。
pub enum Cover {
    /// 网页盖着，什么都不用画。
    Web,
    /// 正在打开，带标签的名字。
    Opening(String),
    /// 打不开：标签编号、原因；最后一项表示开的是 DeepSeek 网站，不是 DSH 页面。
    Failed(u32, String, bool),
    /// 后端暂时不可用。
    Paused(String),
}

/// 控制台上 DeepSeek 账户卡片的状态。
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum AccountState {
    /// 还没查到。
    #[default]
    Unknown,
    /// DSH 里没有登录 DeepSeek 账号。
    SignedOut,
    /// 这个版本的 DSH 没有账号功能。
    Missing,
    Failed,
    Ready,
}

/// 账户卡片上显示的文字，都已经排好版。
#[derive(Default)]
pub struct AccountLook {
    pub state: AccountState,
    /// 正在查询。
    pub checking: bool,
    /// 账号名，没有为空。
    pub name: String,
    /// 余额，比如“¥123.45”。
    pub balance: String,
    /// 余额下面的小字：充值和赠金各多少。
    pub balance_note: String,
    pub today: String,
    pub today_note: String,
    pub month: String,
    pub month_note: String,
    /// “12:30 更新”。
    pub updated: String,
    /// 显示的是上次查到的数字，最近一次没查到。
    pub stale: bool,
    /// 查不到的原因。
    pub problem: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Running,
    Approval,
    Question,
    Program,
}

pub struct Row {
    pub kind: RowKind,
    pub title: String,
    pub meta: String,
    pub chip: String,
    /// 按钮上的字，空表示没有按钮。
    pub action: String,
}

#[derive(Clone, Copy, Default)]
pub struct Memory {
    pub node: u64,
    pub pages: u64,
    /// 窗口和守护进程。
    pub shell: u64,
}

/// 启动的三个步骤分别在开始后第几秒完成。
#[derive(Clone, Copy, Default)]
pub struct Steps {
    pub done: [Option<f32>; 3],
    pub since: f32,
}

/// 要画的内容，都来自最近一次状态。
pub struct Scene<'a> {
    pub theme: Theme,
    pub state: &'a Snapshot,
    /// 缺运行环境时的安装界面。
    pub setup: SetupLook,
    /// 日志框暂停自动跟随（用户正在往回看）。
    pub log_paused: bool,
    pub log: &'a VecDeque<String>,
    pub tabs: &'a [TabLook],
    /// 当前标签，0 是控制台。
    pub active: u32,
    pub cover: Cover,
    /// 正在运行的任务数，没连上时不知道。
    pub running: Option<usize>,
    pub running_note: String,
    pub approvals: usize,
    pub approvals_note: String,
    /// 标题栏上的“2 个待批准”“1 个问题待回答”。
    pub waiting: String,
    pub rows: &'a [Row],
    pub more_rows: usize,
    pub memory: Memory,
    pub pages_note: String,
    pub account: AccountLook,
    pub steps: Steps,
    pub scroll: f32,
    pub log_scroll: usize,
    pub maximized: bool,
    pub focused: bool,
    /// 程序启动以来的秒数，驱动动画。
    pub clock: f32,
    pub hover: Option<Action>,
    pub pressed: Option<Action>,
    /// 正开着菜单的那个按钮。
    pub menu: Option<Action>,
}

impl Scene<'_> {
    pub fn since_update_ms(&self) -> u64 {
        self.state.received.map(|t| t.elapsed().as_millis() as u64).unwrap_or_default()
    }
}

/// 安装运行环境的界面状态。
#[derive(Clone, Default)]
pub struct SetupLook {
    /// 真的缺 Node 或 DSH 时才显示安装页。
    pub missing: bool,
    /// Node.js 的状态，比如“已找到”“需要安装”。
    pub node: String,
    /// DeepSeek Harness 的状态。
    pub dsh: String,
    /// 0 需要安装，1 已找到，2 正在安装，3 已安装，4 等待。
    pub node_state: u8,
    pub dsh_state: u8,
    pub running: bool,
    pub step: usize,
    pub percent: f32,
    pub message: String,
    pub error: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Primary,
    Outline,
    Ghost,
}

pub struct View<'a> {
    pub canvas: &'a Canvas<'a>,
    pub scene: &'a Scene<'a>,
    pub buttons: Vec<Button>,
    /// 正在动的区域，动画只需要重画这些。
    pub moving: Vec<Area>,
    /// 能滚动的页面只在这个范围里响应点击。
    pub clip: Option<Area>,
    /// 控制台内容的总高度，用来限制滚动。
    pub height: f32,
    /// 日志卡片的位置；滚轮在这里滚的是日志。
    pub log_area: Option<Area>,
    pub log_lines: usize,
    /// 失败页里的日志块；交给原生的只读编辑框显示，能选中和滚动。
    pub log_view: Option<(Area, String)>,
}

impl<'a> View<'a> {
    pub fn new(canvas: &'a Canvas<'a>, scene: &'a Scene<'a>) -> View<'a> {
        View {
            canvas,
            scene,
            buttons: Vec::new(),
            moving: Vec::new(),
            clip: None,
            height: 0.0,
            log_area: None,
            log_lines: 0,
            log_view: None,
        }
    }

    pub fn state_of(&self, action: Action) -> (bool, bool) {
        (self.scene.hover == Some(action), self.scene.pressed == Some(action) || self.scene.menu == Some(action))
    }

    /// 登记一个可以点的区域；滚动页面里只登记露在外面的部分。
    pub fn add(&mut self, action: Action, a: Area) {
        let a = match self.clip {
            Some(c) => area(a.left.max(c.left), a.top.max(c.top), a.right.min(c.right), a.bottom.min(c.bottom)),
            None => a,
        };
        if a.left < a.right && a.top < a.bottom {
            self.buttons.push(Button { action, area: a });
        }
    }

    /// 按钮宽度：左右留白加图标和文字。
    pub fn button_width(&self, label: &str, icon: bool, font: Font, pad: f32) -> f32 {
        let text = if label.is_empty() { 0.0 } else { self.canvas.kit.width(label, font) };
        let gap = if icon && !label.is_empty() { 6.0 } else { 0.0 };
        pad * 2.0 + if icon { 16.0 } else { 0.0 } + gap + text
    }

    pub fn button(&mut self, action: Action, a: Area, label: &str, path: Option<&'static str>, look: Look, font: Font) {
        let (c, t) = (self.canvas, self.scene.theme);
        let (hover, pressed) = self.state_of(action);
        let radius = if a.bottom - a.top >= 34.0 { 8.0 } else { 6.0 };
        let ink = match look {
            Look::Primary => {
                c.round(a, radius, fade(t.button, if pressed { 0.8 } else if hover { 0.88 } else { 1.0 }));
                t.button_text
            }
            Look::Outline => {
                c.outline(a, radius, t.line, 1.0);
                if let Some(layer) = t.overlay(hover, pressed) {
                    c.round(a, radius, layer);
                }
                t.text
            }
            Look::Ghost => {
                if let Some(layer) = t.overlay(hover, pressed) {
                    c.round(a, radius, layer);
                }
                t.dim
            }
        };
        let size = if a.bottom - a.top >= 34.0 { 16.0 } else { 14.0 };
        let text_width = if label.is_empty() { 0.0 } else { c.kit.width(label, font) };
        let gap = if path.is_some() && !label.is_empty() { 6.0 } else { 0.0 };
        let total = path.map_or(0.0, |_| size) + gap + text_width;
        let mut x = (a.left + a.right - total) / 2.0;
        let middle = (a.top + a.bottom) / 2.0;
        if let Some(path) = path {
            let stroke = if path == icon::MORE { 2.4 } else { 1.6 };
            c.icon(path, area(x, middle - size / 2.0, x + size, middle + size / 2.0), ink, stroke);
            x += size + gap;
        }
        if !label.is_empty() {
            c.text(label, area(x, a.top, x + text_width + 2.0, a.bottom - 1.0), font, ink, Align::Left);
        }
        self.add(action, a);
    }

    /// 蓝色的文字链接，悬停时加下划线。返回右边界。
    pub fn link(&mut self, action: Action, x: f32, top: f32, bottom: f32, label: &str, font: Font) -> f32 {
        let (c, t) = (self.canvas, self.scene.theme);
        let width = c.kit.width(label, font);
        let a = area(x, top, x + width + 1.0, bottom);
        c.text(label, a, font, t.link, Align::Left);
        if self.state_of(action).0 {
            let y = (top + bottom) / 2.0 + 8.0;
            c.line(x, y, x + width, y, t.link, 1.0);
        }
        self.add(action, a);
        a.right
    }

    // ---------- 标签栏 ----------

    pub fn strip(&mut self, width: f32) {
        let (c, s, t) = (self.canvas, self.scene, self.scene.theme);
        c.fill(area(0.0, 0.0, width, STRIP), t.strip);

        let mut right = width;
        let resize = if s.maximized { glyph::RESTORE } else { glyph::MAXIMIZE };
        for (action, mark) in [(Action::Close, glyph::CLOSE), (Action::Maximize, resize), (Action::Minimize, glyph::MINIMIZE)] {
            let spot = area(right - WINDOW_BUTTON, 0.0, right, STRIP);
            let (hover, pressed) = self.state_of(action);
            let mut color = if s.focused { t.text } else { t.faint };
            if action == Action::Close && (hover || pressed) {
                c.fill(spot, fade(rgb(0xc42b1c), if pressed { 0.85 } else { 1.0 }));
                color = rgb(0xffffff);
            } else if let Some(layer) = t.overlay(hover, pressed) {
                c.fill(spot, layer);
            }
            c.text(mark, spot, Font::WindowIcon, color, Align::Center);
            self.buttons.push(Button { action, area: spot });
            right -= WINDOW_BUTTON;
        }
        let limit = self.pill(right - 6.0) - 12.0;

        c.logo(area(15.0, 11.0, 33.0, 29.0), 4.0);
        let mut x = self.console_tab(44.0);
        let plus = 34.0;
        let end = (limit - plus).max(x);
        if !s.tabs.is_empty() {
            let each = ((end - x) / s.tabs.len() as f32).clamp(40.0, 190.0);
            let region = area(x, 0.0, end, STRIP);
            self.clip = Some(region);
            c.clipped(region, || {
                for look in s.tabs {
                    self.tab(area(x, 6.0, x + each, STRIP), look);
                    x += each;
                }
            });
            self.clip = None;
            x = x.min(end);
        }
        let ready = s.state.phase == Phase::Ready;
        let spot = area(x + 4.0, 8.0, x + 34.0, 38.0);
        let (hover, pressed) = self.state_of(Action::NewTab);
        if ready {
            if let Some(layer) = t.overlay(hover, pressed) {
                c.round(spot, 6.0, layer);
            }
        }
        let ink = if ready { t.dim } else { fade(t.faint, 0.5) };
        c.icon(icon::PLUS, area(spot.left + 7.0, spot.top + 7.0, spot.right - 7.0, spot.bottom - 7.0), ink, 1.6);
        if ready {
            self.buttons.push(Button { action: Action::NewTab, area: spot });
        }
    }

    fn console_tab(&mut self, x: f32) -> f32 {
        let (c, s, t) = (self.canvas, self.scene, self.scene.theme);
        let label = t!("控制台");
        let width = 12.0 + 16.0 + 8.0 + c.kit.width(label, Font::Strong) + 16.0;
        let a = area(x, 6.0, x + width, STRIP);
        let active = s.active == 0;
        let (hover, pressed) = self.state_of(Action::Console);
        if active {
            c.round_top(a, 8.0, t.page);
        } else if let Some(layer) = t.overlay(hover, pressed) {
            c.round_top(a, 8.0, layer);
        }
        let ink = if active { t.text } else { t.dim };
        let middle = (a.top + a.bottom) / 2.0;
        let starting = !matches!(s.state.phase, Phase::Ready | Phase::Failed);
        if starting {
            c.spinner(x + 20.0, middle, 5.5, s.clock * 1.1, t.line, t.brand, 1.8);
            self.moving.push(area(x + 11.0, middle - 9.0, x + 29.0, middle + 9.0));
        } else {
            c.icon(icon::CONSOLE, area(x + 12.0, middle - 8.0, x + 28.0, middle + 8.0), ink, 1.6);
        }
        c.text(label, area(x + 36.0, a.top, a.right - 8.0, a.bottom - 1.0), Font::Strong, ink, Align::Left);
        self.add(Action::Console, a);
        a.right
    }

    fn tab(&mut self, a: Area, look: &TabLook) {
        let (c, s, t) = (self.canvas, self.scene, self.scene.theme);
        let id = look.id;
        let active = s.active == id;
        let hover = matches!(s.hover, Some(Action::Tab(h)) | Some(Action::CloseTab(h)) if h == id);
        if active {
            c.round_top(a, 8.0, t.page);
        } else if hover {
            c.round_top(a, 8.0, fade(t.text, 0.06));
        }
        let middle = (a.top + a.bottom) / 2.0;
        let ink = if look.asleep { t.faint } else if active { t.text } else { t.dim };
        let mut x = a.left + 12.0;
        if look.loading {
            c.spinner(x + 7.0, middle, 5.0, s.clock * 1.1, t.line, t.brand, 2.0);
            self.moving.push(area(x - 1.0, middle - 8.0, x + 15.0, middle + 8.0));
            x += 22.0;
        } else if look.asleep {
            c.icon(icon::MOON, area(x, middle - 7.0, x + 14.0, middle + 7.0), ink, 1.6);
            x += 22.0;
        } else if let Some(mark) = look.mark {
            c.icon(mark, area(x, middle - 7.0, x + 14.0, middle + 7.0), ink, 1.6);
            x += 22.0;
        } else {
            match look.dot {
                Dot::Running => {
                    c.dot(x + 4.0, middle, 4.0, t.good);
                    x += 16.0;
                }
                Dot::Waiting => {
                    c.dot(x + 4.0, middle, 7.0, fade(t.warn, 0.2));
                    c.dot(x + 4.0, middle, 4.0, t.warn);
                    x += 16.0;
                }
                Dot::None => {}
            }
        }
        let narrow = a.right - a.left < 76.0;
        let show_close = active || hover || !narrow;
        let close = area(a.right - 28.0, middle - 11.0, a.right - 6.0, middle + 11.0);
        let text_right = if show_close { close.left - 2.0 } else { a.right - 8.0 };
        if text_right > x + 8.0 {
            // 几个 DeepSeek 网页挤在一起时都截成“DeepSee…”就分不清了：放不下先省掉共同的前缀
            let mut title = look.title.as_str();
            if look.mark.is_some() && c.kit.width(title, Font::Body) > text_right - x {
                title = title.strip_prefix("DeepSeek ").unwrap_or(title);
            }
            c.text(title, area(x, a.top, text_right, a.bottom - 1.0), Font::Body, ink, Align::Left);
        }
        self.add(Action::Tab(id), a);
        if show_close {
            let (hover, pressed) = self.state_of(Action::CloseTab(id));
            if let Some(layer) = t.overlay(hover, pressed) {
                c.round(close, 5.0, layer);
            }
            c.icon(icon::CLOSE, area(close.left + 5.0, close.top + 5.0, close.right - 5.0, close.bottom - 5.0), t.dim, 1.6);
            self.add(Action::CloseTab(id), close);
        }
    }

    /// 状态胶囊：一眼看出后端和任务的情况，有待批准时变成橙色。返回左边界。
    fn pill(&mut self, right: f32) -> f32 {
        let (c, s, t) = (self.canvas, self.scene, self.scene.theme);
        let (dot, text, ink) = pill_status(s);
        let width = 10.0 + 7.0 + 6.0 + c.kit.width(&text, Font::Small) + 11.0;
        let a = area(right - width, 8.0, right, 32.0);
        c.round(a, 12.0, t.page);
        let (hover, pressed) = self.state_of(Action::Pill);
        if let Some(layer) = t.overlay(hover, pressed) {
            c.round(a, 12.0, layer);
        }
        c.dot(a.left + 13.5, 20.0, 3.5, dot);
        c.text(&text, area(a.left + 23.0, a.top, a.right - 4.0, a.bottom - 1.0), Font::Small, ink, Align::Left);
        self.add(Action::Pill, a);
        a.left
    }
}

fn pill_status(s: &Scene) -> (Color, String, Color) {
    let t = s.theme;
    match s.state.phase {
        Phase::Ready if s.approvals > 0 => (t.warn, s.waiting.clone(), t.warn_text),
        Phase::Ready => {
            let text = match s.running {
                Some(0) => t!("运行中 · 空闲").to_string(),
                Some(n) => t!("运行中 · {n} 个任务", n = n),
                None => t!("运行中").to_string(),
            };
            (t.good, text, t.dim)
        }
        Phase::Connecting | Phase::Starting => (t.brand, t!("启动中").into(), t.dim),
        Phase::Recovering => (t.warn, t!("正在恢复").into(), t.dim),
        Phase::Updating => (t.brand, t!("正在更新").into(), t.dim),
        Phase::Failed => (t.bad, t!("没有运行").into(), t.dim),
        Phase::Stopping => (t.faint, t!("正在收尾").into(), t.dim),
    }
}

/// 时长写成“2 小时 14 分”这样。
pub fn span(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match (h, m) {
        (0, 0) => t!("{s} 秒", s = s),
        (0, _) => t!("{m} 分 {s} 秒", m = m, s = format!("{:02}", s)),
        _ => t!("{h} 小时 {m} 分", h = h, m = m),
    }
}

fn currency_mark(currency: &str) -> &'static str {
    if currency == "USD" {
        "$"
    } else {
        "¥"
    }
}

/// 整数部分加千位分隔。
fn grouped(mut n: u64) -> String {
    let mut parts = Vec::new();
    while n >= 1000 {
        parts.push(format!("{:03}", n % 1000));
        n /= 1000;
    }
    parts.push(n.to_string());
    parts.reverse();
    parts.join(",")
}

fn cents_text(cents: i64, currency: &str) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let cents = cents.unsigned_abs();
    format!("{sign}{}{}.{:02}", currency_mark(currency), grouped(cents / 100), cents % 100)
}

/// 余额：精确到分，多出来的零头舍去，不会显示得比实际多。
pub fn money(amount: f64, currency: &str) -> String {
    cents_text((amount * 100.0 + 1e-6).floor() as i64, currency)
}

/// 花掉的钱：四舍五入到分，太少时说“不到 ¥0.01”。
pub fn spent(amount: f64, currency: &str) -> String {
    if amount > 0.0 && amount < 0.005 {
        t!("不到 {amount}", amount = format!("{}0.01", currency_mark(currency)))
    } else {
        cents_text((amount.max(0.0) * 100.0).round() as i64, currency)
    }
}

/// 内存数字和单位分开，单位画得小一些。
pub fn megabytes(bytes: u64) -> (String, &'static str) {
    let mb = bytes as f64 / 1048576.0;
    if mb >= 1024.0 {
        (format!("{:.2}", mb / 1024.0), "GB")
    } else {
        (format!("{mb:.0}"), "MB")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_read_naturally() {
        assert_eq!(span(45), "45 秒");
        assert_eq!(span(192), "3 分 12 秒");
        assert_eq!(span(8040), "2 小时 14 分");
        assert_eq!(megabytes(268 * 1048576), ("268".to_string(), "MB"));
        assert_eq!(megabytes(1536 * 1048576).1, "GB");
    }

    #[test]
    fn money_is_never_rounded_up() {
        assert_eq!(money(123.459, "CNY"), "¥123.45");
        assert_eq!(money(0.1 + 0.2, "CNY"), "¥0.30");
        assert_eq!(money(1234567.0, "USD"), "$1,234,567.00");
        assert_eq!(money(0.0, "CNY"), "¥0.00");
        assert_eq!(money(-1.5, "CNY"), "-¥1.50");
        assert_eq!(spent(0.004, "CNY"), "不到 ¥0.01");
        assert_eq!(spent(0.0, "CNY"), "¥0.00");
        assert_eq!(spent(12.346, "CNY"), "¥12.35");
        assert_eq!(spent(1000.0, "CNY"), "¥1,000.00");
    }
}
