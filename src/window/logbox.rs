//! 失败页里的日志块：原生的只读多行编辑框，能选中、复制、滚动。
//! 其余界面还是自己画的，只有这一块借用系统控件，省得自己实现选区和滚动条。

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, DeleteObject, SetBkColor, SetTextColor, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, DEFAULT_CHARSET,
    FW_NORMAL, HBRUSH, HDC, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::paint::Color;
use crate::view::Theme;

pub struct LogBox {
    window: HWND,
    font: HFONT,
    brush: HBRUSH,
    text: String,
    rect: RECT,
    dpi: u32,
    background: COLORREF,
    foreground: COLORREF,
    shown: bool,
}

impl LogBox {
    pub fn new(parent: HWND, instance: HINSTANCE) -> Option<LogBox> {
        let edit = WINDOW_STYLE((ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL | ES_NOHIDESEL) as u32);
        let style = WS_CHILD | WS_VSCROLL | edit;
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("EDIT"),
                PCWSTR::null(),
                style,
                0,
                0,
                10,
                10,
                Some(parent),
                None,
                Some(instance),
                None,
            )
            .ok()?
        };
        let font = make_font(96);
        unsafe {
            SendMessageW(window, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        }
        Some(LogBox {
            window,
            font,
            brush: unsafe { CreateSolidBrush(COLORREF(0x00ff_ffff)) },
            text: String::new(),
            rect: RECT { left: 0, top: 0, right: 0, bottom: 0 },
            dpi: 96,
            background: COLORREF(0x00ff_ffff),
            foreground: COLORREF(0),
            shown: false,
        })
    }

    pub fn window(&self) -> HWND {
        self.window
    }

    pub fn show(&mut self, rect: RECT, text: &str, theme: Theme, dpi: u32) {
        if self.dpi != dpi {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.font.0));
            }
            self.font = make_font(dpi);
            unsafe {
                SendMessageW(self.window, WM_SETFONT, Some(WPARAM(self.font.0 as usize)), Some(LPARAM(1)));
            }
            self.dpi = dpi;
        }
        if self.text != text {
            let text = HSTRING::from(text);
            unsafe {
                let _ = SetWindowTextW(self.window, &text);
            }
            self.text = text.to_string();
        }
        let same = self.rect.left == rect.left && self.rect.top == rect.top && self.rect.right == rect.right && self.rect.bottom == rect.bottom;
        if !same {
            unsafe {
                let _ = SetWindowPos(
                    self.window,
                    None,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            self.rect = rect;
        }
        let background = colorref(theme.card);
        if background != self.background {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.brush.0));
            }
            self.brush = unsafe { CreateSolidBrush(background) };
            self.background = background;
        }
        self.foreground = colorref(theme.dim);
        if !self.shown {
            unsafe {
                let _ = ShowWindow(self.window, SW_SHOW);
            }
            self.shown = true;
        }
    }

    pub fn hide(&mut self) {
        if self.shown {
            unsafe {
                let _ = ShowWindow(self.window, SW_HIDE);
            }
            self.shown = false;
        }
    }

    /// 父窗口收到 WM_CTLCOLOREDIT 时调用，返回背景刷子。
    pub fn colors(&self, hdc: HDC) -> HBRUSH {
        unsafe {
            SetBkColor(hdc, self.background);
            SetTextColor(hdc, self.foreground);
        }
        self.brush
    }
}

impl Drop for LogBox {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(HGDIOBJ(self.font.0));
            let _ = DeleteObject(HGDIOBJ(self.brush.0));
        }
    }
}

fn make_font(dpi: u32) -> HFONT {
    unsafe {
        CreateFontW(
            -(13 * dpi as i32 / 96),
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Consolas"),
        )
    }
}

fn colorref(color: Color) -> COLORREF {
    let r = (color.r.clamp(0.0, 1.0) * 255.0).round() as u32;
    let g = (color.g.clamp(0.0, 1.0) * 255.0).round() as u32;
    let b = (color.b.clamp(0.0, 1.0) * 255.0).round() as u32;
    COLORREF(r | (g << 8) | (b << 16))
}
