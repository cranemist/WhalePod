//! 询问框，样式照着效果图做，后面压一层遮罩；鼠标和键盘都能操作。
//! 左上角一个带颜色的图标，标题和说明，中间可以放命令、要点、任务列表和提示，底下一排按钮。

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use harness::paths::window_class;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, GetStockObject, InvalidateRect, MonitorFromPoint, BLACK_BRUSH, HBRUSH, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::paint::{area, buffered, contains, fade, inset, Align, Area, Canvas, Color, Font, Kit};
use crate::view::{icon, Theme};

/// 测试脚本用它代替鼠标点击，参数是选项编号。
const WM_APP_PICK: u32 = WM_APP + 30;

const PAD: f32 = 24.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Danger,
    Warn,
    Info,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Primary,
    /// 红底，用于“退出”这类后果严重的操作。
    Danger,
    /// 描边，红字，用于“拒绝”。
    Quiet,
    Plain,
}

pub struct Choice<'a> {
    pub id: i32,
    pub text: &'a str,
    pub style: Style,
}

/// 列表里的一行：圆点、名字、右边的状态。
pub struct Line<'a> {
    pub dot: Color,
    pub title: &'a str,
    pub state: &'a str,
}

pub struct Spec<'a> {
    pub width: f32,
    pub tone: Tone,
    pub icon: &'static str,
    pub headline: &'a str,
    pub detail: &'a str,
    /// 等宽字的一块，放命令；空表示没有。
    pub block: &'a str,
    pub facts: &'a [(&'a str, &'a str)],
    pub lines: &'a [Line<'a>],
    /// 蓝色底的提示；空表示没有。
    pub note: &'a str,
    pub choices: &'a [Choice<'a>],
    /// 按钮放在底部的一条里：第一个靠左，其余靠右。否则等宽排成一行。
    pub bar: bool,
    /// 一开始选中哪个按钮（按回车就是它）。
    pub focus: usize,
    /// 按钮下面的小字。
    pub foot: &'a str,
    /// 外面用它找到这个询问框，比如请求已在别处处理时把它关掉。
    pub tag: u32,
}

struct Dialog {
    window: Cell<HWND>,
    kit: Rc<Kit>,
    theme: Theme,
    dpi: u32,
    width: f32,
    tone: Tone,
    icon: &'static str,
    headline: String,
    detail: String,
    block: String,
    facts: Vec<(String, String)>,
    lines: Vec<(Color, String, String)>,
    note: String,
    foot: String,
    bar: bool,
    choices: Vec<(i32, String, Style)>,
    tag: u32,
    spots: RefCell<Vec<Area>>,
    focus: Cell<usize>,
    hover: Cell<Option<usize>>,
    keyboard: Cell<bool>,
    result: Cell<Option<Option<i32>>>,
}

thread_local! {
    static CURRENT: RefCell<Option<Rc<Dialog>>> = const { RefCell::new(None) };
}

/// 正开着的询问框的标记。
pub fn showing() -> Option<u32> {
    CURRENT.with(|slot| slot.borrow().as_ref().map(|d| d.tag))
}

/// 把标记为 `tag` 的询问框关掉，当作没选。
pub fn dismiss(tag: u32) {
    if let Some(dialog) = CURRENT.with(|slot| slot.borrow().clone()).filter(|d| d.tag == tag) {
        dialog.result.set(Some(None));
        // 让询问框的消息循环醒过来检查结果
        let _ = unsafe { PostMessageW(Some(dialog.window.get()), WM_NULL, WPARAM(0), LPARAM(0)) };
    }
}

/// 返回选中的编号；取消、按 Esc 或关闭返回 `None`。
pub fn ask(owner: Option<HWND>, kit: Rc<Kit>, theme: Theme, spec: &Spec) -> Option<i32> {
    let dpi = unsafe { owner.map_or_else(|| GetDpiForSystem(), |w| GetDpiForWindow(w)) };
    let dialog = Rc::new(Dialog {
        window: Cell::default(),
        kit,
        theme,
        dpi,
        width: spec.width,
        tone: spec.tone,
        icon: spec.icon,
        headline: spec.headline.into(),
        detail: spec.detail.into(),
        block: spec.block.into(),
        facts: spec.facts.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(),
        lines: spec.lines.iter().map(|l| (l.dot, l.title.to_string(), l.state.to_string())).collect(),
        note: spec.note.into(),
        foot: spec.foot.into(),
        bar: spec.bar,
        choices: spec.choices.iter().map(|c| (c.id, c.text.to_string(), c.style)).collect(),
        tag: spec.tag,
        spots: RefCell::default(),
        focus: Cell::new(spec.focus.min(spec.choices.len().saturating_sub(1))),
        hover: Cell::new(None),
        keyboard: Cell::new(spec.focus != 0),
        result: Cell::new(None),
    });
    let height = dialog.render(None);
    unsafe {
        dialog.run(owner, height).unwrap_or_else(|e| {
            harness::log!("询问框打不开：{e}");
            None
        })
    }
}

