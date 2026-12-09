//! 批准请求。控制台以“能回答”的身份接进 DSH 的批准通道，请求会同时发给所有前端，谁先答算谁的。
//! 开着 DSH 页面（APP 里或浏览器里）时不弹，交给页面处理；没有页面时才弹出来问你：
//! 窗口在前台就在窗口里问，否则在屏幕右下角提醒，不抢焦点。

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use super::tabs::Status;
use super::*;
use crate::bridge::Event;
use crate::view::{span, Row, RowKind};

/// 询问框的标记从 1 开始，0 留给退出、重启这些询问框。
static NEXT_TAG: AtomicU32 = AtomicU32::new(1);

const ALLOW: i32 = 1;
const REJECT: i32 = 2;
const OPEN: i32 = 3;

/// 托盘提醒上的按钮。
const ALERT_ALLOW: usize = 1;
const ALERT_REJECT: usize = 2;
const ALERT_OPEN: usize = 3;

/// 浏览器的进程名。连着后端端口的其他程序（比如 AI 启动的工具）不算开着页面。
const BROWSERS: &[&str] = &[
    "msedge.exe",
    "chrome.exe",
    "firefox.exe",
    "brave.exe",
    "opera.exe",
    "vivaldi.exe",
    "arc.exe",
    "chromium.exe",
    "msedgewebview2.exe",
    "iexplore.exe",
    "360se.exe",
    "360chrome.exe",
    "qqbrowser.exe",
    "sogouexplorer.exe",
    "2345explorer.exe",
    "liebao.exe",
    "maxthon.exe",
    "whale.exe",
    "yandex.exe",
    "thorium.exe",
    "floorp.exe",
    "librewolf.exe",
    "waterfox.exe",
    "zen.exe",
];

thread_local! {
    /// 点过“稍后”的请求。断线重连后后端会重新发来，记着就不会又弹一遍。
    static SNOOZED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

pub struct Request {
    pub event_id: String,
    pub session_id: String,
    /// 工具名；AI 提问时为空。
    pub tool: String,
    /// 为什么要批准（DSH 给的说明），或者 AI 的问题。
    pub text: String,
    /// 要批准的具体内容：命令、文件路径或网址；查不到为空。
    pub input: String,
    /// AI 对这次调用的说明；没有为空。
    pub purpose: String,
    question: bool,
    pub since: Instant,
    /// 收到时的钟点。
    pub at: String,
    /// 询问框靠它认出是哪个请求。
    pub tag: u32,
    /// 点过“稍后”，不再自动弹出。
    pub snoozed: bool,
    /// 回答已经送出，等后端确认。
    pub answering: bool,
}

impl Request {
    fn approval(a: bridge::Approval) -> Request {
        Request::new(a.event_id, a.session_id, a.tool, a.reason, a.input, a.purpose, false)
    }

    fn question(q: bridge::Question) -> Request {
        Request::new(q.event_id, q.session_id, String::new(), q.text, String::new(), String::new(), true)
    }

    fn new(event_id: String, session_id: String, tool: String, text: String, input: String, purpose: String, question: bool) -> Request {
        let snoozed = SNOOZED.with(|list| list.borrow().contains(&event_id));
        Request {
            event_id,
            session_id,
            tool,
            text,
            input,
            purpose,
            question,
            since: Instant::now(),
            at: clock(),
            tag: NEXT_TAG.fetch_add(1, Ordering::Relaxed),
            snoozed,
            answering: false,
        }
    }

    pub fn is_question(&self) -> bool {
        self.question
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Command,
    Files,
    Network,
    Other,
}

fn kind_of(tool: &str) -> Kind {
    let tool = tool.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| tool.contains(w));
    if has(&["shell", "bash", "pwsh", "command", "exec", "terminal", "cmd"]) {
        Kind::Command
    } else if has(&["write", "edit", "patch", "file", "delete", "remove", "move", "rename", "mkdir"]) {
        Kind::Files
    } else if has(&["fetch", "http", "web", "browser", "url", "download"]) {
        Kind::Network
    } else {
        Kind::Other
    }
}

fn headline(kind: Kind) -> &'static str {
    match kind {
        Kind::Command => t!("AI 请求执行命令"),
        Kind::Files => t!("AI 请求修改文件"),
        Kind::Network => t!("AI 请求访问网络"),
        Kind::Other => t!("AI 请求使用工具"),
    }
}

