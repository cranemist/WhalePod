//! 绘制工具箱：Direct2D 画图形，DirectWrite 排文字，图标用系统自带的图标字体。
//! 用软件渲染目标，不占显卡资源；所有尺寸以 96 DPI 为准，缩放由 Direct2D 处理。

use std::cell::RefCell;
use std::collections::HashMap;

use harness::i18n::{self, Lang};
use windows::core::{w, Result, BOOL, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EndPaint, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HDC, PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::UI::Controls::LoadIconWithScaleDown;
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, DrawIconEx, DI_NORMAL};
use windows_numerics::{Matrix3x2, Vector2};

pub type Area = D2D_RECT_F;
pub type Color = D2D1_COLOR_F;

pub const fn area(left: f32, top: f32, right: f32, bottom: f32) -> Area {
    Area { left, top, right, bottom }
}

pub fn inset(a: Area, x: f32, y: f32) -> Area {
    area(a.left + x, a.top + y, a.right - x, a.bottom - y)
}

pub fn contains(a: &Area, x: f32, y: f32) -> bool {
    x >= a.left && x < a.right && y >= a.top && y < a.bottom
}

pub const fn rgb(hex: u32) -> Color {
    Color { r: (hex >> 16 & 255) as f32 / 255.0, g: (hex >> 8 & 255) as f32 / 255.0, b: (hex & 255) as f32 / 255.0, a: 1.0 }
}

