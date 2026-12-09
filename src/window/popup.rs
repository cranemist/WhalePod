//! 弹出的小窗口：下拉菜单、托盘菜单、托盘上方的批准提醒、窗口底部的提示条。
//! 都是自己画的无边框窗口，样式和主窗口一致；点了什么就给主窗口发 `WM_APP_POPUP`。

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use harness::paths::window_class;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows::Win32::Graphics::Gdi::{ClientToScreen, GetMonitorInfoW, InvalidateRect, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::paint::{area, buffered, contains, fade, inset, rgb, Align, Area, Canvas, Color, Font, Kit};
use crate::view::{icon, Theme};

/// 参数：选中的编号（关掉时是 `CLOSED`）；附带 `Tag`。
pub const WM_APP_POPUP: u32 = WM_APP + 50;
pub const CLOSED: usize = usize::MAX;
/// 测试脚本用它代替鼠标点击，参数是选项编号。
const WM_APP_PICK: u32 = WM_APP + 30;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tag {
    OpenMenu = 1,
    MoreMenu = 2,
    TrayMenu = 3,
    Alert = 4,
    Toast = 5,
    /// 右键点标签页弹出的菜单。
    TabMenu = 6,
    /// “⋯”里选了“语言”之后弹出的四种语言。
    LangMenu = 7,
}

impl Tag {
    pub fn from(value: isize) -> Option<Tag> {
        [Tag::OpenMenu, Tag::MoreMenu, Tag::TrayMenu, Tag::Alert, Tag::Toast, Tag::TabMenu, Tag::LangMenu]
            .into_iter()
            .find(|t| *t as isize == value)
    }

    fn is_menu(self) -> bool {
        matches!(self, Tag::OpenMenu | Tag::MoreMenu | Tag::TrayMenu | Tag::TabMenu | Tag::LangMenu)
    }
}

pub struct Menu {
    pub header: Option<Header>,
    pub items: Vec<Item>,
    pub width: f32,
    pub row: f32,
}

/// 托盘菜单顶上的状态。
pub struct Header {
    pub status: String,
    pub dot: Color,
    pub facts: Vec<(String, String, bool)>,
}

pub enum Item {
    Entry(Entry),
    Line,
    Caption(String, String),
}

#[derive(Default)]
pub struct Entry {
    pub id: usize,
    pub icon: Option<&'static str>,
    pub dot: Option<Color>,
    pub label: String,
    pub hint: String,
    pub badge: usize,
    pub strong: bool,
    pub tint: Option<Color>,
    /// 行尾的小图标按钮（编号、图标），点它们不算点这一行。
    pub extras: Vec<(usize, &'static str)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Primary,
    Plain,
    /// 描边按钮，红字。
    Quiet,
}

pub struct Alert {
    pub heading: String,
    pub when: String,
    pub title: String,
    pub block: String,
    pub meta: String,
    pub buttons: Vec<(usize, String, Style)>,
}

pub struct Toast {
    pub text: String,
    pub action: Option<(usize, String)>,
    pub keys: String,
}

pub enum Content {
    Menu(Menu),
    Alert(Alert),
    Toast(Toast),
}

#[derive(Clone, Copy)]
pub enum Place {
    /// 屏幕上这个矩形的下方，右边对齐。
    Below(RECT),
    /// 屏幕上这个矩形的上方，右边对齐。
    Above(RECT),
    /// 鼠标处，往左上弹（托盘）。
    Cursor,
    /// 屏幕上这一点（右键按下的地方），往右下弹。
    At(POINT),
    /// 屏幕右下角，任务栏上方。
    Corner,
    /// 主窗口底部居中。
    Bottom,
}

const ALERT_WIDTH: f32 = 372.0;
const TOAST_HEIGHT: f32 = 44.0;
const TOAST_BG: Color = rgb(0x1f2126);
const TOAST_TEXT: Color = rgb(0xf9fafb);
const TOAST_DIM: Color = rgb(0xadb2b8);
const TOAST_GOOD: Color = rgb(0x4cc38a);

struct Popup {
    window: Cell<HWND>,
    owner: HWND,
    tag: Tag,
    kit: Rc<Kit>,
    theme: Cell<Theme>,
    dpi: u32,
    place: Place,
    content: RefCell<Content>,
    spots: RefCell<Vec<(usize, Area)>>,
    hover: Cell<Option<usize>>,
    pressed: Cell<Option<usize>>,
    /// 用键盘选中的第几个。
    focus: Cell<Option<usize>>,
}

thread_local! {
    static POPUPS: RefCell<Vec<Rc<Popup>>> = const { RefCell::new(Vec::new()) };
}

fn find(window: HWND) -> Option<Rc<Popup>> {
    POPUPS.with(|list| list.borrow().iter().find(|p| p.window.get() == window).cloned())
}

fn by_tag(tag: Tag) -> Option<Rc<Popup>> {
    POPUPS.with(|list| list.borrow().iter().find(|p| p.tag == tag).cloned())
}

pub fn is_open(tag: Tag) -> bool {
    by_tag(tag).is_some()
}

/// 有菜单开着（它拿走了焦点，主窗口仍应显示成活动状态）。
pub fn menu_open() -> bool {
    POPUPS.with(|list| list.borrow().iter().any(|p| p.tag.is_menu()))
}

pub fn close(tag: Tag) {
    if let Some(popup) = by_tag(tag) {
        let _ = unsafe { DestroyWindow(popup.window.get()) };
    }
}

pub fn close_all() {
    let all: Vec<Rc<Popup>> = POPUPS.with(|list| list.borrow().clone());
    for popup in all {
        let _ = unsafe { DestroyWindow(popup.window.get()) };
    }
}

pub fn show(owner: HWND, kit: Rc<Kit>, theme: Theme, tag: Tag, content: Content, place: Place) {
    close(tag);
    let dpi = unsafe { GetDpiForWindow(owner) }.max(96);
    let popup = Rc::new(Popup {
        window: Cell::new(HWND::default()),
        owner,
        tag,
        kit,
        theme: Cell::new(theme),
        dpi,
        place,
        content: RefCell::new(content),
        spots: RefCell::default(),
        hover: Cell::new(None),
        pressed: Cell::new(None),
        focus: Cell::new(None),
    });
    POPUPS.with(|list| list.borrow_mut().push(popup.clone()));
    if let Err(e) = unsafe { popup.open() } {
        harness::log!("弹出窗口打不开：{e}");
        POPUPS.with(|list| list.borrow_mut().retain(|p| !Rc::ptr_eq(p, &popup)));
    }
}

/// 换掉内容（比如批准请求变了），大小跟着变，位置按原来的规则重新算。
pub fn update(tag: Tag, content: Content) {
    if let Some(popup) = by_tag(tag) {
        popup.content.replace(content);
        popup.hover.set(None);
        popup.focus.set(None);
        popup.place();
        popup.redraw();
    }
}

/// 主窗口挪动或改变大小后，跟着它的提示条也挪过去。
pub fn follow() {
    if let Some(popup) = by_tag(Tag::Toast) {
        popup.place();
    }
}

pub fn retheme(theme: Theme) {
    let all: Vec<Rc<Popup>> = POPUPS.with(|list| list.borrow().clone());
    for popup in all {
        popup.theme.set(theme);
        popup.redraw();
    }
}

/// 只转发给画布；量尺寸时没有画布，什么也不画。
struct Pen<'a> {
    canvas: Option<&'a Canvas<'a>>,
}

impl Pen<'_> {
    fn fill(&self, a: Area, color: Color) {
        if let Some(c) = self.canvas {
            c.fill(a, color);
        }
    }
    fn round(&self, a: Area, radius: f32, color: Color) {
        if let Some(c) = self.canvas {
            c.round(a, radius, color);
        }
    }
    fn outline(&self, a: Area, radius: f32, color: Color) {
        if let Some(c) = self.canvas {
            c.outline(a, radius, color, 1.0);
        }
    }
    fn text(&self, text: &str, a: Area, font: Font, color: Color, align: Align) {
        if let Some(c) = self.canvas {
            c.text(text, a, font, color, align);
        }
    }
    fn paragraph(&self, text: &str, a: Area, font: Font, color: Color) {
        if let Some(c) = self.canvas {
            c.paragraph(text, a, font, color);
        }
    }
    fn icon(&self, path: &'static str, a: Area, color: Color, stroke: f32) {
        if let Some(c) = self.canvas {
            c.icon(path, a, color, stroke);
        }
    }
    fn dot(&self, x: f32, y: f32, radius: f32, color: Color) {
        if let Some(c) = self.canvas {
            c.dot(x, y, radius, color);
        }
    }
    fn logo(&self, a: Area, radius: f32) {
        if let Some(c) = self.canvas {
            c.logo(a, radius);
        }
    }
}