fn wants(kind: Kind) -> &'static str {
    match kind {
        Kind::Command => t!("想执行一条命令"),
        Kind::Files => t!("想修改文件"),
        Kind::Network => t!("想访问网络"),
        Kind::Other => t!("想使用一个工具"),
    }
}

fn describe(tool: &str, kind: Kind) -> String {
    let tool = if tool.trim().is_empty() { t!("未知工具") } else { tool.trim() };
    match kind {
        Kind::Command => t!("{tool}（运行终端命令）", tool = tool),
        Kind::Files => t!("{tool}（读写文件）", tool = tool),
        Kind::Network => t!("{tool}（访问网络）", tool = tool),
        Kind::Other => tool.to_string(),
    }
}

/// “刚刚”“3 分钟前”。
fn ago(since: Instant) -> String {
    match since.elapsed().as_secs() {
        s if s < 60 => t!("刚刚").into(),
        s if s < 3600 => t!("{minutes} 分钟前", minutes = s / 60),
        s => t!("{hours} 小时前", hours = s / 3600),
    }
}

/// 正在运行的会话下面那行小字：在哪个文件夹、最近一次动静。
fn session_meta(session: &Session) -> String {
    let mut parts = Vec::new();
    let folder = session.cwd.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or_default();
    if !folder.is_empty() {
        parts.push(t!("在 {folder}", folder = folder));
    }
    if session.updated > 0 {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default();
        let quiet = now.saturating_sub(session.updated) / 1000;
        parts.push(if quiet < 15 { t!("刚刚有动静").into() } else { t!("{span}前有动静", span = span(quiet)) });
    }
    parts.join(" · ")
}

impl App {
    pub(super) fn bridge_event(&self, event: Event) {
        match event {
            Event::Connected => {
                if !self.bridge_up.replace(true) {
                    harness::log!("控制台已接入批准通道");
                }
            }
            Event::Disconnected => {
                self.bridge_up.set(false);
                // 重连后后端会把还在等的请求重新发来
                let dropped: Vec<u32> = self.requests.borrow_mut().drain(..).map(|r| r.tag).collect();
                for tag in dropped {
                    dialog::dismiss(tag);
                }
                self.sessions.borrow_mut().clear();
                self.review();
            }
            Event::Approval(a) => self.add_request(Request::approval(a)),
            Event::Question(q) => self.add_request(Request::question(q)),
            Event::Cancelled(event_id) => self.remove_request(&event_id),
            Event::Sessions(list) => self.sessions_changed(list),
            Event::Answered { event_id, error } => match error {
                None => self.remove_request(&event_id),
                Some(problem) => {
                    // 别处先答了的话请求已经撤掉，不用提示
                    let pending = self.requests.borrow_mut().iter_mut().find(|r| r.event_id == event_id).map(|r| r.answering = false).is_some();
                    if pending {
                        self.say(&t!("回答没能送出：{problem}", problem = problem));
                        self.review();
                    }
                }
            },
        }
        self.refresh_tray();
        self.redraw_console();
        self.redraw_strip();
    }

    fn add_request(&self, request: Request) {
        if self.requests.borrow().iter().any(|r| r.event_id == request.event_id) {
            return;
        }
        self.note(&if request.question { t!("收到 AI 的提问").to_string() } else { t!("收到批准请求（{tool}）", tool = request.tool) });
        self.requests.borrow_mut().push(request);
        // 会话名要从会话列表里来，马上取一次
        self.bridge.send(bridge::Command::Refresh);
        self.flash();
        self.review();
    }

    fn remove_request(&self, event_id: &str) {
        let removed = {
            let mut list = self.requests.borrow_mut();
            list.iter().position(|r| r.event_id == event_id).map(|i| list.remove(i))
        };
        let Some(request) = removed else { return };
        if dialog::showing() == Some(request.tag) {
            dialog::dismiss(request.tag);
        }
        self.review();
    }

    fn sessions_changed(&self, list: Vec<Session>) {
        {
            let mut since = self.running_since.borrow_mut();
            since.retain(|id, _| list.iter().any(|s| s.running && s.id == *id));
            for session in list.iter().filter(|s| s.running) {
                since.entry(session.id.clone()).or_insert_with(Instant::now);
            }
        }
        let changed = *self.sessions.borrow() != list;
        if changed {
            self.sessions.replace(list);
            self.refresh_alert();
        }
    }

    pub(super) fn session_title(&self, id: &str) -> String {
        self.sessions.borrow().iter().find(|s| s.id == id).map(display_title).unwrap_or_else(|| t!("某个会话").into())
    }