pub fn fade(color: Color, alpha: f32) -> Color {
    Color { a: color.a * alpha, ..color }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Font {
    Display,
    /// 控制台页面的大标题。
    Title,
    Heading,
    /// 卡片的小标题、列表里的任务名。
    Section,
    Body,
    Strong,
    Small,
    Number,
    /// 命令和日志用的等宽字。
    Mono,
    /// 弹窗的标题。
    Lead,
    /// 角标里的数字。
    Badge,
    Icon,
    WindowIcon,
    LargeIcon,
}

#[derive(Clone, Copy)]
pub enum Align {
    Left,
    Center,
    Right,
}

pub struct Kit {
    factory: ID2D1Factory,
    write: IDWriteFactory,
    target: ID2D1DCRenderTarget,
    fonts: HashMap<Font, IDWriteTextFormat>,
    logos: RefCell<HashMap<i32, ID2D1Bitmap>>,
    /// 量过的文字宽度；动画每帧都要用，重新量很费时间。
    widths: RefCell<HashMap<(Font, String), f32>>,
    /// 线条图标解析后的形状，按路径文字缓存。
    shapes: RefCell<HashMap<&'static str, Option<ID2D1PathGeometry>>>,
    /// 线头和拐角都是圆的，和效果图里的图标一致。
    round_stroke: Option<ID2D1StrokeStyle>,
    instance: HINSTANCE,
}

impl Kit {
    pub fn new(instance: HINSTANCE) -> Result<Kit> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE },
                ..Default::default()
            })?;
            // 拉丁字母和数字用系统界面字体，汉字由系统自动接到微软雅黑
            let text = pick(&write, w!("Segoe UI Variable Text"), w!("Segoe UI"));
            let display = pick(&write, w!("Segoe UI Variable Display"), w!("Segoe UI"));
            // 加粗的文字中英混排多，整段用同一种字体，粗细才一致。
            // 日文、韩文换成各自系统的字体，缺字时再退到正文的字体。
            let strong = match i18n::current() {
                Lang::Zh => pick(&write, w!("Microsoft YaHei UI"), text),
                Lang::Ja => pick(&write, w!("Yu Gothic UI"), text),
                Lang::Ko => pick(&write, w!("Malgun Gothic"), text),
                Lang::En => text,
            };
            let icons = pick(&write, w!("Segoe Fluent Icons"), w!("Segoe MDL2 Assets"));
            let mono = pick(&write, w!("Cascadia Mono"), w!("Consolas"));
            // 区域名决定汉字、假名、谚文缺字时接哪种字体
            let locale = HSTRING::from(i18n::locale());
            let mut fonts = HashMap::new();
            for (font, family, weight, size) in [
                (Font::Display, display, 600, 26.0),
                (Font::Title, strong, 700, 21.0),
                (Font::Heading, strong, 700, 18.0),
                (Font::Section, strong, 700, 13.5),
                (Font::Body, text, 400, 13.0),
                (Font::Strong, strong, 700, 12.5),
                (Font::Small, text, 400, 12.0),
                (Font::Number, display, 600, 20.0),
                (Font::Mono, mono, 400, 12.0),
                (Font::Lead, strong, 700, 15.5),
                (Font::Badge, strong, 700, 11.0),
                (Font::Icon, icons, 400, 15.0),
                (Font::WindowIcon, icons, 400, 10.0),
                (Font::LargeIcon, icons, 400, 26.0),
            ] {
                let format = write.CreateTextFormat(
                    family,
                    None,
                    DWRITE_FONT_WEIGHT(weight),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    &locale,
                )?;
                format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let dots = write.CreateEllipsisTrimmingSign(&format)?;
                let trimming = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
                format.SetTrimming(&trimming, &dots)?;
                fonts.insert(font, format);
            }
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let round_stroke = factory
                .CreateStrokeStyle(
                    &D2D1_STROKE_STYLE_PROPERTIES {
                        startCap: D2D1_CAP_STYLE_ROUND,
                        endCap: D2D1_CAP_STYLE_ROUND,
                        dashCap: D2D1_CAP_STYLE_ROUND,
                        lineJoin: D2D1_LINE_JOIN_ROUND,
                        miterLimit: 10.0,
                        dashStyle: D2D1_DASH_STYLE_SOLID,
                        dashOffset: 0.0,
                    },
                    None,
                )
                .ok();
            Ok(Kit {
                factory,
                write,
                target,
                fonts,
                logos: RefCell::default(),
                widths: RefCell::default(),
                shapes: RefCell::default(),
                round_stroke,
                instance,
            })
        }
    }

    /// 把 `body` 画到 `dc` 上。`pixels` 是这块画布对应的窗口区域，坐标仍按整个窗口计算。
    pub fn draw(&self, dc: HDC, pixels: RECT, dpi: u32, body: impl FnOnce(&Canvas)) -> Result<()> {
        unsafe {
            let size = RECT { left: 0, top: 0, right: pixels.right - pixels.left, bottom: pixels.bottom - pixels.top };
            self.target.BindDC(dc, &size)?;
            self.target.SetDpi(dpi as f32, dpi as f32);
            let scale = dpi as f32 / 96.0;
            self.target.BeginDraw();
            self.target.SetTransform(&Matrix3x2::translation(-pixels.left as f32 / scale, -pixels.top as f32 / scale));
            let part = area(pixels.left as f32 / scale, pixels.top as f32 / scale, pixels.right as f32 / scale, pixels.bottom as f32 / scale);
            body(&Canvas { kit: self, scale, part });
            self.target.EndDraw(None, None)
        }
    }

    pub fn width(&self, text: &str, font: Font) -> f32 {
        let key = (font, text.to_string());
        if let Some(width) = self.widths.borrow().get(&key) {
            return *width;
        }
        let width = self.measure(text, font, 10_000.0).map_or(0.0, |m| m.widthIncludingTrailingWhitespace);
        let mut widths = self.widths.borrow_mut();
        // 内存数字一直在变，攒多了就重来
        if widths.len() > 300 {
            widths.clear();
        }
        widths.insert(key, width);
        width
    }

    /// 按给定宽度换行后的高度。
    pub fn height(&self, text: &str, font: Font, width: f32) -> f32 {
        self.measure(text, font, width).map_or(0.0, |m| m.height)
    }

    /// 同上，但最多算 `lines` 行；画的时候放不下的部分会被截掉并加省略号。
    pub fn height_upto(&self, text: &str, font: Font, width: f32, lines: f32) -> f32 {
        let line = self.height(t!("国"), font, 1000.0);
        self.height(text, font, width).min(line * lines + 0.5)
    }

    fn layout(&self, text: &str, font: Font, width: f32, height: f32) -> Result<IDWriteTextLayout> {
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let layout = self.write.CreateTextLayout(&wide, &self.fonts[&font], width, height)?;
            // 命令和路径里常有很长的一串不带空格，放不下就从中间断开
            if layout.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK).is_err() {
                layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            }
            layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
            layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
            layout.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_PROPORTIONAL, 1.22, 0.96)?;
            Ok(layout)
        }
    }

    fn measure(&self, text: &str, font: Font, width: f32) -> Option<DWRITE_TEXT_METRICS> {
        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe { self.layout(text, font, width, 10_000.0).ok()?.GetMetrics(&mut metrics).ok()? };
        Some(metrics)
    }

    /// 把 20×20 坐标里的 SVG 路径变成形状；同一条路径只解析一次。
    fn shape(&self, path: &'static str) -> Option<ID2D1PathGeometry> {
        if let Some(shape) = self.shapes.borrow().get(path) {
            return shape.clone();
        }
        let shape = unsafe { build_path(&self.factory, path).ok() };
        if shape.is_none() {
            harness::log!("图标路径无法解析：{path}");
        }
        self.shapes.borrow_mut().insert(path, shape.clone());
        shape
    }

    /// 程序图标，按实际像素大小取，避免缩放发虚。
    fn logo(&self, pixels: i32) -> Option<ID2D1Bitmap> {
        if let Some(bitmap) = self.logos.borrow().get(&pixels) {
            return Some(bitmap.clone());
        }
        unsafe {
            let icon = LoadIconWithScaleDown(Some(self.instance), PCWSTR(1 as *const u16), pixels, pixels).ok()?;
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: pixels,
                    biHeight: -pixels,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            let dc = CreateCompatibleDC(None);
            let previous = SelectObject(dc, bitmap.into());
            let count = (pixels * pixels) as usize;
            let buffer = std::slice::from_raw_parts_mut(bits as *mut u32, count);
            buffer.fill(0xffff_ffff);
            let _ = DrawIconEx(dc, 0, 0, icon, pixels, pixels, 0, None, DI_NORMAL);
            buffer.iter_mut().for_each(|p| *p |= 0xff00_0000);
            let properties = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            let size = D2D_SIZE_U { width: pixels as u32, height: pixels as u32 };
            let result = self.target.CreateBitmap(size, Some(bits), pixels as u32 * 4, &properties);
            SelectObject(dc, previous);
            let _ = DeleteDC(dc);
            let _ = DeleteObject(bitmap.into());
            let _ = DestroyIcon(icon);
            let result = result.ok()?;
            self.logos.borrow_mut().insert(pixels, result.clone());
            Some(result)
        }
    }
}

