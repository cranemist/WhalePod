//! WhalePod 安装程序：按用户安装，不需要管理员权限。
//! 直接运行是安装；复制成 `uninstall.exe` 或带 `--uninstall` 运行时是卸载。
//! 界面用系统自带的控件，四种语言，默认跟系统走。

#![windows_subsystem = "windows"]

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use windows::core::{w, HSTRING, PCWSTR, PWSTR, Interface};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontIndirectW, CreateSolidBrush, DeleteObject, GetStockObject, SetBkMode, UpdateWindow, FW_SEMIBOLD, HDC, HFONT, LOGFONTW,
    TRANSPARENT, WHITE_BRUSH,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::UI::Controls::{CheckDlgButton, IsDlgButtonChecked, BST_CHECKED};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, IShellLinkW, SHGetKnownFolderPath, ShellLink, FOS_PICKFOLDERS, FOLDERID_Desktop, FOLDERID_Programs,
    KNOWN_FOLDER_FLAG, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::*;

/// 安装包内容。打包脚本用环境变量指定；平时编译时是空文件，程序会提示安装包不完整。
const WINDOW_BYTES: &[u8] = include_bytes!(env!("WHALEPOD_WINDOW_EXE"));
const GUARD_BYTES: &[u8] = include_bytes!(env!("WHALEPOD_GUARD_EXE"));

const VERSION: &str = env!("CARGO_PKG_VERSION");
const APP: &str = "WhalePod";

// ---------- 界面文字 ----------

struct Texts {
    title: &'static str,
    heading: &'static str,
    subtitle: &'static str,
    language: &'static str,
    folder: &'static str,
    browse: &'static str,
    desktop: &'static str,
    menu: &'static str,
    launch: &'static str,
    install: &'static str,
    close: &'static str,
    working: &'static str,
    done: &'static str,
    failed: &'static str,
    running: &'static str,
    unwritable: &'static str,
    prereq: &'static str,
    un_title: &'static str,
    un_heading: &'static str,
    un_detail: &'static str,
    remove_data: &'static str,
    uninstall: &'static str,
    un_done: &'static str,
    un_running: &'static str,
    incomplete: &'static str,
}

const ZH: Texts = Texts {
    title: "鲸舱 安装程序",
    heading: "安装鲸舱",
    subtitle: "DeepSeek Harness 的 Windows 桌面外壳",
    language: "界面语言",
    folder: "安装位置",
    browse: "浏览…",
    desktop: "在桌面创建快捷方式",
    menu: "添加到开始菜单",
    launch: "安装完成后启动鲸舱",
    install: "安装",
    close: "取消",
    working: "正在安装…",
    done: "安装完成。可以在开始菜单里打开鲸舱。",
    failed: "安装没有完成：{e}",
    running: "鲸舱正在运行，请先退出再安装。",
    unwritable: "这个文件夹写不进去，请换一个位置。",
    prereq: "首次启动会自动检测 Node.js 和 DeepSeek Harness；缺了会显示安装页，点一下就能装好。",
    un_title: "卸载鲸舱",
    un_heading: "卸载鲸舱",
    un_detail: "会删除程序文件和快捷方式。对话记录和设置默认保留。",
    remove_data: "同时删除用户数据（对话记录、设置、日志）",
    uninstall: "卸载",
    un_done: "卸载完成。",
    un_running: "鲸舱正在运行，请先退出再卸载。",
    incomplete: "安装包不完整，请重新下载。",
};

