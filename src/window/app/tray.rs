//! 托盘图标：一直在。单击打开主窗口，右键看状态和常用操作；有待批准时图标带一个橙点。

use super::*;
use crate::view::span;

/// 点了气泡通知。
const NIN_BALLOONUSERCLICK: u32 = WM_USER + 5;

impl App {
    /// 放上托盘图标；资源管理器重启后再调一次补回来。
    pub(super) fn show_tray(&self) {
        drop(self.tray.take());
        let badge = !self.requests.borrow().is_empty();
        let icon = if badge { self.tray_icons.1 } else { self.tray_icons.0 };
        let tip = self.tray_tip();
        let tray = Tray::show(self.window, icon, &tip);
        self.badged.set(badge);
        self.tray_text.replace(tip);
        self.tray.replace(Some(Rc::new(tray)));
    }

    pub(super) fn tray(&self) -> Option<Rc<Tray>> {
        self.tray.borrow().clone()
    }

    fn tray_tip(&self) -> String {
        let state = self.state.borrow();
        let waiting = self.requests.borrow().len();
        let status = match state.phase {
            Phase::Ready if waiting > 0 => self.waiting_label(),
            Phase::Ready => match self.running_summary(&state).0 {
                Some(0) => t!("运行中 · 空闲").to_string(),
                Some(n) => t!("运行中 · {n} 个任务", n = n),
                None => t!("运行中").to_string(),
            },
            Phase::Connecting | Phase::Starting => t!("启动中").into(),
            Phase::Recovering => t!("正在恢复").into(),
            Phase::Updating => t!("正在更新").into(),
            Phase::Failed => t!("后端没有运行").into(),
            Phase::Stopping => t!("正在收尾").into(),
        };
        format!("{} · {status}", harness::i18n::app_name())
    }

    /// 状态变了就更新提示文字和图标。
    pub(super) fn refresh_tray(&self) {
        let Some(tray) = self.tray() else { return };
        let tip = self.tray_tip();
        if *self.tray_text.borrow() != tip {
            tray.tip(&tip);
            self.tray_text.replace(tip);
        }
        let badge = !self.requests.borrow().is_empty();
        if self.badged.replace(badge) != badge {
            tray.set_icon(if badge { self.tray_icons.1 } else { self.tray_icons.0 });
        }
    }

    pub(super) fn tray_event(&self, code: u32) {
        match code {
            WM_LBUTTONUP | NIN_BALLOONUSERCLICK => self.bring_up(),
            WM_RBUTTONUP | WM_CONTEXTMENU => self.tray_menu(),
            _ => {}
        }
    }

    fn tray_menu(&self) {
        if self.exiting.get() || self.asking.get() {
            return;
        }
        let Some(kit) = self.kit() else { return };
        let menu = self.tray_menu_content();
        popup::show(self.window, kit, self.theme.get(), Tag::TrayMenu, popup::Content::Menu(menu), Place::Cursor);
    }

    fn tray_menu_content(&self) -> popup::Menu {
        use popup::{Entry, Header, Item};
        let t = self.theme.get();
        let state = self.state.borrow().clone();
        let ready = state.phase == Phase::Ready;
        let mb = |bytes: u64| (bytes + 524_288) / 1_048_576;
        let (status, dot) = match state.phase {
            Phase::Ready => {
                let uptime = state.uptime_secs + state.received.map_or(0, |at| at.elapsed().as_secs());
                (t!("后端运行中 · 已运行 {span}", span = span(uptime)), t.good)
            }
            Phase::Connecting | Phase::Starting => (t!("后端正在启动").to_string(), t.brand),
            Phase::Recovering => (t!("后端正在恢复").to_string(), t.warn),
            Phase::Updating => (t!("正在更新 DSH").to_string(), t.brand),
            Phase::Failed => (t!("后端没有运行").to_string(), t.bad),
            Phase::Stopping => (t!("正在收尾").to_string(), t.faint),
        };
        let mut facts = Vec::new();
        let waiting = self.requests.borrow().len();
        if ready {
            let running = match self.running_summary(&state).0 {
                Some(0) => t!("空闲").to_string(),
                Some(n) => t!("{n} 个任务", n = n),
                None => t!("正在查询").to_string(),
            };
            facts.push((t!("正在运行").to_string(), running, false));
            if waiting > 0 {
                let first = self.requests.borrow().first().map(|r| r.session_id.clone()).unwrap_or_default();
                facts.push((t!("待批准").to_string(), t!("{waiting} 个 · {session}", waiting = waiting, session = short(&self.session_title(&first), 10)), true));
            }
            facts.push((t!("页面").to_string(), self.pages_note(), false));
            let memory = self.memory.get();
            let window = memory.pages + memory.shell;
            let total = state.node_memory + window;
            facts.push((t!("内存").to_string(), t!("{total} MB（后端 {backend} · 窗口 {window}）", total = mb(total), backend = mb(state.node_memory), window = mb(window)), false));
            facts.push((t!("地址").to_string(), format!("127.0.0.1:{}", state.port), false));
        }
        let mut items = vec![Item::Entry(Entry {
            id: 1,
            icon: Some(icon::WINDOW),
            label: t!("打开主窗口").into(),
            hint: t!("单击图标").into(),
            strong: true,
            ..Default::default()
        })];
        if waiting > 0 {
            items.push(Item::Entry(Entry {
                id: 2,
                icon: Some(icon::SHIELD_ALERT),
                label: t!("处理批准请求").into(),
                badge: waiting,
                tint: Some(t.warn_text),
                ..Default::default()
            }));
        }
        if ready {
            items.push(Item::Entry(Entry { id: 3, icon: Some(icon::PLUS), label: t!("新建标签页").into(), ..Default::default() }));
            items.push(Item::Entry(Entry { id: 4, icon: Some(icon::EXTERNAL), label: t!("在浏览器中打开").into(), ..Default::default() }));
        }
        items.push(Item::Line);
        items.push(Item::Entry(Entry { id: 6, icon: Some(icon::RESTART), label: t!("重启后端").into(), ..Default::default() }));
        items.push(Item::Entry(Entry { id: 9, icon: Some(icon::POWER), label: t!("退出").into(), ..Default::default() }));
        popup::Menu { header: Some(Header { status, dot, facts }), items, width: 312.0, row: 34.0 }
    }

    pub(super) fn tray_menu_chosen(&self, id: usize) {
        match id {
            1 => self.bring_up(),
            2 => {
                self.bring_up();
                self.activate(0);
                let first = self.requests.borrow().first().map(|r| r.event_id.clone());
                if let Some(event_id) = first {
                    self.ask_request(&event_id);
                }
            }
            3 => {
                self.bring_up();
                self.new_tab();
            }
            4 => self.perform(Action::OpenBrowser),
            6 => self.request(Confirm::Restart),
            9 => self.request(Confirm::Quit),
            _ => {}
        }
    }
}