    fn session_cwd(&self, id: &str) -> String {
        self.sessions.borrow().iter().find(|s| s.id == id).map(|s| s.cwd.clone()).unwrap_or_default()
    }

    // ---------- 要不要弹出来 ----------

    /// 排进消息队列再看，免得在弹窗里套弹窗。
    pub(super) fn review(&self) {
        if !self.review_queued.replace(true) {
            let _ = unsafe { PostMessageW(Some(self.window), WM_APP_REVIEW, WPARAM(0), LPARAM(0)) };
        }
    }

    pub(super) fn review_now(&self) {
        self.review_queued.set(false);
        if self.exiting.get() {
            return;
        }
        self.refresh_alert();
        if self.asking.get() || dialog::showing().is_some() {
            return;
        }
        let next = self.requests.borrow().iter().find(|r| !r.snoozed && !r.answering).map(|r| r.event_id.clone());
        let Some(next) = next.filter(|_| !self.someone_watching()) else {
            popup::close(Tag::Alert);
            return;
        };
        if self.shown() && self.foreground() {
            popup::close(Tag::Alert);
            self.ask_request(&next);
        } else {
            self.show_alert(&next);
        }
    }

    /// 有 DSH 页面开着：APP 里醒着的 DSH 标签（窗口没收起来时），或者浏览器里的页面。DeepSeek 网站不算。
    fn someone_watching(&self) -> bool {
        self.outside_pages.get()
            || (self.shown() && self.tabs.borrow().iter().any(|t| t.is_dsh() && t.page.is_some() && !t.asleep && t.status == Status::Shown))
    }

    /// 前台是主窗口，或者是挂在它上面的菜单、询问框。
    pub(super) fn foreground(&self) -> bool {
        let top = unsafe { GetForegroundWindow() };
        top == self.window || unsafe { GetWindow(top, GW_OWNER) }.is_ok_and(|owner| owner == self.window)
    }

    /// 窗口不在前台时让任务栏按钮闪烁，直到用户切过来。
    fn flash(&self) {
        if self.hidden.get() || self.foreground() {
            return;
        }
        let info = FLASHWINFO {
            cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
            hwnd: self.window,
            dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG,
            uCount: 0,
            dwTimeout: 0,
        };
        let _ = unsafe { FlashWindowEx(&info) };
    }

    /// 每两秒看一次浏览器里有没有开着 DSH 页面：页面和后端之间一直连着一条 WebSocket。
    pub(super) fn check_outside(&self) {
        let (port, ours) = {
            let state = self.state.borrow();
            if state.phase != Phase::Ready || state.port == 0 {
                self.outside_pages.set(false);
                return;
            }
            (state.port as u16, [std::process::id(), state.guard_pid as u32, state.node_pid as u32])
        };
        let web = self.environment.borrow().as_ref().map(web::processes).unwrap_or_default();
        let pages: Vec<u32> = proc::port_clients(port)
            .into_iter()
            .filter(|id| !ours.contains(id) && !web.contains(id))
            .filter(|id| proc::process_name(*id).is_some_and(|name| is_browser(&name)))
            .collect();
        let open = !pages.is_empty();
        if self.outside_pages.replace(open) != open {
            self.note(if open { t!("浏览器里开着 DSH 页面，批准请求交给页面处理") } else { t!("浏览器里的 DSH 页面关了") });
            self.review();
            self.redraw_console();
        }
        self.outside.replace(pages);
    }

    // ---------- 在窗口里问 ----------