const EN: Texts = Texts {
    title: "WhalePod Setup",
    heading: "Install WhalePod",
    subtitle: "Windows desktop shell for DeepSeek Harness",
    language: "Language",
    folder: "Install location",
    browse: "Browse…",
    desktop: "Create a desktop shortcut",
    menu: "Add to Start menu",
    launch: "Launch WhalePod after installation",
    install: "Install",
    close: "Cancel",
    working: "Installing…",
    done: "Installation complete. Open WhalePod from the Start menu.",
    failed: "Installation failed: {e}",
    running: "WhalePod is running. Please exit it before installing.",
    unwritable: "This folder is not writable. Choose another location.",
    prereq: "On first launch WhalePod checks for Node.js and DeepSeek Harness and offers to install them if missing.",
    un_title: "Uninstall WhalePod",
    un_heading: "Uninstall WhalePod",
    un_detail: "Program files and shortcuts will be removed. Conversations and settings are kept by default.",
    remove_data: "Also delete user data (conversations, settings, logs)",
    uninstall: "Uninstall",
    un_done: "Uninstallation complete.",
    un_running: "WhalePod is running. Please exit it before uninstalling.",
    incomplete: "The installer package is incomplete. Download it again.",
};

const JA: Texts = Texts {
    title: "WhalePod セットアップ",
    heading: "WhalePod をインストール",
    subtitle: "DeepSeek Harness の Windows デスクトップシェル",
    language: "表示言語",
    folder: "インストール先",
    browse: "参照…",
    desktop: "デスクトップにショートカットを作成",
    menu: "スタートメニューに追加",
    launch: "インストール後に WhalePod を起動",
    install: "インストール",
    close: "キャンセル",
    working: "インストールしています…",
    done: "インストールが完了しました。スタートメニューから WhalePod を開けます。",
    failed: "インストールできませんでした：{e}",
    running: "WhalePod が実行中です。終了してからインストールしてください。",
    unwritable: "このフォルダーには書き込めません。別の場所を選んでください。",
    prereq: "初回起動時に Node.js と DeepSeek Harness を確認し、なければインストール画面を表示します。",
    un_title: "WhalePod のアンインストール",
    un_heading: "WhalePod をアンインストール",
    un_detail: "プログラムとショートカットを削除します。会話履歴と設定は既定で残ります。",
    remove_data: "ユーザーデータも削除する（会話履歴、設定、ログ）",
    uninstall: "アンインストール",
    un_done: "アンインストールが完了しました。",
    un_running: "WhalePod が実行中です。終了してからアンインストールしてください。",
    incomplete: "インストーラーの内容が不完全です。もう一度ダウンロードしてください。",
};

const KO: Texts = Texts {
    title: "WhalePod 설치",
    heading: "WhalePod 설치",
    subtitle: "DeepSeek Harness용 Windows 데스크톱 셸",
    language: "표시 언어",
    folder: "설치 위치",
    browse: "찾아보기…",
    desktop: "바탕 화면에 바로 가기 만들기",
    menu: "시작 메뉴에 추가",
    launch: "설치 후 WhalePod 실행",
    install: "설치",
    close: "취소",
    working: "설치하는 중…",
    done: "설치가 완료되었습니다. 시작 메뉴에서 WhalePod를 열 수 있습니다.",
    failed: "설치하지 못했습니다: {e}",
    running: "WhalePod가 실행 중입니다. 종료한 뒤 설치하세요.",
    unwritable: "이 폴더에 쓸 수 없습니다. 다른 위치를 선택하세요.",
    prereq: "첫 실행 시 Node.js와 DeepSeek Harness를 확인하고, 없으면 설치 화면을 표시합니다.",
    un_title: "WhalePod 제거",
    un_heading: "WhalePod 제거",
    un_detail: "프로그램 파일과 바로 가기를 삭제합니다. 대화 기록과 설정은 기본적으로 유지됩니다.",
    remove_data: "사용자 데이터도 삭제(대화 기록, 설정, 로그)",
    uninstall: "제거",
    un_done: "제거가 완료되었습니다.",
    un_running: "WhalePod가 실행 중입니다. 종료한 뒤 제거하세요.",
    incomplete: "설치 패키지가 불완전합니다. 다시 다운로드하세요.",
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lang {
    Zh,
    En,
    Ja,
    Ko,
}

impl Lang {
    fn texts(self) -> &'static Texts {
        match self {
            Lang::Zh => &ZH,
            Lang::En => &EN,
            Lang::Ja => &JA,
            Lang::Ko => &KO,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Lang::Zh => "简体中文",
            Lang::En => "English",
            Lang::Ja => "日本語",
            Lang::Ko => "한국어",
        }
    }

    fn system() -> Lang {
        const CHINESE: u16 = 0x04;
        const JAPANESE: u16 = 0x11;
        const KOREAN: u16 = 0x12;
        match unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3ff {
            CHINESE => Lang::Zh,
            JAPANESE => Lang::Ja,
            KOREAN => Lang::Ko,
            _ => Lang::En,
        }
    }

    /// 认 “zh”“en”“ja”“ko”，测试时用 DSH_HARNESS_LANG 指定。
    fn parse(text: &str) -> Option<Lang> {
        match text.trim().to_ascii_lowercase().split(['-', '_']).next().unwrap_or_default() {
            "zh" => Some(Lang::Zh),
            "en" => Some(Lang::En),
            "ja" => Some(Lang::Ja),
            "ko" => Some(Lang::Ko),
            _ => None,
        }
    }
}