/// 处理 WM_PAINT：先画到内存里再一次贴上去，不闪烁。
pub fn buffered(window: HWND, draw: impl FnOnce(HDC, RECT)) {
    unsafe {
        let mut info = PAINTSTRUCT::default();
        let screen = BeginPaint(window, &mut info);
        let part = info.rcPaint;
        let (width, height) = (part.right - part.left, part.bottom - part.top);
        if width > 0 && height > 0 {
            let memory = CreateCompatibleDC(Some(screen));
            let bitmap = CreateCompatibleBitmap(screen, width, height);
            let previous = SelectObject(memory, bitmap.into());
            draw(memory, part);
            let _ = BitBlt(screen, part.left, part.top, width, height, Some(memory), 0, 0, SRCCOPY);
            SelectObject(memory, previous);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(memory);
        }
        let _ = EndPaint(window, &info);
    }
}

fn pick(write: &IDWriteFactory, wanted: PCWSTR, fallback: PCWSTR) -> PCWSTR {
    let (mut collection, mut index, mut exists) = (None, 0, BOOL::default());
    unsafe {
        if write.GetSystemFontCollection(&mut collection, false).is_ok() {
            if let Some(fonts) = collection {
                let _ = fonts.FindFamilyName(wanted, &mut index, &mut exists);
            }
        }
    }
    if exists.as_bool() {
        wanted
    } else {
        fallback
    }
}

pub struct Canvas<'a> {
    pub kit: &'a Kit,
    scale: f32,
    /// 这次要重画的范围。
    part: Area,
}

