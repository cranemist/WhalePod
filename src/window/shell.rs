//! 和系统外壳打交道的零碎：托盘、剪贴板、打开链接。

use std::path::Path;

use windows::core::{w, BOOL, HSTRING, PCWSTR};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HINSTANCE, HWND};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP, HDC,
};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::Controls::{LoadIconMetric, LIM_SMALL};
use windows::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, GetIconInfo, HICON, ICONINFO, SW_SHOWNORMAL};

pub const WM_APP_TRAY: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 20;

/// 用系统默认程序打开网址或文件夹。
pub fn open(target: &str) -> bool {
    let result = unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(target), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    result.0 as usize > 32
}

/// 打开文件夹并选中指定文件。
pub fn reveal(file: &Path) -> bool {
    let argument = HSTRING::from(format!("/select,\"{}\"", file.display()));
    let result = unsafe { ShellExecuteW(None, w!("open"), w!("explorer.exe"), &argument, PCWSTR::null(), SW_SHOWNORMAL) };
    result.0 as usize > 32
}

pub fn copy(window: HWND, text: &str) -> bool {
    const CF_UNICODETEXT: u32 = 13;
    let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, std::mem::size_of_val(wide.as_slice())) else { return false };
        let pointer = GlobalLock(memory) as *mut u16;
        if pointer.is_null() {
            let _ = GlobalFree(Some(memory));
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), pointer, wide.len());
        let _ = GlobalUnlock(memory);
        // 别的程序可能正占着剪贴板，稍等再试
        let opened = (0..5).any(|i| {
            if i > 0 {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            OpenClipboard(Some(window)).is_ok()
        });
        let done = opened && EmptyClipboard().is_ok() && SetClipboardData(CF_UNICODETEXT, Some(HANDLE(memory.0))).is_ok();
        if opened {
            let _ = CloseClipboard();
        }
        if !done {
            // 交出去之后归剪贴板管，没交成功才自己释放
            let _ = GlobalFree(Some(memory));
        }
        done
    }
}

/// 托盘图标，程序开着就一直在。
pub struct Tray {
    window: HWND,
    icon: HICON,
}

impl Tray {
    pub fn show(window: HWND, icon: HICON, tip: &str) -> Tray {
        let tray = Tray { window, icon };
        let mut data = tray.data();
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        fill(&mut data.szTip, tip);
        let _ = unsafe { Shell_NotifyIconW(NIM_ADD, &data) };
        tray
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.window,
            uID: 1,
            uCallbackMessage: WM_APP_TRAY,
            hIcon: self.icon,
            ..Default::default()
        }
    }

    pub fn tip(&self, text: &str) {
        let mut data = self.data();
        data.uFlags = NIF_TIP | NIF_SHOWTIP;
        fill(&mut data.szTip, text);
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
    }

    pub fn notify(&self, title: &str, text: &str) {
        let mut data = self.data();
        data.uFlags = NIF_INFO;
        data.dwInfoFlags = NIIF_INFO;
        fill(&mut data.szInfoTitle, title);
        fill(&mut data.szInfo, text);
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
    }

    pub fn set_icon(&self, icon: HICON) {
        let mut data = self.data();
        data.uFlags = NIF_ICON;
        data.hIcon = icon;
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
    }
}

/// 托盘用的小图标（按屏幕缩放取合适的尺寸），和右下角带橙点的一份。
pub fn tray_icons(instance: HINSTANCE) -> (HICON, HICON) {
    // 图标资源编号为 1
    let plain = unsafe { LoadIconMetric(Some(instance), PCWSTR(1 as *const u16), LIM_SMALL) }.unwrap_or_default();
    if plain.is_invalid() {
        return (plain, plain);
    }
    let badge = unsafe { with_dot(plain) }.unwrap_or(plain);
    (plain, badge)
}