// ---------- 控件编号 ----------

const ID_LANG: usize = 1;
const ID_PATH: usize = 2;
const ID_BROWSE: usize = 3;
const ID_DESKTOP: usize = 4;
const ID_MENU: usize = 5;
const ID_LAUNCH: usize = 6;
const ID_PRIMARY: usize = 7;
const ID_CLOSE: usize = 8;
const ID_REMOVE_DATA: usize = 9;

#[derive(Clone, Copy)]
struct Controls {
    heading: HWND,
    subtitle: HWND,
    lang_label: HWND,
    lang_combo: HWND,
    folder: HWND,
    path: HWND,
    browse: HWND,
    desktop: HWND,
    menu: HWND,
    launch: HWND,
    prereq: HWND,
    status: HWND,
    primary: HWND,
    close: HWND,
    remove_data: HWND,
}

struct Ui {
    window: HWND,
    lang: Lang,
    uninstall: bool,
    dpi: u32,
    controls: Controls,
    body_font: HFONT,
    heading_font: HFONT,
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let uninstall = std::env::args().any(|arg| arg == "--uninstall")
        || std::env::current_exe()
            .ok()
            .and_then(|exe| exe.file_name().map(|name| name.to_string_lossy().eq_ignore_ascii_case("uninstall.exe")))
            .unwrap_or(false);
    let lang = std::env::var("DSH_HARNESS_LANG").ok().and_then(|text| Lang::parse(&text)).unwrap_or_else(Lang::system);
    if let Err(e) = run(lang, uninstall) {
        let text = format!("WhalePod: {e}");
        let _ = unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(APP), MB_OK | MB_ICONERROR) };
    }
}

fn run(lang: Lang, uninstall: bool) -> windows::core::Result<()> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let instance = HINSTANCE(instance.0);
        let class = w!("WhalePodSetup");
        let icon = LoadIconW(Some(instance), PCWSTR(1 as *const u16)).unwrap_or_default();
        let _ = RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hIcon: icon,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: CreateSolidBrush(windows::Win32::Foundation::COLORREF(0x00ff_ffff)),
            lpszClassName: class,
            ..Default::default()
        });
        let dpi = GetDpiForSystem().max(96);
        let px = |value: i32| value * dpi as i32 / 96;
        let (width, height) = if uninstall { (720, 400) } else { (720, 520) };
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let mut frame = windows::Win32::Foundation::RECT { left: 0, top: 0, right: px(width), bottom: px(height) };
        let _ = AdjustWindowRectEx(&mut frame, style, false, WINDOW_EX_STYLE(0));
        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            &HSTRING::from(lang.texts().title),
            style,
            (screen_w - (frame.right - frame.left)) / 2,
            (screen_h - (frame.bottom - frame.top)) / 2,
            frame.right - frame.left,
            frame.bottom - frame.top,
            None,
            None,
            Some(instance),
            None,
        )?;

        let font = message_font(dpi);
        let heading_font = heading_font(dpi);
        let controls = create_controls(window, dpi, uninstall, font, heading_font);
        UI.with(|slot| {
            *slot.borrow_mut() = Some(Ui { window, lang, uninstall, dpi, controls, body_font: font, heading_font });
        });
        update_texts();
        if !uninstall {
            let default = default_dir();
            set_text(controls.path, &default.to_string_lossy());
        }
        // 测试时窗口不抢焦点
        let testing = std::env::var_os("DSH_HARNESS_INSTANCE").is_some();
        let _ = ShowWindow(window, if testing { SW_SHOWNOACTIVATE } else { SW_SHOW });
        let _ = UpdateWindow(window);

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        UI.with(|slot| {
            if let Some(ui) = slot.borrow_mut().take() {
                let _ = DeleteObject(ui.body_font.into());
                let _ = DeleteObject(ui.heading_font.into());
            }
        });
        Ok(())
    }
}