    pub(super) fn ask_request(&self, event_id: &str) {
        if self.asking.get() || dialog::showing().is_some() {
            return;
        }
        let found = self.requests.borrow().iter().find(|r| r.event_id == event_id).map(|r| {
            (r.question, r.tag, r.tool.clone(), r.text.clone(), r.input.clone(), r.purpose.clone(), r.session_id.clone(), r.at.clone())
        });
        let Some((question, tag, tool, text, input, purpose, session_id, at)) = found else { return };
        if *self.alerted.borrow() == event_id {
            popup::close(Tag::Alert);
        }
        let others = self.requests.borrow().len().saturating_sub(1);
        let session = self.session_title(&session_id);
        let cwd = self.session_cwd(&session_id);
        let mut detail = t!("来自「{session}」 · {at}", session = short(&session, 24), at = at);
        if others > 0 {
            detail += &t!(" · 另有 {others} 个请求在排队", others = others);
        }
        let answer = if question {
            let choices = [Choice { id: 0, text: t!("稍后"), style: Style::Plain }, Choice { id: OPEN, text: t!("在 APP 内打开"), style: Style::Primary }];
            let spec = Spec {
                width: 460.0,
                tone: Tone::Info,
                icon: icon::QUESTION,
                headline: t!("AI 有问题要问你"),
                detail: &detail,
                block: &text,
                facts: &[],
                lines: &[],
                note: t!("回答要在 DSH 页面里填写：打开后进入这个会话就能看到问题。"),
                choices: &choices,
                bar: false,
                focus: 1,
                foot: "",
                tag,
            };
            self.ask(&spec)
        } else {
            let kind = kind_of(&tool);
            let tool_text = describe(&tool, kind);
            // 框里放要执行的命令（查不到才放 DSH 给的说明），说明挪到下面
            let (block, reason) = if input.is_empty() { (text.as_str(), "") } else { (input.as_str(), text.as_str()) };
            let mut facts: Vec<(&str, &str)> = Vec::new();
            if !purpose.is_empty() {
                facts.push((t!("用途"), purpose.as_str()));
            }
            if !reason.is_empty() {
                facts.push((t!("原因"), reason));
            }
            facts.push((t!("工具"), tool_text.as_str()));
            if !cwd.is_empty() {
                facts.push((t!("工作目录"), cwd.as_str()));
            }
            let note = if self.someone_watching() {
                ""
            } else {
                t!("现在没有打开的 DSH 页面，所以在控制台批准。只要打开了页面（APP 里或浏览器里），批准就回到页面里，这里不再弹。")
            };
            let choices = [
                Choice { id: OPEN, text: t!("在 APP 内查看"), style: Style::Plain },
                Choice { id: REJECT, text: t!("拒绝"), style: Style::Quiet },
                Choice { id: ALLOW, text: t!("允许一次"), style: Style::Primary },
            ];
            let spec = Spec {
                width: 500.0,
                tone: Tone::Warn,
                icon: icon::SHIELD_ALERT,
                headline: headline(kind),
                detail: &detail,
                block,
                facts: &facts,
                lines: &[],
                note,
                choices: &choices,
                bar: true,
                focus: 2,
                foot: "",
                tag,
            };
            self.ask(&spec)
        };
        match answer {
            Some(ALLOW) => self.answer(event_id, true),
            Some(REJECT) => self.answer(event_id, false),
            Some(OPEN) => {
                self.snooze(event_id);
                self.open_dsh();
            }
            // 稍后、Esc、关掉，或者请求在别处处理了
            _ => self.snooze(event_id),
        }
    }

    fn answer(&self, event_id: &str, allow: bool) {
        let found = self.requests.borrow_mut().iter_mut().find(|r| r.event_id == event_id).map(|r| r.answering = true).is_some();
        if !found {
            return;
        }
        self.bridge.send(bridge::Command::Answer { event_id: event_id.to_string(), allow });
        self.note(if allow { t!("在控制台允许了一次批准请求") } else { t!("在控制台拒绝了批准请求") });
        self.refresh_alert();
        self.redraw_console();
    }

    fn snooze(&self, event_id: &str) {
        if let Some(request) = self.requests.borrow_mut().iter_mut().find(|r| r.event_id == event_id) {
            request.snoozed = true;
        }
        SNOOZED.with(|list| {
            let mut list = list.borrow_mut();
            if !list.iter().any(|e| e == event_id) {
                list.push(event_id.to_string());
            }
            if list.len() > 64 {
                list.remove(0);
            }
        });
        self.refresh_alert();
        self.redraw_console();
    }

    /// 打开 DSH 页面：切到最近用过的 DSH 标签，没有就新开一个。
    fn open_dsh(&self) {
        self.bring_up();
        let recent = self.tabs.borrow().iter().filter(|t| t.is_dsh()).max_by_key(|t| t.used).map(|t| t.id);
        match recent {
            Some(id) => self.activate(id),
            None => {
                self.new_tab();
            }
        }
    }

    // ---------- 托盘上方的提醒 ----------

    fn show_alert(&self, event_id: &str) {
        let Some(content) = self.alert_content(event_id) else { return };
        self.alerted.replace(event_id.to_string());
        if popup::is_open(Tag::Alert) {
            popup::update(Tag::Alert, content);
        } else if let Some(kit) = self.kit() {
            popup::show(self.window, kit, self.theme.get(), Tag::Alert, content, Place::Corner);
        }
    }