impl Dialog {
    unsafe fn run(self: &Rc<Self>, owner: Option<HWND>, height: f32) -> windows::core::Result<Option<i32>> {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let name = HSTRING::from(format!("{}.Dialog", window_class()));
        let shade_name = HSTRING::from(format!("{}.Shade", window_class()));
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(dialog_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: PCWSTR(name.as_ptr()),
            ..Default::default()
        };
        // 第二次打开时类已经注册过，失败可以忽略
        RegisterClassExW(&class);
        RegisterClassExW(&WNDCLASSEXW {
            style: WNDCLASS_STYLES(0),
            lpfnWndProc: Some(shade_proc),
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            lpszClassName: PCWSTR(shade_name.as_ptr()),
            ..class
        });

        let px = |value: f32| (value * self.dpi as f32 / 96.0).round() as i32;
        let (width, height) = (px(self.width), px(height));
        let mut around = RECT::default();
        let mut shade = None;
        if let Some(owner) = owner {
            let mut origin = POINT::default();
            GetClientRect(owner, &mut around)?;
            let _ = ClientToScreen(owner, &mut origin);
            around = RECT { left: origin.x, top: origin.y, right: origin.x + around.right, bottom: origin.y + around.bottom };
            let flags = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let (w, h) = (around.right - around.left, around.bottom - around.top);
            let window =
                CreateWindowExW(flags, &shade_name, None, WS_POPUP, around.left, around.top, w, h, Some(owner), None, Some(instance), None)?;
            SetLayeredWindowAttributes(window, COLORREF(0), if self.theme.dark { 128 } else { 92 }, LWA_ALPHA)?;
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            shade = Some(window);
        } else {
            SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&mut around as *mut RECT).cast()), Default::default())?;
        }
        // 主窗口有一半在屏幕外时，询问框仍要完整可见
        let middle = POINT { x: (around.left + around.right) / 2, y: (around.top + around.bottom) / 2 };
        let mut screen = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(middle, MONITOR_DEFAULTTONEAREST), &mut screen);
        let work = screen.rcWork;
        let x = (middle.x - width / 2).min(work.right - width).max(work.left);
        let y = (middle.y - height / 2).min(work.bottom - height).max(work.top);
        let extra = if owner.is_none() { WS_EX_TOPMOST } else { WINDOW_EX_STYLE(0) };
        CURRENT.with(|slot| *slot.borrow_mut() = Some(self.clone()));
        let title = HSTRING::from(harness::i18n::app_name());
        let window = CreateWindowExW(extra, &name, &title, WS_POPUP, x, y, width, height, owner, None, Some(instance), None)?;
        self.window.set(window);
        if let Some(shade) = shade {
            // 遮罩是工具窗口，系统会把它排到询问框上面，结果询问框被自己压住、看起来整片发灰。
            // 显式把遮罩压到询问框下面。
            let _ = SetWindowPos(shade, Some(window), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, (&corner as *const _ as *const i32).cast(), 4);
        if let Some(owner) = owner {
            let _ = EnableWindow(owner, false);
        }
        let _ = ShowWindow(window, SW_SHOW);
        let _ = SetForegroundWindow(window);

        let mut message = MSG::default();
        while self.result.get().is_none() {
            if !GetMessageW(&mut message, None, 0, 0).as_bool() {
                // 程序正在退出，把退出消息还给外层循环
                PostQuitMessage(message.wParam.0 as i32);
                break;
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        // 先恢复主窗口再关掉自己，否则焦点会跳到别的程序
        if let Some(owner) = owner {
            let _ = EnableWindow(owner, true);
        }
        let _ = DestroyWindow(window);
        if let Some(shade) = shade {
            let _ = DestroyWindow(shade);
        }
        CURRENT.with(|slot| *slot.borrow_mut() = None);
        if let Some(owner) = owner {
            if IsWindowVisible(owner).as_bool() {
                let _ = SetForegroundWindow(owner);
            }
        }
        Ok(self.result.get().flatten())
    }

    fn pick(&self, index: usize) {
        if let Some((id, _, _)) = self.choices.get(index) {
            self.result.set(Some(Some(*id)));
        }
    }

    fn hit(&self, lparam: LPARAM) -> Option<usize> {
        let scale = self.dpi as f32 / 96.0;
        let (x, y) = (lparam.0 as i16 as f32 / scale, (lparam.0 >> 16) as i16 as f32 / scale);
        self.spots.borrow().iter().position(|a| contains(a, x, y))
    }

    fn redraw(&self) {
        let _ = unsafe { InvalidateRect(Some(self.window.get()), None, false) };
    }

    fn handle(&self, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<isize> {
        match message {
            WM_PAINT => buffered(self.window.get(), |dc, part| {
                let result = self.kit.draw(dc, part, self.dpi, |c| {
                    self.render(Some(c));
                });
                if let Err(e) = result {
                    harness::log!("询问框绘制失败：{e}");
                }
            }),
            WM_ERASEBKGND => return Some(1),
            WM_MOUSEMOVE => {
                let hit = self.hit(lparam);
                if self.hover.replace(hit) != hit {
                    self.keyboard.set(false);
                    self.redraw();
                }
            }
            WM_LBUTTONUP => {
                if let Some(index) = self.hit(lparam) {
                    self.pick(index);
                }
            }
            WM_KEYDOWN => {
                let count = self.choices.len().max(1);
                let back = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                let step = match VIRTUAL_KEY(wparam.0 as u16) {
                    VK_ESCAPE => {
                        self.result.set(Some(None));
                        0
                    }
                    VK_RETURN | VK_SPACE => {
                        self.pick(self.focus.get());
                        0
                    }
                    VK_TAB if back => count - 1,
                    VK_LEFT | VK_UP => count - 1,
                    VK_TAB | VK_RIGHT | VK_DOWN => 1,
                    _ => 0,
                };
                if step > 0 {
                    self.focus.set((self.focus.get() + step) % count);
                    self.keyboard.set(true);
                    self.redraw();
                }
            }
            WM_APP_PICK => self.result.set(Some(Some(wparam.0 as i32))),
            WM_CLOSE => self.result.set(Some(None)),
            _ => return None,
        }
        Some(0)
    }

    /// 排版并画出来；没有画布时只量高度。
    fn render(&self, canvas: Option<&Canvas>) -> f32 {
        let (t, kit, width) = (&self.theme, &*self.kit, self.width);
        let draw = |f: &dyn Fn(&Canvas)| {
            if let Some(c) = canvas {
                f(c);
            }
        };
        let inner = width - PAD * 2.0;
        draw(&|c| c.fill(area(0.0, 0.0, width, 4000.0), t.pop));
        let mut y = if self.bar { 20.0 } else { 22.0 };

        // 图标、标题和说明
        let (wash, ink) = match self.tone {
            Tone::Danger => (t.bad_bg, t.bad),
            Tone::Warn => (t.warn_bg, t.warn_text),
            Tone::Info => (t.blue_bg, t.link),
        };
        let badge = area(PAD, y, PAD + 38.0, y + 38.0);
        draw(&|c| {
            c.round(badge, 10.0, wash);
            c.icon(self.icon, inset(badge, 9.0, 9.0), ink, 1.6);
        });
        let text_left = PAD + 52.0;
        let text_width = width - PAD - text_left;
        let headline_height = kit.height(&self.headline, Font::Lead, text_width);
        let detail_height = if self.detail.is_empty() { 0.0 } else { kit.height(&self.detail, Font::Body, text_width) };
        let top = y + if headline_height + detail_height < 30.0 { (38.0 - headline_height) / 2.0 } else { 0.0 };
        draw(&|c| {
            c.paragraph(&self.headline, area(text_left, top, width - PAD, top + headline_height + 4.0), Font::Lead, t.text);
            if !self.detail.is_empty() {
                let y = top + headline_height + 3.0;
                c.paragraph(&self.detail, area(text_left, y, width - PAD, y + detail_height + 4.0), Font::Body, t.dim);
            }
        });
        y += (headline_height + if detail_height > 0.0 { 3.0 + detail_height } else { 0.0 }).max(38.0) + 16.0;

        if !self.block.is_empty() {
            let height = kit.height_upto(&self.block, Font::Mono, inner - 28.0, 8.0);
            let block = area(PAD, y, width - PAD, y + height + 24.0);
            draw(&|c| {
                c.round(block, 8.0, t.card);
                c.clipped(inset(block, 0.0, 10.0), || {
                    c.paragraph(&self.block, area(block.left + 14.0, block.top + 12.0, block.right - 14.0, block.bottom - 10.0), Font::Mono, t.text);
                });
            });
            y = block.bottom + 12.0;
        }
        if !self.facts.is_empty() {
            for (label, value) in &self.facts {
                let height = kit.height(value, Font::Small, inner - 76.0).max(18.0);
                draw(&|c| {
                    c.text(label, area(PAD, y, PAD + 64.0, y + 18.0), Font::Small, t.dim, Align::Left);
                    c.paragraph(value, area(PAD + 76.0, y, width - PAD, y + height + 2.0), Font::Small, t.text);
                });
                y += height + 6.0;
            }
            y += 6.0;
        }
        if !self.lines.is_empty() {
            let list = area(PAD, y, width - PAD, y + 8.0 + self.lines.len() as f32 * 30.0);
            draw(&|c| {
                c.round(list, 8.0, t.card);
                for (index, (dot, title, state)) in self.lines.iter().enumerate() {
                    let top = list.top + 4.0 + index as f32 * 30.0;
                    c.dot(list.left + 16.0, top + 15.0, 4.0, *dot);
                    let state_width = kit.width(state, Font::Small);
                    c.text(state, area(list.right - 12.0 - state_width - 1.0, top, list.right - 12.0, top + 30.0), Font::Small, t.dim, Align::Right);
                    c.text(title, area(list.left + 30.0, top, list.right - 24.0 - state_width, top + 30.0), Font::Body, t.text, Align::Left);
                }
            });
            y = list.bottom + 12.0;
        }
        if !self.note.is_empty() {
            let height = kit.height(&self.note, Font::Small, inner - 48.0);
            let note = area(PAD, y, width - PAD, y + height + 20.0);
            draw(&|c| {
                c.round(note, 8.0, t.blue_bg);
                c.icon(icon::INFO, area(note.left + 12.0, note.top + 11.0, note.left + 28.0, note.top + 27.0), t.link, 1.6);
                c.paragraph(&self.note, area(note.left + 36.0, note.top + 10.0, note.right - 12.0, note.bottom), Font::Small, t.text);
            });
            y = note.bottom + 12.0;
        }

        let mut spots = Vec::new();
        if self.bar {
            y += 6.0;
            let strip = area(0.0, y, width, y + 62.0);
            draw(&|c| {
                c.fill(strip, t.side);
                c.fill(area(0.0, y, width, y + 1.0), t.line);
            });
            let top = y + 14.0;
            let sizes: Vec<f32> = self.choices.iter().map(|(_, text, _)| kit.width(text, Font::Strong) + 34.0).collect();
            let mut right = width - PAD;
            let mut places = vec![Area::default(); self.choices.len()];
            for index in (1..self.choices.len()).rev() {
                places[index] = area(right - sizes[index], top, right, top + 34.0);
                right -= sizes[index] + 8.0;
            }
            if let Some(first) = sizes.first() {
                places[0] = area(PAD, top, PAD + first, top + 34.0);
            }
            spots = places;
            y = strip.bottom;
        } else {
            y += 4.0;
            let count = self.choices.len().max(1) as f32;
            let each = (inner - 8.0 * (count - 1.0)) / count;
            for index in 0..self.choices.len() {
                let x = PAD + index as f32 * (each + 8.0);
                spots.push(area(x, y, x + each, y + 36.0));
            }
            y += 36.0;
            if !self.foot.is_empty() {
                let height = kit.height(&self.foot, Font::Small, inner);
                draw(&|c| c.paragraph(&self.foot, area(PAD, y + 12.0, width - PAD, y + 14.0 + height), Font::Small, t.dim));
                y += 12.0 + height;
            }
            y += 20.0;
        }
        if let Some(c) = canvas {
            for (index, (spot, (_, text, style))) in spots.iter().zip(&self.choices).enumerate() {
                self.draw_button(c, index, *spot, text, *style);
            }
            self.spots.replace(spots);
        }
        y
    }

    fn draw_button(&self, c: &Canvas, index: usize, a: Area, text: &str, style: Style) {
        let t = &self.theme;
        let hover = self.hover.get() == Some(index);
        let radius = 8.0;
        let ink = match style {
            Style::Primary => {
                c.round(a, radius, fade(t.button, if hover { 0.88 } else { 1.0 }));
                t.button_text
            }
            Style::Danger => {
                c.round(a, radius, fade(t.bad, if hover { 0.88 } else { 1.0 }));
                t.page
            }
            Style::Quiet | Style::Plain => {
                c.round(a, radius, t.pop);
                c.outline(a, radius, t.line, 1.0);
                if hover {
                    c.round(a, radius, fade(t.text, 0.06));
                }
                if style == Style::Quiet {
                    t.bad
                } else {
                    t.text
                }
            }
        };
        let font = if style == Style::Plain { Font::Body } else { Font::Strong };
        c.text(text, area(a.left, a.top, a.right, a.bottom - 1.0), font, ink, Align::Center);
        // 用键盘操作时标出当前选项
        if self.keyboard.get() && self.focus.get() == index {
            c.outline(area(a.left - 3.0, a.top - 3.0, a.right + 3.0, a.bottom + 3.0), radius + 3.0, t.brand, 2.0);
        }
    }
}

extern "system" fn dialog_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let dialog = CURRENT.with(|slot| slot.borrow().clone()).filter(|d| d.window.get() == window);
    match dialog.and_then(|d| d.handle(message, wparam, lparam)) {
        Some(result) => LRESULT(result),
        None => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

extern "system" fn shade_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}