fn create_controls(window: HWND, dpi: u32, uninstall: bool, font: HFONT, heading_font: HFONT) -> Controls {
    let px = |value: i32| value * dpi as i32 / 96;
    let make = |class: PCWSTR, text: &str, style: WINDOW_STYLE, id: usize, x: i32, y: i32, w: i32, h: i32| -> HWND {
        let control = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                &HSTRING::from(text),
                style,
                px(x),
                px(y),
                px(w),
                px(h),
                Some(window),
                Some(HMENU(id as *mut _)),
                None,
                None,
            )
            .unwrap_or_default()
        };
        unsafe {
            SendMessageW(control, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        }
        control
    };
    let heading = make(w!("STATIC"), "", WS_CHILD | WS_VISIBLE, 0, 40, 36, 640, 44);
    unsafe {
        SendMessageW(heading, WM_SETFONT, Some(WPARAM(heading_font.0 as usize)), Some(LPARAM(1)));
    }
    let subtitle = make(w!("STATIC"), "", WS_CHILD | WS_VISIBLE, 0, 40, 82, 640, 24);
    let lang_label = make(w!("STATIC"), "", WS_CHILD | WS_VISIBLE, 0, 40, 456, 70, 22);
    let lang_combo = make(w!("COMBOBOX"), "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(CBS_DROPDOWNLIST as u32), ID_LANG, 112, 452, 180, 200);
    for lang in [Lang::Zh, Lang::En, Lang::Ja, Lang::Ko] {
        let name = HSTRING::from(lang.name());
        unsafe {
            SendMessageW(lang_combo, CB_ADDSTRING, None, Some(LPARAM(name.as_ptr() as isize)));
        }
    }
    let folder = make(w!("STATIC"), "", WS_CHILD | WS_VISIBLE, 0, 40, 132, 300, 22);
    let path = make(
        w!("EDIT"),
        "",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
        ID_PATH,
        40,
        154,
        540,
        28,
    );
    let browse = make(w!("BUTTON"), "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32), ID_BROWSE, 590, 152, 90, 32);
    let desktop = make(w!("BUTTON"), "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32), ID_DESKTOP, 40, 200, 640, 24);
    let menu = make(w!("BUTTON"), "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32), ID_MENU, 40, 230, 640, 24);
    let launch = make(w!("BUTTON"), "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32), ID_LAUNCH, 40, 260, 640, 24);
    let prereq = make(w!("STATIC"), "", WS_CHILD | WS_VISIBLE, 0, 40, 300, 640, 44);
    let status = make(w!("STATIC"), "", WS_CHILD | WS_VISIBLE, 0, 40, 356, 640, 24);
    let primary = make(w!("BUTTON"), "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32), ID_PRIMARY, 450, 448, 140, 38);
    let close = make(w!("BUTTON"), "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32), ID_CLOSE, 600, 448, 90, 38);
    let remove_data = make(w!("BUTTON"), "", WS_CHILD | (if uninstall { WS_VISIBLE } else { WINDOW_STYLE(0) }) | WINDOW_STYLE(BS_AUTOCHECKBOX as u32), ID_REMOVE_DATA, 40, 180, 640, 24);

    unsafe {
        if uninstall {
            let _ = ShowWindow(desktop, SW_HIDE);
            let _ = ShowWindow(menu, SW_HIDE);
            let _ = ShowWindow(launch, SW_HIDE);
            let _ = ShowWindow(folder, SW_HIDE);
            let _ = ShowWindow(path, SW_HIDE);
            let _ = ShowWindow(browse, SW_HIDE);
            let _ = ShowWindow(prereq, SW_HIDE);
            // 卸载页少几行，把剩下的控件往上收
            let _ = MoveWindow(subtitle, px(40), px(82), px(640), px(24), true);
            let _ = MoveWindow(lang_label, px(40), px(338), px(70), px(22), true);
            let _ = MoveWindow(lang_combo, px(112), px(334), px(180), px(200), true);
            let _ = MoveWindow(remove_data, px(40), px(180), px(640), px(24), true);
            let _ = MoveWindow(status, px(40), px(250), px(640), px(24), true);
            let _ = MoveWindow(primary, px(450), px(330), px(140), px(38), true);
            let _ = MoveWindow(close, px(600), px(330), px(90), px(38), true);
        } else {
            let _ = ShowWindow(remove_data, SW_HIDE);
            let _ = CheckDlgButton(window, ID_DESKTOP as i32, BST_CHECKED);
            let _ = CheckDlgButton(window, ID_MENU as i32, BST_CHECKED);
            let _ = CheckDlgButton(window, ID_LAUNCH as i32, BST_CHECKED);        }
    }
    Controls { heading, subtitle, lang_label, lang_combo, folder, path, browse, desktop, menu, launch, prereq, status, primary, close, remove_data }
}

fn update_texts() {
    UI.with(|slot| {
        let slot = slot.borrow();
        let Some(ui) = slot.as_ref() else { return };
        let t = ui.lang.texts();
        let c = &ui.controls;
        set_text(c.heading, if ui.uninstall { t.un_heading } else { t.heading });
        set_text(c.subtitle, if ui.uninstall { t.un_detail } else { t.subtitle });
        set_text(c.lang_label, t.language);
        set_text(c.folder, t.folder);
        set_text(c.browse, t.browse);
        set_text(c.desktop, t.desktop);
        set_text(c.menu, t.menu);
        set_text(c.launch, t.launch);
        set_text(c.prereq, t.prereq);
        set_text(c.primary, if ui.uninstall { t.uninstall } else { t.install });
        set_text(c.close, t.close);
        set_text(c.remove_data, t.remove_data);
        set_text(ui.window, if ui.uninstall { t.un_title } else { t.title });
        unsafe {
            let index = match ui.lang {
                Lang::Zh => 0,
                Lang::En => 1,
                Lang::Ja => 2,
                Lang::Ko => 3,
            };
            SendMessageW(c.lang_combo, CB_SETCURSEL, Some(WPARAM(index)), None);
        }
        let _ = ui.dpi;
    });
}

fn set_text(window: HWND, text: &str) {
    let text = HSTRING::from(text);
    unsafe {
        let _ = SetWindowTextW(window, &text);
    }
}

fn message_logfont() -> LOGFONTW {
    unsafe {
        let mut metrics = NONCLIENTMETRICSW { cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32, ..Default::default() };
        let _ = SystemParametersInfoW(
            SPI_GETNONCLIENTMETRICS,
            metrics.cbSize,
            Some(&mut metrics as *mut _ as *mut std::ffi::c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        metrics.lfMessageFont
    }
}

fn message_font(dpi: u32) -> HFONT {
    let mut log = message_logfont();
    if log.lfHeight == 0 {
        log.lfHeight = -(15 * dpi as i32 / 96);
    }
    unsafe { CreateFontIndirectW(&log) }
}

fn heading_font(dpi: u32) -> HFONT {
    let mut log = message_logfont();
    log.lfHeight = -(30 * dpi as i32 / 96);
    log.lfWeight = FW_SEMIBOLD.0 as i32;
    unsafe { CreateFontIndirectW(&log) }
}

fn get_text(window: HWND) -> String {
    let mut buffer = [0u16; 1024];
    let length = unsafe { GetWindowTextW(window, &mut buffer) };
    String::from_utf16_lossy(&buffer[..length as usize])
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    window_proc_inner(window, message, wparam, lparam)
}

unsafe fn window_proc_inner(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_COMMAND => {
            let id = (wparam.0 & 0xffff) as usize;
            let notice = (wparam.0 >> 16) as u32;
            match (id, notice) {
                (ID_LANG, CBN_SELCHANGE) => {
                    let index = unsafe { SendMessageW(get_control(window, ID_LANG), CB_GETCURSEL, None, None) }.0;
                    let lang = [Lang::Zh, Lang::En, Lang::Ja, Lang::Ko].get(index as usize).copied().unwrap_or(Lang::En);
                    UI.with(|slot| {
                        if let Some(ui) = slot.borrow_mut().as_mut() {
                            ui.lang = lang;
                        }
                    });
                    update_texts();
                }
                (ID_BROWSE, BN_CLICKED) => {
                    if let Some(dir) = pick_folder(window) {
                        set_text(get_control(window, ID_PATH), &dir.to_string_lossy());
                    }
                }
                (ID_PRIMARY, BN_CLICKED) => start(window),
                (ID_CLOSE, BN_CLICKED) => unsafe {
                    let _ = DestroyWindow(window);
                },
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            unsafe {
                let _ = DestroyWindow(window);
            }
            LRESULT(0)
        }
        WM_CTLCOLORSTATIC => {
            let _ = SetBkMode(HDC(wparam.0 as *mut std::ffi::c_void), TRANSPARENT);
            LRESULT(GetStockObject(WHITE_BRUSH).0 as isize)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

fn get_control(window: HWND, id: usize) -> HWND {
    unsafe { GetDlgItem(Some(window), id as i32).unwrap_or_default() }
}

fn checked(window: HWND, id: usize) -> bool {
    unsafe { IsDlgButtonChecked(window, id as i32) == BST_CHECKED.0 }
}

fn start(window: HWND) {
    let (uninstall, lang) = UI.with(|slot| {
        let slot = slot.borrow();
        let ui = slot.as_ref().unwrap();
        (ui.uninstall, ui.lang)
    });
    let t = lang.texts();
    {
        if let Some(status) = UI.with(|slot| slot.borrow().as_ref().map(|ui| ui.controls.status)) {
            set_text(status, t.working);
            let _ = unsafe { UpdateWindow(status) };
        }
    }
    let result = if uninstall {
        let remove_data = checked(window, ID_REMOVE_DATA);
        uninstall_now(remove_data, t)
    } else {
        let dir = PathBuf::from(get_text(get_control(window, ID_PATH)).trim());
        let options = Options {
            desktop: checked(window, ID_DESKTOP),
            menu: checked(window, ID_MENU),
            launch: checked(window, ID_LAUNCH),
        };
        install_now(&dir, &options, t)
    };
    match result {
        Ok(()) => {
            let _ = unsafe { MessageBoxW(Some(window), &HSTRING::from(if uninstall { t.un_done } else { t.done }), &HSTRING::from(APP), MB_OK) };
            if uninstall {
                remove_self();
            }
            unsafe {
                let _ = DestroyWindow(window);
            }
        }
        Err(e) => {
            let text = if uninstall { format!("{e}") } else { t.failed.replace("{e}", &e) };
            let status = UI.with(|slot| slot.borrow().as_ref().map(|ui| ui.controls.status));
            if let Some(status) = status {
                set_text(status, &text);
            }
            let _ = unsafe { MessageBoxW(Some(window), &HSTRING::from(text), &HSTRING::from(APP), MB_OK | MB_ICONERROR) };
        }
    }
}

fn default_dir() -> PathBuf {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    local.join("Programs").join(APP)
}

fn pick_folder(owner: HWND) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let options = dialog.GetOptions().ok()?;
        dialog.SetOptions(options | FOS_PICKFOLDERS).ok()?;
        dialog.Show(Some(owner)).ok()?;
        let item = dialog.GetResult().ok()?;
        let name: PWSTR = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let text = name.to_string().ok();
        CoTaskMemFree(Some(name.0.cast()));
        text.map(PathBuf::from)
    }
}

// ---------- 安装 ----------

struct Options {
    desktop: bool,
    menu: bool,
    launch: bool,
}

fn install_now(dir: &Path, options: &Options, t: &Texts) -> Result<(), String> {
    if WINDOW_BYTES.is_empty() || GUARD_BYTES.is_empty() {
        return Err(t.incomplete.into());
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{e}"))?;
    let probe = dir.join("whalepod-write-test.tmp");
    std::fs::write(&probe, b"x").map_err(|_| t.unwritable.to_string())?;
    let _ = std::fs::remove_file(&probe);

    let exe = dir.join(format!("{APP}.exe"));
    if is_running(&exe) {
        return Err(t.running.into());
    }
    let core = dir.join("core");
    std::fs::create_dir_all(&core).map_err(|e| format!("{e}"))?;
    std::fs::write(&exe, WINDOW_BYTES).map_err(|e| format!("{e}"))?;
    std::fs::write(core.join("dsh-guard.exe"), GUARD_BYTES).map_err(|e| format!("{e}"))?;

    // 卸载程序就是安装程序自己的副本
    let uninstaller = dir.join("uninstall.exe");
    if std::env::current_exe().ok().is_some_and(|self_exe| !same_path(&self_exe, &uninstaller)) {
        if let Ok(self_exe) = std::env::current_exe() {
            let _ = std::fs::copy(self_exe, &uninstaller);
        }
    }

    if options.desktop {
        if let Some(folder) = known_folder(&FOLDERID_Desktop) {
            make_shortcut(&folder.join(format!("{APP}.lnk")), &exe, dir)?;
        }
    }
    if options.menu {
        if let Some(folder) = known_folder(&FOLDERID_Programs) {
            let _ = std::fs::create_dir_all(&folder);
            make_shortcut(&folder.join(format!("{APP}.lnk")), &exe, dir)?;
        }
    }
    write_uninstall_entry(dir, &uninstaller)?;
    if options.launch {
        let _ = std::process::Command::new(&exe).current_dir(dir).spawn();
    }
    Ok(())
}

fn uninstall_now(remove_data: bool, t: &Texts) -> Result<(), String> {
    let dir = std::env::current_exe()
        .map_err(|e| format!("{e}"))?
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "找不到安装目录".to_string())?;
    let exe = dir.join(format!("{APP}.exe"));
    if is_running(&exe) {
        return Err(t.un_running.into());
    }
    if let Some(folder) = known_folder(&FOLDERID_Desktop) {
        let _ = std::fs::remove_file(folder.join(format!("{APP}.lnk")));
    }
    if let Some(folder) = known_folder(&FOLDERID_Programs) {
        let _ = std::fs::remove_file(folder.join(format!("{APP}.lnk")));
    }
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\WhalePod"));
    }
    let _ = std::fs::remove_file(&exe);
    let _ = std::fs::remove_file(dir.join("core").join("dsh-guard.exe"));
    let _ = std::fs::remove_dir(dir.join("core"));
    if remove_data {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let _ = std::fs::remove_dir_all(PathBuf::from(local).join(APP));
        }
    }
    // 自己删自己放在提示框关掉之后，见 start()
    Ok(())
}

/// 关掉提示框之后再删自己：先把正在运行的 exe 改名，再让 cmd 等本进程退出后删掉文件和目录。
fn remove_self() {
    let Ok(self_exe) = std::env::current_exe() else { return };
    let Some(dir) = self_exe.parent().map(Path::to_path_buf) else { return };
    let doomed = dir.join("uninstall-deleting.exe");
    if std::fs::rename(&self_exe, &doomed).is_ok() {
        // raw_arg 原样传进去，普通的 arg 会把引号转义成 cmd 看不懂的样子。
        use std::os::windows::process::CommandExt;
        let command = format!("/c ping -n 3 127.0.0.1 >nul & del /f /q \"{}\" & rmdir \"{}\"", doomed.display(), dir.display());
        let _ = std::process::Command::new("cmd.exe").raw_arg(command).spawn();
    } else {
        use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_DELAY_UNTIL_REBOOT};
        let _ = unsafe { MoveFileExW(&HSTRING::from(self_exe.to_string_lossy().as_ref()), PCWSTR::null(), MOVEFILE_DELAY_UNTIL_REBOOT) };
    }
}

fn is_running(exe: &Path) -> bool {
    match std::fs::OpenOptions::new().write(true).open(exe) {
        Ok(_) => false,
        Err(e) => matches!(e.raw_os_error(), Some(5) | Some(32)),
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let name = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let text = name.to_string().ok();
        CoTaskMemFree(Some(name.0.cast()));
        text.map(PathBuf::from)
    }
}

fn make_shortcut(link: &Path, exe: &Path, dir: &Path) -> Result<(), String> {
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| format!("{e}"))?;
        shell.SetPath(&HSTRING::from(exe.to_string_lossy().as_ref())).map_err(|e| format!("{e}"))?;
        shell.SetWorkingDirectory(&HSTRING::from(dir.to_string_lossy().as_ref())).map_err(|e| format!("{e}"))?;
        shell.SetIconLocation(&HSTRING::from(exe.to_string_lossy().as_ref()), 0).map_err(|e| format!("{e}"))?;
        shell.SetDescription(&HSTRING::from("WhalePod")).map_err(|e| format!("{e}"))?;
        let file: IPersistFile = shell.cast().map_err(|e| format!("{e}"))?;
        file.Save(&HSTRING::from(link.to_string_lossy().as_ref()), true).map_err(|e| format!("{e}"))?;
    }
    Ok(())
}

fn write_uninstall_entry(dir: &Path, uninstaller: &Path) -> Result<(), String> {
    unsafe {
        let mut key = HKEY::default();
        let status = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\WhalePod"),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        );
        if status.0 != 0 {
            return Err(format!("注册表写入失败：{}", status.0));
        }
        set_reg(key, "DisplayName", APP)?;
        set_reg(key, "DisplayVersion", VERSION)?;
        set_reg(key, "Publisher", "Claude & John Lewis")?;
        set_reg(key, "DisplayIcon", &dir.join(format!("{APP}.exe")).to_string_lossy())?;
        set_reg(key, "InstallLocation", &dir.to_string_lossy())?;
        set_reg(key, "UninstallString", &format!("\"{}\"", uninstaller.to_string_lossy()))?;
        set_reg(key, "QuietUninstallString", &format!("\"{}\" --uninstall", uninstaller.to_string_lossy()))?;
        let _ = set_reg_dword(key, "NoModify", 1);
        let _ = set_reg_dword(key, "NoRepair", 1);
        let _ = windows::Win32::System::Registry::RegCloseKey(key);
    }
    Ok(())
}

unsafe fn set_reg(key: HKEY, name: &str, value: &str) -> Result<(), String> {
    let wide: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes: Vec<u8> = wide.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    let status = unsafe { RegSetValueExW(key, &HSTRING::from(name), None, REG_SZ, Some(&bytes)) };
    if status.0 != 0 {
        return Err(format!("注册表写入失败：{}", status.0));
    }
    Ok(())
}

unsafe fn set_reg_dword(key: HKEY, name: &str, value: u32) -> Result<(), String> {
    let bytes = value.to_le_bytes();
    let status = unsafe { RegSetValueExW(key, &HSTRING::from(name), None, REG_DWORD, Some(&bytes)) };
    if status.0 != 0 {
        return Err(format!("注册表写入失败：{}", status.0));
    }
    Ok(())
}