    fn alert_content(&self, event_id: &str) -> Option<popup::Content> {
        let requests = self.requests.borrow();
        let request = requests.iter().find(|r| r.event_id == event_id)?;
        let session = short(&self.session_title(&request.session_id), 18);
        let mut meta = Vec::new();
        // 框里是命令时，下面写为什么要批准；查不到命令时框里就是说明，下面写工作目录
        if !request.input.is_empty() && !request.text.is_empty() {
            meta.push(short(&request.text, 60));
        } else {
            let cwd = self.session_cwd(&request.session_id);
            if !cwd.is_empty() {
                meta.push(t!("工作目录 {cwd}", cwd = cwd));
            }
        }
        if requests.len() > 1 {
            meta.push(t!("另有 {count} 个请求", count = requests.len() - 1));
        }
        let block = if request.input.is_empty() { &request.text } else { &request.input };
        let (heading, title, buttons) = if request.question {
            (
                t!("鲸舱 · AI 有问题要问你"),
                t!("「{session}」想问你一个问题", session = session),
                vec![(0, t!("稍后").to_string(), popup::Style::Plain), (ALERT_OPEN, t!("去回答").to_string(), popup::Style::Primary)],
            )
        } else {
            (
                t!("鲸舱 · 需要你批准"),
                t!("「{session}」{wants}", session = session, wants = wants(kind_of(&request.tool))),
                vec![
                    (ALERT_REJECT, t!("拒绝").to_string(), popup::Style::Quiet),
                    (ALERT_ALLOW, t!("允许一次").to_string(), popup::Style::Primary),
                    (ALERT_OPEN, t!("打开控制台").to_string(), popup::Style::Plain),
                ],
            )
        };
        Some(popup::Content::Alert(popup::Alert {
            heading: heading.into(),
            when: ago(request.since),
            title,
            block: short(block, 160),
            meta: meta.join(" · "),
            buttons,
        }))
    }

    /// 提醒里的请求处理掉了就换下一个，没有了就收起；还在就更新文字（“N 分钟前”）。
    pub(super) fn refresh_alert(&self) {
        if !popup::is_open(Tag::Alert) {
            return;
        }
        let current = self.alerted.borrow().clone();
        let still = self.requests.borrow().iter().any(|r| r.event_id == current && !r.snoozed && !r.answering);
        if still {
            if let Some(content) = self.alert_content(&current) {
                popup::update(Tag::Alert, content);
            }
        } else {
            popup::close(Tag::Alert);
            self.alerted.borrow_mut().clear();
            self.review();
        }
    }

    pub(super) fn alert_chosen(&self, id: usize) {
        let event_id = self.alerted.borrow().clone();
        let question = self.requests.borrow().iter().find(|r| r.event_id == event_id).is_some_and(|r| r.question);
        popup::close(Tag::Alert);
        self.alerted.borrow_mut().clear();
        match id {
            ALERT_ALLOW => self.answer(&event_id, true),
            ALERT_REJECT => self.answer(&event_id, false),
            ALERT_OPEN if question => {
                self.snooze(&event_id);
                self.open_dsh();
            }
            ALERT_OPEN => {
                // 回到控制台；没开着页面时询问框会接着弹出来
                self.bring_up();
                self.activate(0);
            }
            _ => self.snooze(&event_id),
        }
        self.review();
    }

    // ---------- 控制台上显示的内容 ----------