/// 在图标右下角加一个橙色圆点，圆点周围挖空一圈，深浅色任务栏上都看得清。
unsafe fn with_dot(icon: HICON) -> Option<HICON> {
    let mut info = ICONINFO::default();
    GetIconInfo(icon, &mut info).ok()?;
    let screen = GetDC(None);
    let result = paint_dot(screen, &info);
    ReleaseDC(None, screen);
    let _ = DeleteObject(info.hbmColor.into());
    let _ = DeleteObject(info.hbmMask.into());
    result
}

unsafe fn paint_dot(screen: HDC, info: &ICONINFO) -> Option<HICON> {
    let mut size = BITMAP::default();
    if GetObjectW(info.hbmColor.into(), std::mem::size_of::<BITMAP>() as i32, Some((&mut size as *mut BITMAP).cast())) == 0 {
        return None;
    }
    let (width, height) = (size.bmWidth, size.bmHeight);
    if width <= 0 || height <= 0 {
        return None;
    }
    let mut header = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // 负数表示从上往下存
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let count = (width * height) as usize;
    let mut pixels = vec![0u8; count * 4];
    if GetDIBits(screen, info.hbmColor, 0, height as u32, Some(pixels.as_mut_ptr().cast()), &mut header, DIB_RGB_COLORS) == 0 {
        return None;
    }
    // 老式图标没有透明度，用遮罩补上：遮罩里白色是透明
    if pixels.chunks(4).all(|p| p[3] == 0) {
        let mut mask = vec![0u8; count * 4];
        if GetDIBits(screen, info.hbmMask, 0, height as u32, Some(mask.as_mut_ptr().cast()), &mut header, DIB_RGB_COLORS) == 0 {
            return None;
        }
        for (pixel, m) in pixels.chunks_mut(4).zip(mask.chunks(4)) {
            pixel[3] = if m[0] == 0 { 255 } else { 0 };
        }
    }
    dot(&mut pixels, width as usize, height as usize);

    let mut bits = std::ptr::null_mut();
    let color: HBITMAP = CreateDIBSection(Some(screen), &header, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
    std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());
    // 全零的遮罩：透明与否完全看颜色里的透明度
    let stride = ((width as usize + 15) / 16) * 2;
    let zeros = vec![0u8; stride * height as usize];
    let mask = CreateBitmap(width, height, 1, 1, Some(zeros.as_ptr().cast()));
    let made = CreateIconIndirect(&ICONINFO { fIcon: BOOL::from(true), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color });
    let _ = DeleteObject(color.into());
    let _ = DeleteObject(mask.into());
    made.ok()
}

/// 在从上往下存的 BGRA 像素上画圆点（不预乘透明度），边缘抗锯齿。
fn dot(pixels: &mut [u8], width: usize, height: usize) {
    const ORANGE: [f32; 3] = [11.0, 138.0, 245.0];
    let size = width.min(height) as f32;
    let radius = size * 0.22;
    let ring = (size / 16.0).max(1.0);
    let (cx, cy) = (width as f32 - radius - size / 32.0, height as f32 - radius - size / 32.0);
    for y in 0..height {
        for x in 0..width {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let hole = (radius + ring + 0.5 - d).clamp(0.0, 1.0);
            let fill = (radius + 0.5 - d).clamp(0.0, 1.0);
            if hole == 0.0 {
                continue;
            }
            let p = &mut pixels[(y * width + x) * 4..][..4];
            let base = p[3] as f32 / 255.0 * (1.0 - hole);
            let alpha = fill + base * (1.0 - fill);
            for c in 0..3 {
                let value = if alpha > 0.0 { (ORANGE[c] * fill + p[c] as f32 * base * (1.0 - fill)) / alpha } else { 0.0 };
                p[c] = value.round().clamp(0.0, 255.0) as u8;
            }
            p[3] = (alpha * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &self.data()) };
    }
}

fn fill<const N: usize>(target: &mut [u16; N], text: &str) {
    for (slot, unit) in target.iter_mut().zip(text.encode_utf16().take(N - 1).chain(Some(0))) {
        *slot = unit;
    }
}