impl Popup {
    unsafe fn open(self: &Rc<Self>) -> windows::core::Result<()> {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let name = HSTRING::from(format!("{}.Popup", window_class()));
        // 第二次打开时类已经注册过，失败可以忽略
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(popup_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: PCWSTR(name.as_ptr()),
            ..Default::default()
        });
        let quiet = matches!(self.tag, Tag::Alert | Tag::Toast);
        let mut extra = WS_EX_TOOLWINDOW;
        if quiet {
            extra |= WS_EX_NOACTIVATE;
        }
        if matches!(self.tag, Tag::Alert | Tag::TrayMenu) {
            extra |= WS_EX_TOPMOST;
        }
        // 托盘那边的弹窗不挂在主窗口上：主窗口藏起来时它们照样要显示
        let owner = (!matches!(self.tag, Tag::Alert | Tag::TrayMenu)).then_some(self.owner);
        let window = CreateWindowExW(extra, &name, None, WS_POPUP, 0, 0, 10, 10, owner, None, Some(instance), None)?;
        self.window.set(window);
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, (&corner as *const _ as *const i32).cast(), 4);
        self.place();
        if quiet {
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        } else {
            let _ = ShowWindow(window, SW_SHOW);
            let _ = SetForegroundWindow(window);
        }
        Ok(())
    }

    fn px(&self, value: f32) -> i32 {
        (value * self.dpi as f32 / 96.0).round() as i32
    }

    fn width(&self) -> f32 {
        match &*self.content.borrow() {
            Content::Menu(menu) => menu.width,
            Content::Alert(_) => ALERT_WIDTH,
            Content::Toast(toast) => self.toast_width(toast),
        }
    }

    /// 按内容算大小，再按规则摆到屏幕上。
    fn place(&self) {
        let (width, height) = (self.px(self.width()), self.px(self.render(None)));
        let window = self.window.get();
        unsafe {
            let mut anchor = POINT::default();
            let _ = GetCursorPos(&mut anchor);
            let (mut x, mut y) = match self.place {
                Place::Below(r) => {
                    anchor = POINT { x: r.right, y: r.bottom };
                    (r.right - width, r.bottom + self.px(6.0))
                }
                Place::Above(r) => {
                    anchor = POINT { x: r.right, y: r.top };
                    (r.right - width, r.top - height - self.px(6.0))
                }
                Place::Cursor => (anchor.x - width, anchor.y - height),
                Place::At(point) => {
                    anchor = point;
                    (point.x + self.px(2.0), point.y + self.px(2.0))
                }
                Place::Corner => (i32::MAX, i32::MAX),
                Place::Bottom => {
                    let mut client = RECT::default();
                    let _ = GetClientRect(self.owner, &mut client);
                    let mut origin = POINT::default();
                    let _ = ClientToScreen(self.owner, &mut origin);
                    anchor = POINT { x: origin.x + client.right / 2, y: origin.y + client.bottom - 1 };
                    (anchor.x - width / 2, anchor.y - height - self.px(16.0))
                }
            };
            let mut screen = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST), &mut screen);
            let work = screen.rcWork;
            if matches!(self.place, Place::Corner) {
                x = work.right - width - self.px(12.0);
                y = work.bottom - height - self.px(12.0);
            }
            if matches!(self.place, Place::Cursor) && x < work.left {
                x = anchor.x;
            }
            x = x.min(work.right - width).max(work.left);
            y = y.min(work.bottom - height).max(work.top);
            let _ = SetWindowPos(window, None, x, y, width, height, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    fn redraw(&self) {
        let _ = unsafe { InvalidateRect(Some(self.window.get()), None, false) };
    }

    fn hit(&self, lparam: LPARAM) -> Option<usize> {
        let scale = self.dpi as f32 / 96.0;
        let (x, y) = (lparam.0 as i16 as f32 / scale, (lparam.0 >> 16) as i16 as f32 / scale);
        // 后记下的在上面：行尾的小按钮压在整行上
        self.spots.borrow().iter().rposition(|(_, a)| contains(a, x, y))
    }

    fn choose(&self, index: usize) {
        let Some(id) = self.spots.borrow().get(index).map(|(id, _)| *id) else { return };
        let _ = unsafe { PostMessageW(Some(self.owner), WM_APP_POPUP, WPARAM(id), LPARAM(self.tag as isize)) };
        if self.tag.is_menu() {
            let _ = unsafe { DestroyWindow(self.window.get()) };
        }
    }

    fn handle(&self, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<isize> {
        match message {
            WM_PAINT => buffered(self.window.get(), |dc, part| {
                if let Err(e) = self.kit.draw(dc, part, self.dpi, |c| {
                    self.render(Some(c));
                }) {
                    harness::log!("弹出窗口绘制失败：{e}");
                }
            }),
            WM_ERASEBKGND => return Some(1),
            WM_MOUSEACTIVATE if matches!(self.tag, Tag::Alert | Tag::Toast) => return Some(MA_NOACTIVATE as isize),
            WM_ACTIVATE if self.tag.is_menu() && (wparam.0 & 0xffff) as u32 == WA_INACTIVE => {
                // 点到别处就收起；在这里直接销毁不安全，交给消息队列
                let _ = unsafe { PostMessageW(Some(self.window.get()), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            }
            WM_MOUSEMOVE => {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: self.window.get(),
                    dwHoverTime: 0,
                };
                let _ = unsafe { TrackMouseEvent(&mut track) };
                let hit = self.hit(lparam);
                if self.hover.replace(hit) != hit {
                    self.focus.set(None);
                    self.redraw();
                }
            }
            WM_MOUSELEAVE => {
                self.hover.set(None);
                self.pressed.set(None);
                self.redraw();
            }
            WM_LBUTTONDOWN => {
                self.pressed.set(self.hit(lparam));
                self.redraw();
            }
            WM_LBUTTONUP => {
                let pressed = self.pressed.take();
                self.redraw();
                if let Some(index) = pressed.filter(|i| self.hit(lparam) == Some(*i)) {
                    self.choose(index);
                }
            }
            WM_KEYDOWN => {
                let count = self.spots.borrow().len();
                match VIRTUAL_KEY(wparam.0 as u16) {
                    VK_ESCAPE => {
                        let _ = unsafe { DestroyWindow(self.window.get()) };
                    }
                    VK_RETURN | VK_SPACE => {
                        if let Some(index) = self.focus.get().or(self.hover.get()) {
                            self.choose(index);
                        }
                    }
                    VK_DOWN | VK_TAB if count > 0 => {
                        self.focus.set(Some(self.focus.get().map_or(0, |i| (i + 1) % count)));
                        self.redraw();
                    }
                    VK_UP if count > 0 => {
                        self.focus.set(Some(self.focus.get().map_or(count - 1, |i| (i + count - 1) % count)));
                        self.redraw();
                    }
                    _ => {}
                }
            }
            WM_APP_PICK => {
                let index = self.spots.borrow().iter().position(|(id, _)| *id == wparam.0);
                if let Some(index) = index {
                    self.choose(index);
                }
            }
            WM_CLOSE => {
                let _ = unsafe { DestroyWindow(self.window.get()) };
            }
            WM_DESTROY => {
                let window = self.window.get();
                POPUPS.with(|list| list.borrow_mut().retain(|p| p.window.get() != window));
                let _ = unsafe { PostMessageW(Some(self.owner), WM_APP_POPUP, WPARAM(CLOSED), LPARAM(self.tag as isize)) };
            }
            _ => return None,
        }
        Some(0)
    }

    /// 排版并画出来；没有画布时只量高度。点击区域顺带记下。
    fn render(&self, canvas: Option<&Canvas>) -> f32 {
        let pen = Pen { canvas };
        let mut spots = Vec::new();
        let height = match &*self.content.borrow() {
            Content::Menu(menu) => self.render_menu(&pen, menu, &mut spots),
            Content::Alert(alert) => self.render_alert(&pen, alert, &mut spots),
            Content::Toast(toast) => self.render_toast(&pen, toast, &mut spots),
        };
        if canvas.is_some() {
            self.spots.replace(spots);
        }
        height
    }

    fn lit(&self, index: usize) -> (bool, bool) {
        let hover = self.hover.get() == Some(index) || self.focus.get() == Some(index);
        (hover, self.pressed.get() == Some(index))
    }

    fn render_menu(&self, pen: &Pen, menu: &Menu, spots: &mut Vec<(usize, Area)>) -> f32 {
        let (t, kit) = (self.theme.get(), &*self.kit);
        pen.fill(area(0.0, 0.0, menu.width, 4000.0), t.pop);
        let (left, right) = (6.0, menu.width - 6.0);
        let mut y = 6.0;
        if let Some(header) = &menu.header {
            pen.logo(area(left + 10.0, y + 8.0, left + 38.0, y + 36.0), 6.0);
            pen.text(harness::i18n::app_name(), area(left + 48.0, y + 7.0, right - 10.0, y + 26.0), Font::Strong, t.text, Align::Left);
            pen.dot(left + 51.5, y + 36.0, 3.5, header.dot);
            pen.text(&header.status, area(left + 60.0, y + 27.0, right - 10.0, y + 45.0), Font::Small, t.dim, Align::Left);
            y += 54.0;
            if !header.facts.is_empty() {
                let rows = header.facts.len() as f32;
                let card = area(left + 4.0, y, right - 4.0, y + 16.0 + rows * 18.0 + (rows - 1.0) * 4.0);
                pen.round(card, 8.0, t.card);
                let label_width = header.facts.iter().map(|(label, _, _)| kit.width(label, Font::Small)).fold(0.0, f32::max);
                for (index, (label, value, warn)) in header.facts.iter().enumerate() {
                    let top = card.top + 8.0 + index as f32 * 22.0;
                    pen.text(label, area(card.left + 12.0, top, card.left + 13.0 + label_width, top + 18.0), Font::Small, t.dim, Align::Left);
                    let (font, ink) = if *warn { (Font::Strong, t.warn_text) } else { (Font::Small, t.text) };
                    pen.text(value, area(card.left + 28.0 + label_width, top, card.right - 12.0, top + 18.0), font, ink, Align::Left);
                }
                y = card.bottom + 6.0;
            }
        }
        for item in &menu.items {
            match item {
                Item::Entry(entry) => {
                    let a = area(left, y, right, y + menu.row);
                    let index = spots.len();
                    spots.push((entry.id, a));
                    let (hover, pressed) = self.lit(index);
                    if let Some(layer) = t.overlay(hover, pressed) {
                        pen.round(a, 6.0, layer);
                    }
                    let middle = y + menu.row / 2.0;
                    let x = left + 10.0;
                    if let Some(dot) = entry.dot {
                        pen.dot(x + 8.0, middle, 4.0, dot);
                    } else if let Some(path) = entry.icon {
                        pen.icon(path, area(x, middle - 8.0, x + 16.0, middle + 8.0), entry.tint.unwrap_or(t.text), 1.6);
                    }
                    let mut end = right - 10.0;
                    // 行尾的小按钮：从左到右记下，键盘上下键也按这个顺序走
                    if !entry.extras.is_empty() {
                        let count = entry.extras.len() as f32;
                        let mut spot_left = right - 4.0 - count * 26.0 - (count - 1.0) * 2.0;
                        end = spot_left - 8.0;
                        for &(id, path) in &entry.extras {
                            let spot = area(spot_left, middle - 13.0, spot_left + 26.0, middle + 13.0);
                            let at = spots.len();
                            spots.push((id, spot));
                            let (hover, pressed) = self.lit(at);
                            if let Some(layer) = t.overlay(hover, pressed) {
                                pen.round(spot, 6.0, layer);
                            }
                            pen.icon(path, inset(spot, 6.0, 6.0), if hover { t.text } else { t.dim }, 1.6);
                            spot_left += 28.0;
                        }
                    }
                    if entry.badge > 0 {
                        let count = entry.badge.to_string();
                        let width = (kit.width(&count, Font::Badge) + 10.0).max(18.0);
                        let badge = area(end - width, middle - 9.0, end, middle + 9.0);
                        pen.round(badge, 9.0, t.warn);
                        pen.text(&count, area(badge.left, badge.top, badge.right, badge.bottom - 1.0), Font::Badge, rgb(0xffffff), Align::Center);
                        end = badge.left - 8.0;
                    }
                    if !entry.hint.is_empty() {
                        let width = kit.width(&entry.hint, Font::Small);
                        pen.text(&entry.hint, area(end - width - 1.0, y, end, y + menu.row - 1.0), Font::Small, t.dim, Align::Right);
                        end -= width + 12.0;
                    }
                    let font = if entry.strong { Font::Strong } else { Font::Body };
                    pen.text(&entry.label, area(x + 26.0, y, end, y + menu.row - 1.0), font, t.text, Align::Left);
                    y += menu.row;
                }
                Item::Line => {
                    pen.fill(area(left + 4.0, y + 5.0, right - 4.0, y + 6.0), t.line);
                    y += 11.0;
                }
                Item::Caption(first, second) => {
                    let a = area(left + 10.0, y + 2.0, right - 10.0, y + 22.0);
                    pen.text(first, a, Font::Small, t.dim, Align::Left);
                    pen.text(second, a, Font::Small, t.dim, Align::Right);
                    y += 24.0;
                }
            }
        }
        y + 6.0
    }

    fn render_alert(&self, pen: &Pen, alert: &Alert, spots: &mut Vec<(usize, Area)>) -> f32 {
        let (t, kit) = (self.theme.get(), &*self.kit);
        pen.fill(area(0.0, 0.0, ALERT_WIDTH, 4000.0), t.pop);
        let (left, right) = (16.0, ALERT_WIDTH - 16.0);
        let mut y = 12.0;
        pen.logo(area(left, y + 4.0, left + 16.0, y + 20.0), 4.0);
        let close = area(right - 24.0, y, right, y + 24.0);
        let when_width = kit.width(&alert.when, Font::Small);
        pen.text(&alert.when, area(close.left - 8.0 - when_width - 1.0, y, close.left - 8.0, y + 24.0), Font::Small, t.dim, Align::Right);
        pen.text(&alert.heading, area(left + 24.0, y, close.left - 16.0 - when_width, y + 24.0), Font::Small, t.dim, Align::Left);
        let index = spots.len();
        spots.push((0, close));
        if let Some(layer) = { let (hover, pressed) = self.lit(index); t.overlay(hover, pressed) } {
            pen.round(close, 6.0, layer);
        }
        pen.icon(icon::CLOSE, inset(close, 6.0, 6.0), t.dim, 1.6);
        y += 24.0 + 10.0;

        let title_height = kit.height_upto(&alert.title, Font::Section, right - left, 2.0);
        pen.paragraph(&alert.title, area(left, y, right, y + title_height + 2.0), Font::Section, t.text);
        y += title_height + 10.0;
        if !alert.block.is_empty() {
            let height = kit.height_upto(&alert.block, Font::Mono, right - left - 24.0, 4.0);
            let block = area(left, y, right, y + height + 20.0);
            pen.round(block, 8.0, t.card);
            pen.paragraph(&alert.block, area(block.left + 12.0, block.top + 10.0, block.right - 12.0, block.bottom - 8.0), Font::Mono, t.text);
            y = block.bottom + 10.0;
        }
        if !alert.meta.is_empty() {
            let height = kit.height_upto(&alert.meta, Font::Small, right - left, 2.0);
            pen.paragraph(&alert.meta, area(left, y, right, y + height + 2.0), Font::Small, t.dim);
            y += height + 10.0;
        }
        let count = alert.buttons.len().max(1) as f32;
        let width = (right - left - 8.0 * (count - 1.0)) / count;
        for (i, (id, label, style)) in alert.buttons.iter().enumerate() {
            let x = left + i as f32 * (width + 8.0);
            let a = area(x, y, x + width, y + 32.0);
            let index = spots.len();
            spots.push((*id, a));
            let (hover, pressed) = self.lit(index);
            let ink = match style {
                Style::Primary => {
                    pen.round(a, 8.0, fade(t.button, if pressed { 0.8 } else if hover { 0.88 } else { 1.0 }));
                    t.button_text
                }
                Style::Plain | Style::Quiet => {
                    pen.outline(a, 8.0, t.line);
                    if let Some(layer) = t.overlay(hover, pressed) {
                        pen.round(a, 8.0, layer);
                    }
                    if *style == Style::Quiet {
                        t.bad
                    } else {
                        t.text
                    }
                }
            };
            let font = if *style == Style::Plain { Font::Body } else { Font::Strong };
            pen.text(label, area(a.left, a.top, a.right, a.bottom - 1.0), font, ink, Align::Center);
        }
        y + 32.0 + 16.0
    }

    fn toast_width(&self, toast: &Toast) -> f32 {
        let kit = &*self.kit;
        let mut width = 14.0 + 16.0 + 12.0 + kit.width(&toast.text, Font::Body) + 12.0;
        if let Some((_, label)) = &toast.action {
            width += kit.width(label, Font::Strong) + 20.0 + 12.0;
        }
        if !toast.keys.is_empty() {
            width += kit.width(&toast.keys, Font::Small) + 12.0;
        }
        width + 24.0 + 8.0
    }

    fn render_toast(&self, pen: &Pen, toast: &Toast, spots: &mut Vec<(usize, Area)>) -> f32 {
        let kit = &*self.kit;
        let width = self.toast_width(toast);
        pen.fill(area(0.0, 0.0, width, TOAST_HEIGHT), TOAST_BG);
        pen.icon(icon::CHECK, area(14.0, 14.0, 30.0, 30.0), TOAST_GOOD, 1.8);
        let mut x = 42.0;
        let text_width = kit.width(&toast.text, Font::Body);
        pen.text(&toast.text, area(x, 0.0, x + text_width + 1.0, TOAST_HEIGHT - 1.0), Font::Body, TOAST_TEXT, Align::Left);
        x += text_width + 12.0;
        if let Some((id, label)) = &toast.action {
            let a = area(x, 8.0, x + kit.width(label, Font::Strong) + 20.0, 36.0);
            let index = spots.len();
            spots.push((*id, a));
            let (hover, pressed) = self.lit(index);
            pen.round(a, 6.0, fade(TOAST_TEXT, if pressed { 0.24 } else if hover { 0.18 } else { 0.12 }));
            pen.text(label, area(a.left, a.top, a.right, a.bottom - 1.0), Font::Strong, TOAST_TEXT, Align::Center);
            x = a.right + 12.0;
        }
        if !toast.keys.is_empty() {
            let keys_width = kit.width(&toast.keys, Font::Small);
            pen.text(&toast.keys, area(x, 0.0, x + keys_width + 1.0, TOAST_HEIGHT - 1.0), Font::Small, TOAST_DIM, Align::Left);
        }
        let close = area(width - 32.0, 10.0, width - 8.0, 34.0);
        let index = spots.len();
        spots.push((0, close));
        let (hover, pressed) = self.lit(index);
        if hover || pressed {
            pen.round(close, 6.0, fade(TOAST_TEXT, 0.12));
        }
        pen.icon(icon::CLOSE, inset(close, 6.0, 6.0), TOAST_DIM, 1.6);
        TOAST_HEIGHT
    }
}

extern "system" fn popup_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match find(window).and_then(|p| p.handle(message, wparam, lparam)) {
        Some(result) => LRESULT(result),
        None => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}