impl Canvas<'_> {
    /// 排文字最费时间，不在重画范围里的就跳过。
    fn needed(&self, a: &Area) -> bool {
        a.left < a.right && a.left < self.part.right && a.right > self.part.left && a.top < self.part.bottom && a.bottom > self.part.top
    }

    fn brush(&self, color: Color) -> Option<ID2D1SolidColorBrush> {
        unsafe { self.kit.target.CreateSolidColorBrush(&color, None).ok() }
    }

    pub fn fill(&self, a: Area, color: Color) {
        if let Some(brush) = self.brush(color) {
            unsafe { self.kit.target.FillRectangle(&a, &brush) };
        }
    }

    pub fn round(&self, a: Area, radius: f32, color: Color) {
        if let Some(brush) = self.brush(color) {
            unsafe { self.kit.target.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: a, radiusX: radius, radiusY: radius }, &brush) };
        }
    }

    pub fn outline(&self, a: Area, radius: f32, color: Color, width: f32) {
        if let Some(brush) = self.brush(color) {
            let rect = inset(a, width / 2.0, width / 2.0);
            let shape = D2D1_ROUNDED_RECT { rect, radiusX: radius, radiusY: radius };
            unsafe { self.kit.target.DrawRoundedRectangle(&shape, &brush, width, None) };
        }
    }

    pub fn dot(&self, x: f32, y: f32, radius: f32, color: Color) {
        if let Some(brush) = self.brush(color) {
            unsafe { self.kit.target.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: radius, radiusY: radius }, &brush) };
        }
    }

    /// 单行文字，垂直居中，放不下时末尾用省略号。
    pub fn text(&self, text: &str, a: Area, font: Font, color: Color, align: Align) {
        if !self.needed(&a) {
            return;
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        let (Some(brush), Some(format)) = (self.brush(color), self.kit.fonts.get(&font)) else { return };
        let align = match align {
            Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
        };
        unsafe {
            let _ = format.SetTextAlignment(align);
            self.kit.target.DrawText(&wide, format, &a, &brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    /// 自动换行的一段文字，超出区域的部分裁掉。
    pub fn paragraph(&self, text: &str, a: Area, font: Font, color: Color) {
        if !self.needed(&a) {
            return;
        }
        if let (Some(brush), Ok(layout)) = (self.brush(color), self.kit.layout(text, font, a.right - a.left, a.bottom - a.top)) {
            let origin = Vector2 { X: a.left, Y: a.top };
            unsafe { self.kit.target.DrawTextLayout(origin, &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_CLIP) };
        }
    }

    pub fn logo(&self, a: Area, radius: f32) {
        let pixels = ((a.right - a.left) * self.scale).round() as i32;
        let Some(bitmap) = self.kit.logo(pixels) else { return };
        // 对齐到整像素再贴，边缘才清晰
        let snap = |value: f32, origin: f32| ((value - origin) * self.scale).round() / self.scale + origin;
        let (x, y) = (snap(a.left, self.part.left), snap(a.top, self.part.top));
        let transform = Matrix3x2 { M11: 1.0 / self.scale, M12: 0.0, M21: 0.0, M22: 1.0 / self.scale, M31: x, M32: y };
        let properties = D2D1_BRUSH_PROPERTIES { opacity: 1.0, transform };
        unsafe {
            if let Ok(brush) = self.kit.target.CreateBitmapBrush(&bitmap, None, Some(&properties)) {
                let size = pixels as f32 / self.scale;
                let shape = D2D1_ROUNDED_RECT { rect: area(x, y, x + size, y + size), radiusX: radius, radiusY: radius };
                self.kit.target.FillRoundedRectangle(&shape, &brush);
            }
        }
    }

    pub fn line(&self, x1: f32, y1: f32, x2: f32, y2: f32, color: Color, width: f32) {
        if let Some(brush) = self.brush(color) {
            unsafe { self.kit.target.DrawLine(Vector2 { X: x1, Y: y1 }, Vector2 { X: x2, Y: y2 }, &brush, width, None) };
        }
    }

    /// 只有上面两个角是圆的，用来画标签页。
    pub fn round_top(&self, a: Area, radius: f32, color: Color) {
        let Some(brush) = self.brush(color) else { return };
        let r = radius.min((a.right - a.left) / 2.0);
        let arc = |x: f32, y: f32| D2D1_ARC_SEGMENT {
            point: Vector2 { X: x, Y: y },
            size: D2D_SIZE_F { width: r, height: r },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: D2D1_ARC_SIZE_SMALL,
        };
        unsafe {
            let Ok(shape) = self.kit.factory.CreatePathGeometry() else { return };
            let Ok(sink) = shape.Open() else { return };
            sink.BeginFigure(Vector2 { X: a.left, Y: a.bottom }, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(Vector2 { X: a.left, Y: a.top + r });
            sink.AddArc(&arc(a.left + r, a.top));
            sink.AddLine(Vector2 { X: a.right - r, Y: a.top });
            sink.AddArc(&arc(a.right, a.top + r));
            sink.AddLine(Vector2 { X: a.right, Y: a.bottom });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_ok() {
                self.kit.target.FillGeometry(&shape, &brush, None);
            }
        }
    }

    /// 线条图标：`path` 是 20×20 坐标里的 SVG 路径，画进 `a`（正方形），线宽按 20 的坐标算。
    pub fn icon(&self, path: &'static str, a: Area, color: Color, stroke: f32) {
        if !self.needed(&a) {
            return;
        }
        let (Some(shape), Some(brush)) = (self.kit.shape(path), self.brush(color)) else { return };
        let size = (a.right - a.left).min(a.bottom - a.top);
        let scale = size / 20.0;
        let (x, y) = (a.left + (a.right - a.left - size) / 2.0, a.top + (a.bottom - a.top - size) / 2.0);
        unsafe {
            let mut before = Matrix3x2::default();
            self.kit.target.GetTransform(&mut before);
            let local = Matrix3x2 { M11: scale, M12: 0.0, M21: 0.0, M22: scale, M31: x, M32: y };
            self.kit.target.SetTransform(&(local * before));
            self.kit.target.DrawGeometry(&shape, &brush, stroke, self.kit.round_stroke.as_ref());
            self.kit.target.SetTransform(&before);
        }
    }

    /// 转圈的加载标记：淡色整圈加一段亮色弧，`turn` 是 0..1 的转动进度。
    pub fn spinner(&self, x: f32, y: f32, radius: f32, turn: f32, track: Color, color: Color, width: f32) {
        if let Some(brush) = self.brush(track) {
            let ring = D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: radius, radiusY: radius };
            unsafe { self.kit.target.DrawEllipse(&ring, &brush, width, None) };
        }
        let Some(brush) = self.brush(color) else { return };
        let angle = turn.fract() * std::f32::consts::TAU;
        let point = |a: f32| Vector2 { X: x + radius * a.sin(), Y: y - radius * a.cos() };
        unsafe {
            let Ok(shape) = self.kit.factory.CreatePathGeometry() else { return };
            let Ok(sink) = shape.Open() else { return };
            sink.BeginFigure(point(angle), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: point(angle + std::f32::consts::FRAC_PI_2),
                size: D2D_SIZE_F { width: radius, height: radius },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: D2D1_ARC_SIZE_SMALL,
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            if sink.Close().is_ok() {
                self.kit.target.DrawGeometry(&shape, &brush, width, self.kit.round_stroke.as_ref());
            }
        }
    }

    /// 只在 `a` 里面画，超出的部分裁掉。
    pub fn clipped(&self, a: Area, body: impl FnOnce()) {
        unsafe { self.kit.target.PushAxisAlignedClip(&a, D2D1_ANTIALIAS_MODE_ALIASED) };
        body();
        unsafe { self.kit.target.PopAxisAlignedClip() };
    }
}

/// 解析 SVG 路径（M L H V C A Z 及其小写形式），坐标范围 20×20。
unsafe fn build_path(factory: &ID2D1Factory, path: &str) -> Result<ID2D1PathGeometry> {
    let shape = factory.CreatePathGeometry()?;
    let sink = shape.Open()?;
    let tokens = tokenize(path);
    let mut i = 0;
    let (mut x, mut y, mut start) = (0.0f32, 0.0f32, (0.0f32, 0.0f32));
    let mut open = false;
    let mut command = 'M';
    let number = |i: &mut usize| -> f32 {
        let value = match tokens.get(*i) {
            Some(Token::Number(n)) => *n,
            _ => 0.0,
        };
        *i += 1;
        value
    };
    let at = |x: f32, y: f32| Vector2 { X: x, Y: y };
    while i < tokens.len() {
        if let Token::Command(c) = tokens[i] {
            command = c;
            i += 1;
        }
        let relative = command.is_ascii_lowercase();
        let (bx, by) = if relative { (x, y) } else { (0.0, 0.0) };
        match command.to_ascii_uppercase() {
            'M' => {
                if open {
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                }
                x = bx + number(&mut i);
                y = by + number(&mut i);
                start = (x, y);
                sink.BeginFigure(at(x, y), D2D1_FIGURE_BEGIN_HOLLOW);
                open = true;
                // M 后面紧跟的坐标按 L 处理
                command = if relative { 'l' } else { 'L' };
            }
            'L' => {
                x = bx + number(&mut i);
                y = by + number(&mut i);
                sink.AddLine(at(x, y));
            }
            'H' => {
                x = bx + number(&mut i);
                sink.AddLine(at(x, y));
            }
            'V' => {
                y = by + number(&mut i);
                sink.AddLine(at(x, y));
            }
            'C' => {
                let (x1, y1) = (bx + number(&mut i), by + number(&mut i));
                let (x2, y2) = (bx + number(&mut i), by + number(&mut i));
                x = bx + number(&mut i);
                y = by + number(&mut i);
                sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: at(x1, y1), point2: at(x2, y2), point3: at(x, y) });
            }
            'A' => {
                let (rx, ry, rotation) = (number(&mut i), number(&mut i), number(&mut i));
                let (large, sweep) = (number(&mut i) != 0.0, number(&mut i) != 0.0);
                x = bx + number(&mut i);
                y = by + number(&mut i);
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: at(x, y),
                    size: D2D_SIZE_F { width: rx, height: ry },
                    rotationAngle: rotation,
                    sweepDirection: if sweep { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE },
                    arcSize: if large { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
                });
            }
            'Z' => {
                if open {
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    open = false;
                }
                (x, y) = start;
                // Z 不带数字；万一后面跟着数字就跳过，免得原地打转
                while matches!(tokens.get(i), Some(Token::Number(_))) {
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    if open {
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
    }
    sink.Close()?;
    Ok(shape)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Token {
    Command(char),
    Number(f32),
}

/// 路径拆成命令和数字。数字之间可以用空格、逗号、负号或第二个小数点分隔。
fn tokenize(path: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let flush = |current: &mut String, tokens: &mut Vec<Token>| {
        if !current.is_empty() {
            tokens.push(Token::Number(current.parse().unwrap_or(0.0)));
            current.clear();
        }
    };
    for c in path.chars() {
        match c {
            'a'..='z' | 'A'..='Z' if c != 'e' && c != 'E' => {
                flush(&mut current, &mut tokens);
                tokens.push(Token::Command(c));
            }
            '-' => {
                if !current.ends_with(['e', 'E']) {
                    flush(&mut current, &mut tokens);
                }
                current.push(c);
            }
            '.' if current.contains('.') => {
                flush(&mut current, &mut tokens);
                current.push(c);
            }
            '0'..='9' | '.' | 'e' | 'E' => current.push(c),
            _ => flush(&mut current, &mut tokens),
        }
    }
    flush(&mut current, &mut tokens);
    tokens
}

#[cfg(test)]
mod tests {
    use super::{tokenize, Token};

    #[test]
    fn splits_compact_svg_numbers() {
        let t = tokenize("M3.5 14a6.5 6.5 0 1 1 13 0M10 14l3-4h.01");
        assert_eq!(t[0], Token::Command('M'));
        assert_eq!(t[3], Token::Command('a'));
        assert_eq!(t[11], Token::Command('M'));
        assert_eq!(t[14], Token::Command('l'));
        assert_eq!(t[16], Token::Number(-4.0));
        assert_eq!(t[18], Token::Number(0.01));
        let dots = tokenize("M1.5.5");
        assert_eq!(dots, vec![Token::Command('M'), Token::Number(1.5), Token::Number(0.5)]);
    }
}

