//! 快捷键。焦点在网页里时由网页组件转过来，在控制台时由窗口自己收到，两边用同一张表。

use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shortcut {
    NewTab,
    CloseTab,
    NextTab,
    PreviousTab,
    ReopenTab,
    /// 第几个标签：0 是控制台。
    Nth(usize),
    LastTab,
}

impl Shortcut {
    pub fn code(self) -> usize {
        match self {
            Shortcut::NewTab => 1,
            Shortcut::CloseTab => 2,
            Shortcut::NextTab => 3,
            Shortcut::PreviousTab => 4,
            Shortcut::ReopenTab => 5,
            Shortcut::LastTab => 6,
            Shortcut::Nth(n) => 100 + n,
        }
    }

    pub fn from_code(code: usize) -> Option<Shortcut> {
        Some(match code {
            1 => Shortcut::NewTab,
            2 => Shortcut::CloseTab,
            3 => Shortcut::NextTab,
            4 => Shortcut::PreviousTab,
            5 => Shortcut::ReopenTab,
            6 => Shortcut::LastTab,
            n if (100..109).contains(&n) => Shortcut::Nth(n - 100),
            _ => return None,
        })
    }
}

fn down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(key.0 as i32) < 0 }
}

/// 按下 `key` 时当前的组合键算不算我们的快捷键。DSH 网页版自己的快捷键都带 Alt 或 Shift+字母，不冲突。
pub fn shortcut(key: u32) -> Option<Shortcut> {
    let (ctrl, shift, alt) = (down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU));
    if !ctrl || alt {
        return None;
    }
    let key = VIRTUAL_KEY(key as u16);
    Some(match (key, shift) {
        (VK_T, false) => Shortcut::NewTab,
        (VK_T, true) => Shortcut::ReopenTab,
        (VK_W, false) | (VK_F4, false) => Shortcut::CloseTab,
        (VK_TAB, false) | (VK_NEXT, false) => Shortcut::NextTab,
        (VK_TAB, true) | (VK_PRIOR, false) => Shortcut::PreviousTab,
        (VK_9, false) => Shortcut::LastTab,
        (k, false) if (VK_1.0..=VK_8.0).contains(&k.0) => Shortcut::Nth((k.0 - VK_1.0) as usize),
        _ => return None,
    })
}