    /// 任务列表：先是等你处理的请求，再是正在运行的会话，最后是 AI 放在后台的程序。
    pub(super) fn rows(&self, state: &Snapshot) -> (Vec<Row>, Vec<Target>, usize) {
        const LIMIT: usize = 6;
        let mut rows = Vec::new();
        let mut targets = Vec::new();
        let requests = self.requests.borrow();
        let sessions = self.sessions.borrow();
        let tabs = self.tabs.borrow();
        for request in requests.iter() {
            let title = sessions.iter().find(|s| s.id == request.session_id).map(display_title).unwrap_or_else(|| t!("某个会话").into());
            let waited = span(request.since.elapsed().as_secs());
            let (kind, chip, action, meta) = if request.question {
                (RowKind::Question, t!("等你回答"), t!("去回答"), t!("问你：{question} · 已等 {waited}", question = short(&request.text, 36), waited = waited))
            } else {
                let what = headline(kind_of(&request.tool)).trim_start_matches("AI ");
                let meta = if request.input.is_empty() {
                    t!("{what} · 已等 {waited}", what = what, waited = waited)
                } else {
                    // 多行命令压成一行
                    let input = request.input.split_whitespace().collect::<Vec<_>>().join(" ");
                    t!("{what}：{input} · 已等 {waited}", what = what, input = short(&input, 40), waited = waited)
                };
                (RowKind::Approval, t!("等待批准"), t!("去批准"), meta)
            };
            let action = if request.answering { "" } else { action };
            rows.push(Row { kind, title, meta, chip: chip.into(), action: action.into() });
            targets.push(Target::Answer(request.event_id.clone()));
        }
        for session in sessions.iter().filter(|s| s.running && !s.child) {
            if requests.iter().any(|r| r.session_id == session.id) {
                continue;
            }
            let title = display_title(session);
            let tab = tabs.iter().find(|t| t.is_dsh() && t.title == title).map(|t| t.id);
            let (action, target) = match tab {
                Some(id) => (t!("切过去"), Target::Tab(id)),
                None => (t!("打开"), Target::Open),
            };
            rows.push(Row { kind: RowKind::Running, title, meta: session_meta(session), chip: t!("运行中").into(), action: action.into() });
            targets.push(target);
        }
        for name in &state.tasks {
            rows.push(Row {
                kind: RowKind::Program,
                title: name.clone(),
                meta: t!("AI 启动的程序，正在执行命令").into(),
                chip: t!("执行命令").into(),
                action: String::new(),
            });
            targets.push(Target::Open);
        }
        let more = rows.len().saturating_sub(LIMIT);
        rows.truncate(LIMIT);
        targets.truncate(LIMIT);
        (rows, targets, more)
    }

    /// 正在运行的任务数和下面那行小字。连着批准通道时以它为准，否则用守护查到的数。
    pub(super) fn running_summary(&self, state: &Snapshot) -> (Option<usize>, String) {
        let count = if self.bridge_up.get() {
            Some(self.sessions.borrow().iter().filter(|s| s.running && !s.child).count())
        } else {
            state.running.map(|n| n as usize)
        };
        let waiting = self.requests.borrow().len();
        let note = match count {
            None => t!("正在连接后端…").to_string(),
            Some(0) if state.tasks.is_empty() => t!("AI 空闲").to_string(),
            Some(0) => t!("AI 空闲，{count} 个后台程序在跑", count = state.tasks.len()),
            Some(_) if waiting > 0 => t!("其中 {waiting} 个在等你处理", waiting = waiting),
            Some(_) => t!("关掉页面也不会中断").to_string(),
        };
        (count, note)
    }

    /// “2 个待批准”“1 个问题待回答”，两种都有时“3 个待处理”。
    pub(super) fn waiting_label(&self) -> String {
        let requests = self.requests.borrow();
        let questions = requests.iter().filter(|r| r.question).count();
        match (requests.len(), questions) {
            (n, 0) => t!("{n} 个待批准", n = n),
            (n, q) if q == n => t!("{n} 个问题待回答", n = n),
            (n, _) => t!("{n} 个待处理", n = n),
        }
    }

    pub(super) fn approvals_summary(&self) -> (usize, String) {
        let requests = self.requests.borrow();
        let note = match requests.iter().map(|r| r.since).min() {
            None if self.outside_pages.get() => t!("浏览器里开着页面，请求交给页面").to_string(),
            None => t!("没有等你处理的请求").to_string(),
            Some(first) => t!("最早的已等 {span}", span = span(first.elapsed().as_secs())),
        };
        (requests.len(), note)
    }
}

fn is_browser(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    BROWSERS.contains(&name.as_str()) || name.contains("browser")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_are_described_in_plain_words() {
        assert!(kind_of("shell") == Kind::Command);
        assert!(kind_of("pwsh") == Kind::Command);
        assert!(kind_of("run_command") == Kind::Command);
        assert!(kind_of("apply_patch") == Kind::Files);
        assert!(kind_of("web_fetch") == Kind::Network);
        assert!(kind_of("mcp__notes__search") == Kind::Other);
        assert_eq!(describe("shell", Kind::Command), "shell（运行终端命令）");
        assert_eq!(describe(" ", Kind::Other), "未知工具");
    }

    #[test]
    fn knows_browsers() {
        assert!(is_browser("chrome.exe"));
        assert!(is_browser("MSEDGE.EXE"));
        assert!(is_browser("SogouExplorer.exe"));
        assert!(is_browser("UCBrowser.exe"));
        assert!(!is_browser("node.exe"));
        assert!(!is_browser("python.exe"));
    }
}
