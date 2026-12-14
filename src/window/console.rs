//! 控制台页面：后端状态、正在运行的任务、内存和日志；启动中、安装中和出错时换成对应的页面。
//! 网页标签还没盖住画面时（正在打开、打不开）显示的内容也在这里。

use harness::util::format_clock;

use crate::link::Phase;
use crate::paint::{area, fade, inset, Align, Area, Font};
use crate::view::{icon, megabytes, span, AccountState, Action, Cover, Look, Row, RowKind, Site, View};

const MAX_WIDTH: f32 = 1160.0;
const LOG_LINE: f32 = 22.0;

impl View<'_> {
    pub fn console(&mut self, a: Area) {
        let s = self.scene;
        self.canvas.fill(a, s.theme.page);
        // 底部留一条状态栏放语言按钮，不挡控制台内容
        let bar = area(a.left, (a.bottom - 34.0).max(a.top), a.right, a.bottom);
        let body = area(a.left, a.top, a.right, bar.top);
        match s.state.phase {
            Phase::Ready => self.dashboard(body),
            Phase::Failed if s.setup.missing => self.setup_page(body),
            Phase::Failed => self.failure(body),
            Phase::Updating => self.installing(body),
            _ => self.starting(body),
        }
        self.language_bar(bar);
    }

    /// 控制台底栏右侧的地球按钮：任何页面都能点，直接弹出四种语言。
    fn language_bar(&mut self, bar: Area) {
        let (c, t) = (self.canvas, self.scene.theme);
        if bar.bottom <= bar.top {
            return;
        }
        c.line(bar.left, bar.top, bar.right, bar.top, t.line, 1.0);
        let size = 28.0;
        let spot = area(bar.right - size - 12.0, bar.top + 3.0, bar.right - 12.0, bar.top + 3.0 + size);
        let (hover, pressed) = self.state_of(Action::Language);
        c.round(spot, 8.0, t.card);
        if let Some(layer) = t.overlay(hover, pressed) {
            c.round(spot, 8.0, layer);
        }
        c.icon(icon::GLOBE, inset(spot, 7.0, 7.0), t.text, 1.6);
        self.add(Action::Language, spot);
    }

    /// 网页标签里，网页没盖住时显示的内容。
    pub fn cover(&mut self, a: Area) {
        let (c, s, t) = (self.canvas, self.scene, self.scene.theme);
        c.fill(a, t.page);
        match &s.cover {
            Cover::Web => {}
            Cover::Opening(name) => {
                let (x, y) = ((a.left + a.right) / 2.0, (a.top + a.bottom) / 2.0 - 20.0);
                c.spinner(x, y, 11.0, s.clock * 1.1, t.line, t.brand, 2.4);
                self.moving.push(area(x - 16.0, y - 16.0, x + 16.0, y + 16.0));
                let text = t!("正在打开 {name}…", name = name);
                c.text(&text, area(a.left, y + 22.0, a.right, y + 44.0), Font::Body, t.dim, Align::Center);
            }
            Cover::Failed(id, reason, false) => {
                let message = t!("{reason}\n\n后端在正常运行，可以先用系统浏览器打开。", reason = reason);
                let items = [(Action::RetryTab(*id), t!("重试")), (Action::OpenBrowser, t!("用系统浏览器打开")), (Action::OpenLogs, t!("打开日志文件"))];
                self.problem(a, t!("页面没能打开"), &message, true, &items);
            }
            Cover::Failed(id, reason, true) => {
                let message = t!("{reason}\n\n检查网络后可以重试，也可以先用系统浏览器打开。这和 DSH 后端无关，AI 的任务不受影响。", reason = reason);
                let items = [(Action::RetryTab(*id), t!("重试")), (Action::TabInBrowser(*id), t!("用系统浏览器打开"))];
                self.problem(a, t!("网页没能打开"), &message, true, &items);
            }
            Cover::Paused(reason) => {
                self.problem(a, t!("后端暂时不可用"), reason, true, &[(Action::ToConsole, t!("回到控制台"))]);
            }
        }
    }

    // ---------- 正常运行时的控制台 ----------

    fn dashboard(&mut self, a: Area) {
        let (c, s) = (self.canvas, self.scene);
        let outer = (a.right - a.left).min(MAX_WIDTH);
        let left = a.left + (a.right - a.left - outer) / 2.0 + 32.0;
        let right = left + outer - 64.0;
        let origin = a.top - s.scroll;
        let mut y = origin + 28.0;
        self.clip = Some(a);
        c.clipped(a, || {
            y = self.header(left, right, y) + 20.0;
            y = self.tiles(left, right, y) + 20.0;
            y = self.workspace_row(left, right, y) + 12.0;
            y = self.account_card(left, right, y) + 20.0;
            y = self.middle(left, right, y) + 20.0;
            // 日志卡片填满剩下的高度，至少 5 行；内容超出窗口时整页滚动
            let footer = self.footer_height(right - left);
            let fixed = 56.0 + 20.0 + footer + 24.0;
            let room = a.bottom - (y + s.scroll) - fixed;
            let lines = ((room / LOG_LINE).floor().max(5.0)) as usize;
            y = self.log_card(left, right, y, lines) + 20.0;
            self.footer(left, right, y, footer);
            y += footer + 24.0;
        });
        self.clip = None;
        self.height = y - origin;
    }

    fn header(&mut self, left: f32, right: f32, y: f32) -> f32 {
        let (c, s, t) = (self.canvas, self.scene, self.scene.theme);
        let uptime = span(s.state.uptime_secs + s.since_update_ms() / 1000);
        let lead = t!("后端已运行 {uptime} · ", uptime = uptime);
        let address = format!("http://127.0.0.1:{}", s.state.port);
        let lead_width = c.kit.width(&lead, Font::Body);
        let text_width = (lead_width + c.kit.width(&address, Font::Body)).max(c.kit.width(t!("控制台"), Font::Title));

        let open = t!("在 APP 内打开");
        let main_width = 12.0 + 16.0 + 8.0 + c.kit.width(open, Font::Strong) + 14.0;
        let split = main_width + 1.0 + 34.0;
        let browser = t!("浏览器打开");
        let browser_width = self.button_width(browser, true, Font::Body, 12.0);
        let buttons = split + 8.0 + browser_width + 8.0 + 36.0;
        let wrap = left + text_width + 16.0 + buttons > right;

        c.text(t!("控制台"), area(left, y, right, y + 29.0), Font::Title, t.text, Align::Left);
        let line = y + 33.0;
        c.text(&lead, area(left, line, left + lead_width + 1.0, line + 20.0), Font::Body, t.dim, Align::Left);
        self.link(Action::OpenBrowser, left + lead_width, line, line + 20.0, &address, Font::Body);

        let top = if wrap { y + 53.0 + 16.0 } else { y + 53.0 - 36.0 };
        let mut x = if wrap { left } else { right - buttons };
        // 主按钮分成两半：左边直接打开，右边的小箭头展开更多打开方式
        let whole = area(x, top, x + split, top + 36.0);
        c.round(whole, 8.0, t.button);
        for (action, part) in [(Action::OpenInApp, area(x, top, x + main_width, top + 36.0)), (Action::OpenMenu, area(x + main_width + 1.0, top, whole.right, top + 36.0))] {
            let (hover, pressed) = self.state_of(action);
            if hover || pressed {
                c.round(part, 8.0, fade(t.button_text, if pressed { 0.2 } else { 0.12 }));
            }
            self.add(action, part);
        }
        c.fill(area(x + main_width, top + 9.0, x + main_width + 1.0, top + 27.0), fade(t.button_text, 0.28));
        c.icon(icon::PLUS, area(x + 12.0, top + 10.0, x + 28.0, top + 26.0), t.button_text, 1.6);
        c.text(open, area(x + 36.0, top, x + main_width, top + 35.0), Font::Strong, t.button_text, Align::Left);
        let arrow = x + main_width + 1.0 + 9.0;
        c.icon(icon::CHEVRON, area(arrow, top + 10.0, arrow + 16.0, top + 26.0), t.button_text, 1.6);
        x += split + 8.0;
        self.button(Action::OpenBrowser, area(x, top, x + browser_width, top + 36.0), browser, Some(icon::EXTERNAL), Look::Outline, Font::Body);
        x += browser_width + 8.0;
        self.button(Action::MoreMenu, area(x, top, x + 36.0, top + 36.0), "", Some(icon::MORE), Look::Outline, Font::Body);
        if wrap {
            top + 36.0
        } else {
            y + 53.0
        }
    }

    fn tiles(&mut self, left: f32, right: f32, y: f32) -> f32 {
        let width = right - left;
        let columns = if width >= 4.0 * 200.0 + 36.0 {
            4
        } else if width >= 2.0 * 200.0 + 12.0 {
            2
        } else {
            1
        };
        let each = (width - 12.0 * (columns - 1) as f32) / columns as f32;
        let height = 100.0;
        for index in 0..4 {
            let (column, row) = (index % columns, index / columns);
            let x = left + column as f32 * (each + 12.0);
            let top = y + row as f32 * (height + 12.0);
            self.tile(index, area(x, top, x + each, top + height));
        }
        let rows = 4_usize.div_ceil(columns);
        y + rows as f32 * height + (rows - 1) as f32 * 12.0
    }

    /// AI 干活的地方。放在四块状态卡下面，一眼能看到，也方便换。
    fn workspace_row(&mut self, left: f32, right: f32, y: f32) -> f32 {
        let (c, s, t) = (self.canvas, self.scene, self.scene.theme);
        let path = s.state.workspace.as_str();
        let label = t!("工作区");
        let label_width = c.kit.width(label, Font::Small) + 10.0;
        let change = t!("更改…");
        let change_width = c.kit.width(change, Font::Small) + 8.0;
        c.icon(icon::FOLDER, area(left, y + 3.0, left + 14.0, y + 17.0), t.dim, 1.5);
        c.text(label, area(left + 20.0, y, left + 20.0 + label_width, y + 20.0), Font::Small, t.dim, Align::Left);
        let start = left + 20.0 + label_width;
        c.text(path, area(start, y, right - change_width - 8.0, y + 20.0), Font::Small, t.text, Align::Left);
        self.link(Action::ChangeWorkspace, right - change_width, y, y + 20.0, change, Font::Small);
        y + 20.0
    }

    fn tile(&mut self, index: usize, a: Area) {
        let (c, s, t) = (self.canvas, self.scene, self.scene.theme);
        let state = s.state;
        let warn = index == 2 && s.approvals > 0;
        c.round(a, 10.0, if warn { t.warn_bg } else { t.card });
        let label_ink = if warn { t.warn_text } else { t.dim };
        let (x, right) = (a.left + 16.0, a.right - 16.0);
        let (path, label) = [(icon::BACKEND, t!("后端")), (icon::PULSE, t!("正在运行")), (icon::SHIELD, t!("待批准")), (icon::TAG, t!("DSH 版本"))][index];
        c.icon(path, area(x, a.top + 16.0, x + 14.0, a.top + 30.0), label_ink, 1.6);
        c.text(label, area(x + 20.0, a.top + 14.0, right, a.top + 32.0), Font::Small, label_ink, Align::Left);
        let value = area(x, a.top + 36.0, right, a.top + 64.0);
        let note = area(x, a.top + 68.0, right, a.top + 86.0);
        // 大数字后面跟一个小单位
        let number = |text: &str, unit: &str, ink| {
            let width = c.kit.width(text, Font::Number);
            c.text(text, area(value.left, value.top, value.left + width + 2.0, value.bottom), Font::Number, ink, Align::Left);
            let unit_ink = if warn { t.warn_text } else { t.dim };
            c.text(unit, area(value.left + width + 5.0, value.top + 2.0, value.right, value.bottom), Font::Body, unit_ink, Align::Left);
        };
        match index {
            0 => {
                c.dot(x + 4.5, (value.top + value.bottom) / 2.0, 4.5, t.good);
                c.text(t!("运行中"), area(x + 17.0, value.top, right, value.bottom), Font::Number, t.text, Align::Left);
                let text = t!("PID {node_pid} · 端口 {port}", node_pid = state.node_pid, port = state.port);
                c.text(&text, note, Font::Small, t.dim, Align::Left);
            }
            1 => {
                match s.running {
                    Some(n) => number(&n.to_string(), t!("个任务"), t.text),
                    None => number("–", "", t.text),
                }
                c.text(&s.running_note, note, Font::Small, t.dim, Align::Left);
            }
            2 => {
                number(&s.approvals.to_string(), t!("个请求"), if warn { t.warn_text } else { t.text });
                c.text(&s.approvals_note, note, Font::Small, t.dim, Align::Left);
            }
            _ => {
                let version = if state.dsh_version.is_empty() { "–" } else { state.dsh_version.as_str() };
                c.text(version, value, Font::Number, t.text, Align::Left);
                if !state.update_error.is_empty() {
                    let text = t!("更新没有成功：{update_error}", update_error = state.update_error);
                    c.text(&text, note, Font::Small, t.warn_text, Align::Left);
                } else if !state.update.is_empty() {
                    let text = t!("有新版 {update} · ", update = state.update);
                    let width = c.kit.width(&text, Font::Small);
                    c.text(&text, area(note.left, note.top, note.left + width + 1.0, note.bottom), Font::Small, t.dim, Align::Left);
                    self.link(Action::Update, note.left + width, note.top, note.bottom, t!("更新"), Font::Small);
                } else {
                    let text = if state.node_version.is_empty() { String::new() } else { format!("Node {}", state.node_version) };
                    c.text(&text, note, Font::Small, t.dim, Align::Left);
                }
            }
        }
    }

    /// DeepSeek 账户：余额、今天和本月的消耗，以及在 APP 里打开 DeepSeek 网页的入口。
    fn account_card(&mut self, left: f32, right: f32, y: f32) -> f32 {
        let (c, s, t) = (self.canvas, self.scene, self.scene.theme);
        let look = &s.account;
        let (inner, end) = (left + 16.0, right - 16.0);

        // 标题行：左边标题和账号名，右边按钮、刷新和更新时间
        let (head_top, head_bottom) = (y + 12.0, y + 40.0);
        c.icon(icon::WALLET, area(inner, y + 18.0, inner + 16.0, y + 34.0), t.text, 1.6);
        let title = t!("DeepSeek 账户");
        let title_right = inner + 24.0 + c.kit.width(title, Font::Section);
        c.text(title, area(inner + 24.0, head_top, title_right + 2.0, head_bottom), Font::Section, t.text, Align::Left);
        let mut x = end;
        let buttons: &[(Action, &str, Option<&'static str>)] = match look.state {
            AccountState::Unknown => &[],
            AccountState::SignedOut => &[(Action::Open(Site::Platform), t!("打开开放平台"), Some(icon::CODE))],
            _ => &[(Action::Open(Site::Usage), t!("用量详情"), Some(icon::CHART)), (Action::Open(Site::TopUp), t!("充值"), None)],
        };
        for &(action, label, path) in buttons {
            let width = self.button_width(label, path.is_some(), Font::Small, 11.0);
            self.button(action, area(x - width, head_top, x, head_bottom), label, path, Look::Outline, Font::Small);
            x -= width + 8.0;
        }
        // 刷新按钮；正在查时换成转圈（还没有结果时下面已经在转了）
        let spot = area(x - 28.0, head_top, x, head_bottom);
        if look.state != AccountState::Unknown {
            if look.checking {
                let (cx, cy) = ((spot.left + spot.right) / 2.0, (spot.top + spot.bottom) / 2.0);
                c.spinner(cx, cy, 6.0, s.clock * 1.1, t.line, t.brand, 1.8);
                self.moving.push(inset(spot, -1.0, -1.0));
            } else {
                self.button(Action::RefreshAccount, spot, "", Some(icon::RESTART), Look::Ghost, Font::Small);
            }
        }
        x = spot.left - 6.0;
        let mut name_right = x - 12.0;
        if !look.updated.is_empty() && !look.checking {
            // 最近一次没查到时，数字还是上次的：标出来，用提醒色
            let (text, ink) = if look.stale { (t!("{updated} 更新 · 刚才没查到", updated = look.updated), t.warn) } else { (t!("{updated} 更新", updated = look.updated), t.dim) };
            let width = c.kit.width(&text, Font::Small);
            if x - width > title_right + 24.0 {
                c.text(&text, area(x - width - 1.0, head_top, x, head_bottom), Font::Small, ink, Align::Right);
                name_right = x - width - 16.0;
            }
        }
        if !look.name.is_empty() && name_right > title_right + 48.0 {
            let name = format!("· {}", look.name);
            c.text(&name, area(title_right + 8.0, head_top, name_right, head_bottom), Font::Body, t.dim, Align::Left);
        }

        let mut top = y + 52.0;
        if look.state == AccountState::Ready {
            let gap = 16.0;
            let each = (end - inner - 2.0 * gap) / 3.0;
            let columns = [
                (t!("余额"), &look.balance, &look.balance_note),
                (t!("今天消耗"), &look.today, &look.today_note),
                (t!("本月消耗"), &look.month, &look.month_note),
            ];
            for (index, (label, value, note)) in columns.into_iter().enumerate() {
                let x = inner + index as f32 * (each + gap);
                c.text(label, area(x, top, x + each, top + 18.0), Font::Small, t.dim, Align::Left);
                c.text(value, area(x, top + 20.0, x + each, top + 48.0), Font::Number, t.text, Align::Left);
                c.text(note, area(x, top + 50.0, x + each, top + 68.0), Font::Small, t.dim, Align::Left);
            }
            top += 68.0 + 14.0;
        } else if look.state == AccountState::Unknown {
            c.spinner(inner + 7.0, top + 11.0, 5.5, s.clock * 1.1, t.line, t.brand, 1.8);
            self.moving.push(area(inner - 2.0, top, inner + 16.0, top + 22.0));
            c.text(t!("正在查询余额…"), area(inner + 22.0, top, end, top + 22.0), Font::Body, t.dim, Align::Left);
            top += 22.0 + 14.0;
        } else {
            let text = match look.state {
                AccountState::SignedOut => {
                    t!("DSH 里还没有登录 DeepSeek 账号。登录后这里会显示 API 余额和每天的消耗。要用创建 API key 的那个账号登录，余额才对得上。")
                        .to_string()
                }
                AccountState::Missing => t!("这个版本的 DSH 没有账号功能，这里查不到余额。可以点右上角的“用量详情”，在开放平台查看。").to_string(),
                _ => t!("暂时查不到余额：{reason}。过几分钟会自动再查，也可以点右上角的刷新。", reason = look.problem.trim_end_matches(['。', '.'])),
            };
            let button = if look.state == AccountState::SignedOut { t!("去登录") } else { "" };
            let button_width = if button.is_empty() { 0.0 } else { c.kit.width(button, Font::Strong) + 32.0 };
            let text_width = end - inner - if button.is_empty() { 0.0 } else { button_width + 24.0 };
            let text_height = c.kit.height(&text, Font::Body, text_width);
            let height = text_height.max(if button.is_empty() { 0.0 } else { 34.0 });
            c.paragraph(&text, area(inner, top + (height - text_height) / 2.0, inner + text_width, top + (height + text_height) / 2.0 + 2.0), Font::Body, t.dim);
            if !button.is_empty() {
                let spot = area(end - button_width, top + (height - 34.0) / 2.0, end, top + (height + 34.0) / 2.0);
                self.button(Action::SignIn, spot, button, None, Look::Primary, Font::Strong);
            }
            top += height + 14.0;
        }

        // 底部：在 APP 里打开 DeepSeek 的网页
        c.fill(area(left, top, right, top + 1.0), t.line);
        let (row_top, row_bottom) = (top + 9.0, top + 31.0);
        let lead = t!("在 APP 里打开：");
        let lead_width = c.kit.width(lead, Font::Small);
        c.text(lead, area(inner, row_top, inner + lead_width + 1.0, row_bottom), Font::Small, t.dim, Align::Left);
        let mut x = inner + lead_width + 2.0;
        for (index, (site, label)) in [(Site::Chat, t!("DeepSeek 对话")), (Site::Platform, t!("开放平台")), (Site::Docs, t!("API 文档"))].into_iter().enumerate() {
            if index > 0 {
                c.text("·", area(x, row_top, x + 16.0, row_bottom), Font::Small, t.faint, Align::Center);
                x += 16.0;
            }
            x = self.link(Action::Open(site), x, row_top, row_bottom, label, Font::Small);
        }
        if look.state == AccountState::Ready {
            let hint = t!("消耗按余额变化估算，充值不计入；准确数字看用量详情");
            let width = c.kit.width(hint, Font::Small);
            if end - width > x + 24.0 {
                c.text(hint, area(end - width - 1.0, row_top, end, row_bottom), Font::Small, t.dim, Align::Right);
            }
        }
        let bottom = top + 40.0;
        c.outline(area(left, y, right, bottom), 10.0, t.line, 1.0);
        bottom
    }

    fn middle(&mut self, left: f32, right: f32, y: f32) -> f32 {
        let width = right - left;
        if width >= 520.0 + 16.0 + 300.0 {
            let spare = width - 16.0 - 820.0;
            let split = left + 520.0 + spare * 2.0 / 3.0;
            let tasks = self.tasks_card(left, split, y);
            let memory = self.memory_card(split + 16.0, right, y);
            tasks.max(memory)
        } else {
            let tasks = self.tasks_card(left, right, y);
            self.memory_card(left, right, tasks + 16.0)
        }
    }

    fn tasks_card(&mut self, left: f32, right: f32, y: f32) -> f32 {
        let (c, s, t) = (self.canvas, self.scene, self.scene.theme);
        let count = s.rows.len().max(1) + usize::from(s.more_rows > 0);
        let bottom = y + 44.0 + count as f32 * 52.0;
        c.outline(area(left, y, right, bottom), 10.0, t.line, 1.0);
        let title = t!("正在运行");
        c.text(title, area(left + 16.0, y + 12.0, right - 16.0, y + 34.0), Font::Section, t.text, Align::Left);
        let hint = t!("关掉页面不会中断任务，后端会继续跑");
        let hint_width = c.kit.width(hint, Font::Small);
        if left + 16.0 + c.kit.width(title, Font::Section) + 16.0 + hint_width < right - 16.0 {
            c.text(hint, area(right - 16.0 - hint_width - 1.0, y + 12.0, right - 16.0, y + 34.0), Font::Small, t.dim, Align::Right);
        }
        let mut top = y + 44.0;
        if s.rows.is_empty() {
            c.fill(area(left, top, right, top + 1.0), t.line);
            let text = if s.running.is_some() { t!("现在没有任务在运行") } else { t!("正在连接后端，稍等就能看到任务") };
            c.text(text, area(left + 16.0, top, right - 16.0, top + 52.0), Font::Body, t.dim, Align::Left);
            top += 52.0;
        }
        for (index, row) in s.rows.iter().enumerate() {
            self.task_row(index, row, area(left, top, right, top + 52.0));
            top += 52.0;
        }
        if s.more_rows > 0 {
            c.fill(area(left, top, right, top + 1.0), t.line);
            let text = t!("还有 {more_rows} 个任务在运行，可以在 DSH 页面里查看", more_rows = s.more_rows);
            c.text(&text, area(left + 16.0, top, right - 16.0, top + 52.0), Font::Small, t.dim, Align::Left);
        }
        bottom
    }

    fn task_row(&mut self, index: usize, row: &Row, a: Area) {
        let (c, t) = (self.canvas, self.scene.theme);
        c.fill(area(a.left, a.top, a.right, a.top + 1.0), t.line);
        let (bg, fg, path) = match row.kind {
            RowKind::Running => (t.good_bg, t.good_text, icon::PULSE),
            RowKind::Approval => (t.warn_bg, t.warn_text, icon::SHIELD_ALERT),
            RowKind::Question => (t.warn_bg, t.warn_text, icon::QUESTION),
            RowKind::Program => (t.blue_bg, t.link, icon::TERMINAL),
        };
        let tile = area(a.left + 16.0, a.top + 11.0, a.left + 46.0, a.top + 41.0);
        c.round(tile, 8.0, bg);
        c.icon(path, inset(tile, 7.0, 7.0), fg, 1.6);
        let mut right = a.right - 16.0;
        if !row.action.is_empty() {
            let width = c.kit.width(&row.action, Font::Small) + 22.0;
            let spot = area(right - width, a.top + 12.0, right, a.top + 40.0);
            self.button(Action::Row(index), spot, &row.action, None, Look::Outline, Font::Small);
            right = spot.left - 12.0;
        }
        let chip_width = c.kit.width(&row.chip, Font::Small) + 18.0;
        let chip = area(right - chip_width, a.top + 15.0, right, a.top + 37.0);
        c.round(chip, 11.0, bg);
        c.text(&row.chip, area(chip.left, chip.top, chip.right, chip.bottom - 1.0), Font::Small, fg, Align::Center);
        right = chip.left - 12.0;
        c.text(&row.title, area(a.left + 58.0, a.top + 8.0, right, a.top + 27.0), Font::Strong, t.text, Align::Left);
        c.text(&row.meta, area(a.left + 58.0, a.top + 27.0, right, a.top + 44.0), Font::Small, t.dim, Align::Left);
    }

    fn memory_card(&mut self, left: f32, right: f32, y: f32) -> f32 {
        let (c, s, t) = (self.canvas, self.scene, self.scene.theme);
        let m = s.memory;
        let total = m.node + m.pages + m.shell;
        let (inner, end) = (left + 16.0, right - 16.0);
        let mut top = y + 14.0;
        c.text(t!("内存"), area(inner, top, end, top + 27.0), Font::Section, t.text, Align::Left);
        let (number, unit) = megabytes(total);
        let unit_width = c.kit.width(unit, Font::Body);
        let number_width = c.kit.width(&number, Font::Number);
        c.text(unit, area(end - unit_width - 1.0, top + 2.0, end, top + 27.0), Font::Body, t.dim, Align::Left);
        let start = end - unit_width - 5.0 - number_width;
        c.text(&number, area(start, top, start + number_width + 2.0, top + 27.0), Font::Number, t.text, Align::Left);
        top += 27.0 + 12.0;

        let bar = area(inner, top, end, top + 8.0);
        c.round(bar, 4.0, t.card);
        let parts = [(m.node, t.brand), (m.pages, t.brand2), (m.shell, t.faint)];
        let shown: Vec<_> = parts.iter().filter(|(bytes, _)| *bytes > 0).collect();
        if total > 0 {
            let room = bar.right - bar.left - 2.0 * (shown.len().saturating_sub(1)) as f32;
            let mut x = bar.left;
            for (bytes, color) in shown {
                let width = (room * *bytes as f32 / total as f32).max(2.0);
                c.round(area(x, bar.top, (x + width).min(bar.right), bar.bottom), 2.0, *color);
                x += width + 2.0;
            }
        }
        top += 8.0 + 12.0;

        let pages = t!("页面 · {pages_note}", pages_note = s.pages_note);
        for (label, bytes, color) in [(t!("后端（node）"), m.node, t.brand), (pages.as_str(), m.pages, t.brand2), (t!("窗口和守护进程"), m.shell, t.faint)] {
            c.round(area(inner, top + 5.0, inner + 8.0, top + 13.0), 2.0, color);
            let (number, unit) = megabytes(bytes);
            let value = format!("{number} {unit}");
            let value_width = c.kit.width(&value, Font::Body);
            c.text(&value, area(end - value_width - 1.0, top, end, top + 18.0), Font::Body, t.dim, Align::Right);
            c.text(label, area(inner + 16.0, top, end - value_width - 8.0, top + 18.0), Font::Body, t.text, Align::Left);
            top += 24.0;
        }
        top += 6.0;

        let hint = if m.pages > 0 {
            let (number, unit) = megabytes(m.node + m.shell);
            t!("关掉全部标签页后约 {number} {unit}", number = number, unit = unit)
        } else {
            t!("没有打开页面，网页组件没有加载").to_string()
        };
        c.text(&hint, area(inner, top, end, top + 18.0), Font::Small, t.dim, Align::Left);
        top += 18.0 + 12.0;

        c.fill(area(inner, top, end, top + 1.0), t.line);
        top += 11.0;
        let label = t!("立即释放");
        let width = c.kit.width(label, Font::Small) + 22.0;
        let note = t!("空闲 5 分钟后自动压缩后端内存");
        let note_width = end - width - 10.0 - inner;
        let note_height = c.kit.height(note, Font::Small, note_width);
        let height = note_height.max(28.0);
        c.paragraph(note, area(inner, top + (height - note_height) / 2.0, inner + note_width, top + height + 2.0), Font::Small, t.dim);
        self.button(Action::TrimNow, area(end - width, top + (height - 28.0) / 2.0, end, top + (height + 28.0) / 2.0), label, None, Look::Outline, Font::Small);
        top += height + 16.0;
        c.outline(area(left, y, right, top), 10.0, t.line, 1.0);
        top
    }

    fn log_card(&mut self, left: f32, right: f32, y: f32, lines: usize) -> f32 {
        let (c, s, t) = (self.canvas, self.scene, self.scene.theme);
        let bottom = y + 44.0 + lines as f32 * LOG_LINE + 12.0;
        let card = area(left, y, right, bottom);
        c.outline(card, 10.0, t.line, 1.0);
        c.text(t!("后端日志"), area(left + 16.0, y + 10.0, right - 16.0, y + 38.0), Font::Section, t.text, Align::Left);
        let mut x = right - 12.0;
        for (action, label, path) in [
            (Action::CopyLog, t!("复制"), icon::COPY),
            (Action::OpenLogFolder, t!("日志文件夹"), icon::FOLDER),
            (Action::Restart, t!("重启后端"), icon::RESTART),
        ] {
            let width = 8.0 + 14.0 + 6.0 + c.kit.width(label, Font::Small) + 8.0;
            self.button(action, area(x - width, y + 10.0, x, y + 38.0), label, Some(path), Look::Ghost, Font::Small);
            x -= width + 4.0;
        }
        let body = area(left + 16.0, y + 44.0, right - 16.0, y + 44.0 + lines as f32 * LOG_LINE);
        let end = s.log.len().saturating_sub(s.log_scroll);
        let start = end.saturating_sub(lines);
        let time_width = c.kit.width("00:00:00", Font::Mono) + 14.0;
        let level_width = c.kit.width(t!("信息"), Font::Small) + 14.0;
        for (row, line) in s.log.range(start..end).enumerate() {
            let top = body.top + row as f32 * LOG_LINE;
            // 每行开头是时间，后面两个空格
            let (time, text) = line.split_at(line.find("  ").unwrap_or(0));
            let text = text.trim_start();
            let (level, color) = level_of(text);
            let color = match color {
                Level::Info => t.dim,
                Level::Notice => t.warn_text,
                Level::Trouble => t.bad,
            };
            c.text(time, area(body.left, top, body.left + time_width, top + LOG_LINE), Font::Mono, t.dim, Align::Left);
            let x = body.left + time_width;
            c.text(level, area(x, top, x + level_width, top + LOG_LINE), Font::Small, color, Align::Left);
            c.text(text, area(x + level_width, top, body.right, top + LOG_LINE), Font::Mono, t.text, Align::Left);
        }
        self.log_area = Some(card);
        self.log_lines = lines;
        bottom
    }

    fn footer_texts(&self) -> (String, &'static str) {
        let left = t!("鲸舱 {version} · 关掉标签页不会停任务，点右上角 × 才会退出", version = harness::VERSION);
        (left, t!("Ctrl+T 新标签页 · Ctrl+W 关闭标签页 · Ctrl+Tab 切换"))
    }

    fn footer_height(&self, width: f32) -> f32 {
        let (left, right) = self.footer_texts();
        let kit = self.canvas.kit;
        if kit.width(&left, Font::Small) + 16.0 + kit.width(right, Font::Small) <= width {
            18.0
        } else {
            40.0
        }
    }

    fn footer(&mut self, left: f32, right: f32, y: f32, height: f32) {
        let (c, t) = (self.canvas, self.scene.theme);
        let (first, second) = self.footer_texts();
        c.text(&first, area(left, y, right, y + 18.0), Font::Small, t.dim, Align::Left);
        let top = if height > 18.0 { y + 22.0 } else { y };
        let align = if height > 18.0 { Align::Left } else { Align::Right };
        c.text(second, area(left, top, right, top + 18.0), Font::Small, t.dim, align);
    }

    // ---------- 启动中 ----------

    fn starting(&mut self, a: Area) {
        let (c, s, t) = (self.canvas, self.scene, self.scene.theme);
        let state = s.state;
        let width = (a.right - a.left - 48.0).min(540.0);
        let left = (a.left + a.right - width) / 2.0;
        let right = left + width;
        let total = 44.0 + 22.0 + 30.0 + 22.0 + 240.0 + 22.0 + 18.0;
        let mut y = a.top + ((a.bottom - a.top - total) / 2.0 - 12.0).max(24.0);

        c.logo(area(left, y, left + 44.0, y + 44.0), 10.0);
        let title = match state.phase {
            Phase::Recovering => t!("后端意外退出，正在自动恢复"),
            Phase::Stopping => t!("正在收尾上一次的运行"),
            _ => t!("正在启动鲸舱"),
        };
        c.text(title, area(left + 58.0, y - 1.0, right, y + 25.0), Font::Heading, t.text, Align::Left);
        let elapsed = (state.elapsed_ms + s.since_update_ms()) as f32 / 1000.0;
        let expected = state.expected_ms as f32 / 1000.0;
        let timing = if expected >= 1.0 {
            t!("已用时 {elapsed} 秒 · 通常约 {expected} 秒", elapsed = format!("{:.1}", elapsed), expected = format!("{:.1}", expected))
        } else {
            t!("已用时 {elapsed} 秒", elapsed = format!("{:.1}", elapsed))
        };
        let line = area(left + 58.0, y + 25.0, right, y + 45.0);
        c.text(&timing, line, Font::Body, t.dim, Align::Left);
        self.moving.push(line);
        y += 44.0 + 22.0;

        let steps = s.steps;
        let active = steps.done.iter().position(Option::is_none).unwrap_or(3);
        let fraction = progress(&steps, active, elapsed, expected);
        let caption = area(left, y, right, y + 18.0);
        c.text(&t!("第 {step} 步，共 4 步", step = active + 1), caption, Font::Small, t.dim, Align::Left);
        c.text(&t!("约 {percent}%", percent = format!("{:.0}", fraction * 100.0)), caption, Font::Small, t.dim, Align::Right);
        let bar = area(left, y + 24.0, right, y + 30.0);
        c.round(bar, 3.0, t.card);
        c.round(area(bar.left, bar.top, bar.left + (bar.right - bar.left) * fraction, bar.bottom), 3.0, t.brand);
        self.moving.push(area(left, y - 2.0, right, y + 32.0));
        y += 30.0 + 22.0;

        let list = area(left, y, right, y + 240.0);
        let names = [t!("检查运行环境"), t!("启动后端"), t!("等待后端就绪"), t!("进入控制台")];
        let notes = [
            if state.dsh_version.is_empty() { t!("查找 Node 和 DSH").to_string() } else { t!("Node 和 DSH {dsh_version} 都已就位", dsh_version = state.dsh_version) },
            if state.node_pid == 0 { t!("由守护进程启动和看管").to_string() } else { t!("PID {node_pid} · 端口 {port} · 由守护进程托管", node_pid = state.node_pid, port = state.port) },
            t!("正在加载会话和插件…").to_string(),
            t!("就绪后自动打开，不加载网页").to_string(),
        ];
        for index in 0..4 {
            let top = list.top + index as f32 * 60.0;
            let row = area(list.left, top, list.right, top + 60.0);
            if index == active {
                let wash = area(row.left + 1.0, row.top + 1.0, row.right - 1.0, row.bottom);
                if index == 0 {
                    c.round_top(wash, 9.0, t.blue_bg);
                } else {
                    c.fill(wash, t.blue_bg);
                }
            }
            if index > 0 {
                c.fill(area(row.left, top, row.right, top + 1.0), t.line);
            }
            let (x, middle) = (row.left + 27.0, top + 30.0);
            if index < active {
                c.dot(x, middle, 11.0, t.good_bg);
                c.icon(icon::CHECK, area(x - 7.0, middle - 7.0, x + 7.0, middle + 7.0), t.good_text, 2.0);
            } else if index == active {
                c.spinner(x, middle, 7.0, s.clock * 1.1, t.line, t.brand, 2.0);
                self.moving.push(area(x - 11.0, middle - 11.0, x + 11.0, middle + 11.0));
            } else {
                c.outline(area(x - 7.0, middle - 7.0, x + 7.0, middle + 7.0), 7.0, t.faint, 1.3);
            }
            let started = if index == 0 { Some(0.0) } else { steps.done[index - 1] };
            let finished = steps.done.get(index).copied().flatten();
            let (time, ink) = match (started, finished) {
                (Some(start), Some(end)) => (t!("{seconds} 秒", seconds = format!("{:.1}", (end - start).max(0.0))), t.dim),
                (Some(start), None) if index == active && index < 3 => (t!("{seconds} 秒", seconds = format!("{:.1}", (steps.since - start).max(0.0))), t.link),
                _ => ("—".to_string(), t.dim),
            };
            let time_width = c.kit.width(t!("000.0 秒"), Font::Small);
            let time_area = area(row.right - 16.0 - time_width, top, row.right - 16.0, top + 60.0);
            c.text(&time, time_area, Font::Small, ink, Align::Right);
            if index == active {
                self.moving.push(time_area);
            }
            let text_left = row.left + 50.0;
            let text_right = time_area.left - 8.0;
            let (font, title_ink) = if index <= active { (Font::Strong, t.text) } else { (Font::Body, t.dim) };
            c.text(names[index], area(text_left, top + 11.0, text_right, top + 31.0), font, title_ink, Align::Left);
            c.text(&notes[index], area(text_left, top + 31.0, text_right, top + 49.0), Font::Small, t.dim, Align::Left);
        }
        c.outline(list, 10.0, t.line, 1.0);
        y += 240.0 + 22.0;

        self.link(Action::OpenLogs, left, y, y + 18.0, t!("查看启动日志"), Font::Small);
        let (before, after) = (t!("可以先把窗口"), t!("，启动好了会提醒你"));
        let widths = [c.kit.width(before, Font::Small), c.kit.width(t!("收到托盘"), Font::Small), c.kit.width(after, Font::Small)];
        let mut x = right - widths.iter().sum::<f32>() - 2.0;
        if x > left + c.kit.width(t!("查看启动日志"), Font::Small) + 16.0 {
            c.text(before, area(x, y, x + widths[0] + 1.0, y + 18.0), Font::Small, t.dim, Align::Left);
            x = self.link(Action::ToTray, x + widths[0], y, y + 18.0, t!("收到托盘"), Font::Small);
            c.text(after, area(x, y, x + widths[2] + 1.0, y + 18.0), Font::Small, t.dim, Align::Left);
        }
    }

    // ---------- 安装更新中 ----------

    fn installing(&mut self, a: Area) {
        let (c, s, t) = (self.canvas, self.scene, self.scene.theme);
        let state = s.state;
        let available = a.right - a.left;
        let width = (available - 64.0).min(1040.0).max(320.0_f32.min(available - 24.0));
        let left = (a.left + a.right - width) / 2.0;
        let right = left + width;
        let mut y = a.top + 32.0;

        // 整个页面只有这一块深色；其他都靠留白和细线分层
        let hero = area(left, y, right, y + 116.0);
        c.round(hero, 18.0, t.hero);
        let badge = area(hero.left + 26.0, hero.top + 30.0, hero.left + 74.0, hero.top + 78.0);
        c.round(badge, 14.0, t.hero_text);
        c.logo(inset(badge, 10.0, 10.0), 8.0);
        let title = t!("正在安装 DSH {updating}", updating = state.updating);
        c.text(&title, area(badge.right + 18.0, hero.top + 22.0, hero.right - 180.0, hero.top + 56.0), Font::Title, t.hero_text, Align::Left);
        let elapsed = state.elapsed_ms + s.since_update_ms();
        let sub = t!("更新中 · 已用 {time}", time = format_clock(elapsed / 1000));
        c.text(&sub, area(badge.right + 18.0, hero.top + 62.0, hero.right - 180.0, hero.top + 82.0), Font::Small, t.hero_dim, Align::Left);
        let estimate = t!("按时间估算");
        let estimate_width = c.kit.width(estimate, Font::Small);
        c.text(estimate, area(hero.right - 26.0 - estimate_width, hero.top + 32.0, hero.right - 26.0, hero.top + 50.0), Font::Small, t.hero_dim, Align::Right);

        let ratio = elapsed as f32 / state.expected_ms.max(3000) as f32;
        let fraction = 0.04 + 0.92 * (1.0 - (-1.8 * ratio).exp());
        let track = area(hero.left + 26.0, hero.bottom - 22.0, hero.right - 26.0, hero.bottom - 20.0);
        c.round(track, 1.0, t.hero_track);
        let end = track.left + (track.right - track.left) * fraction;
        c.round(area(track.left, track.top, end, track.bottom), 1.0, t.hero_text);
        c.round(area(end - 2.0, track.top - 1.0, end + 2.0, track.bottom + 1.0), 2.0, t.hero_text);
        self.moving.push(inset(track, -2.0, -2.0));
        y = hero.bottom + 22.0;

        let latest = s.log.iter().rev().find(|line| !line.trim().is_empty()).map(|line| line.trim().to_string()).unwrap_or_default();
        let lower = latest.to_ascii_lowercase();
        let ink = if lower.contains("error") || latest.contains("失败") {
            t.bad
        } else if lower.contains("warn") {
            t.warn_text
        } else {
            t.text
        };
        let errors = s.log.iter().filter(|line| Self::log_error(line.as_str())).count();
        let warnings = s.log.iter().filter(|line| Self::log_warning(line.as_str())).count();
        c.text(t!("当前"), area(left, y, left + 34.0, y + 18.0), Font::Small, t.faint, Align::Left);
        c.text(&latest, area(left + 38.0, y, right - 330.0, y + 18.0), Font::Mono, ink, Align::Left);
        let cancel_label = t!("取消更新");
        let cancel_width = c.kit.width(cancel_label, Font::Small) + 16.0;
        let cancel = area(right - cancel_width, y - 2.0, right, y + 20.0);
        self.button(Action::CancelUpdate, cancel, cancel_label, None, Look::Ghost, Font::Small);
        let mut chip_right = cancel.left - 10.0;
        if warnings > 0 {
            let label = t!("{n} 条警告", n = warnings);
            let chip_width = c.kit.width(&label, Font::Small) + 12.0;
            let dot = area(chip_right - chip_width, y + 6.0, chip_right - chip_width + 5.0, y + 11.0);
            c.round(dot, 2.5, t.warn_text);
            c.text(&label, area(chip_right - chip_width + 9.0, y, chip_right, y + 18.0), Font::Small, t.dim, Align::Left);
            chip_right -= chip_width + 14.0;
        }
        if errors > 0 {
            let label = t!("{n} 条错误", n = errors);
            let chip_width = c.kit.width(&label, Font::Small) + 12.0;
            let dot = area(chip_right - chip_width, y + 6.0, chip_right - chip_width + 5.0, y + 11.0);
            c.round(dot, 2.5, t.bad);
            c.text(&label, area(chip_right - chip_width + 9.0, y, chip_right, y + 18.0), Font::Small, t.dim, Align::Left);
        }
        y += 30.0;

        let footer = t!("进度条按时间估算 · 对话和设置不受影响，装好后会自动重启");
        let log_bottom = (a.bottom - 48.0).max(y + 140.0);
        c.round(area(left, y, right, y + 1.0), 0.0, t.line);
        let header_y = y + 14.0;
        c.text(t!("安装日志"), area(left, header_y, left + 220.0, header_y + 22.0), Font::Section, t.text, Align::Left);
        if s.log_paused {
            c.text(
                t!("已暂停跟随，滚动到底部继续"),
                area(left + 100.0, header_y + 2.0, right - 220.0, header_y + 20.0),
                Font::Small,
                t.warn_text,
                Align::Left,
            );
        }
        let copy_label = t!("复制日志");
        let folder_label = t!("日志文件夹");
        let copy_width = c.kit.width(copy_label, Font::Small) + 16.0;
        let folder_width = c.kit.width(folder_label, Font::Small) + 16.0;
        let buttons_y = y + 8.0;
        let folder = area(right - folder_width, buttons_y, right, buttons_y + 26.0);
        let copy = area(folder.left - 4.0 - copy_width, buttons_y, folder.left - 4.0, buttons_y + 26.0);
        self.button(Action::CopyLog, copy, copy_label, None, Look::Ghost, Font::Small);
        self.button(Action::OpenLogFolder, folder, folder_label, None, Look::Ghost, Font::Small);

        let log = area(left, y + 46.0, right, log_bottom);
        let text = s.log.iter().cloned().collect::<Vec<_>>().join("\n");
        self.log_view = Some((log, text));
        c.round(area(left, log_bottom + 4.0, right, log_bottom + 5.0), 0.0, t.line);
        c.text(footer, area(left, log_bottom + 12.0, right, log_bottom + 28.0), Font::Small, t.faint, Align::Left);
    }
    // ---------- 出错 ----------

    fn log_error(line: &str) -> bool {
        let lower = line.to_ascii_lowercase();
        lower.contains("error") || line.contains("失败") || line.contains("错误")
    }

    fn log_warning(line: &str) -> bool {
        let lower = line.to_ascii_lowercase();
        lower.contains("warn") || line.contains("警告")
    }

    /// 第一次运行、缺 Node 或 DSH 时的安装页。
    fn setup_page(&mut self, a: Area) {
        let (c, s, t) = (self.canvas, self.scene, self.scene.theme);
        let setup = &s.setup;
        let available = a.right - a.left;
        let width = (available - 80.0).min(760.0).max(320.0_f32.min(available - 24.0));
        let left = (a.left + a.right - width) / 2.0;
        let right = left + width;

        let actions = if !setup.error.is_empty() {
            54.0 + 12.0 + 44.0
        } else if setup.running {
            78.0
        } else {
            44.0
        };
        let total = 116.0 + 28.0 + 44.0 + 16.0 + 128.0 + actions + 26.0 + 20.0;
        let top = (a.top + ((a.bottom - a.top - total) / 2.0).max(24.0)).min(a.bottom - total - 16.0).max(a.top + 20.0);

        let hero = area(left, top, right, top + 116.0);
        c.round(hero, 18.0, t.hero);
        let badge = area(hero.left + 26.0, hero.top + 30.0, hero.left + 74.0, hero.top + 78.0);
        c.round(badge, 14.0, t.hero_text);
        c.logo(inset(badge, 10.0, 10.0), 8.0);
        c.text(t!("安装运行环境"), area(badge.right + 18.0, hero.top + 22.0, hero.right - 200.0, hero.top + 56.0), Font::Title, t.hero_text, Align::Left);
        c.text(
            "Node.js · DeepSeek Harness",
            area(badge.right + 18.0, hero.top + 62.0, hero.right - 200.0, hero.top + 82.0),
            Font::Small,
            t.hero_dim,
            Align::Left,
        );
        let perms = t!("不需要管理员权限");
        let perms_width = c.kit.width(perms, Font::Small);
        c.text(perms, area(hero.right - 26.0 - perms_width, hero.top + 32.0, hero.right - 26.0, hero.top + 50.0), Font::Small, t.hero_dim, Align::Right);

        let mut y = hero.bottom + 28.0;
        let intro = t!("鲸舱需要 Node.js 24.9+ 和 DeepSeek Harness。可以在这里自动装好，也可以之后手动配置。");
        let intro_height = c.kit.height(&intro, Font::Body, right - left);
        c.paragraph(&intro, area(left, y, right, y + intro_height + 2.0), Font::Body, t.dim);
        y += intro_height + 20.0;
        c.round(area(left, y, right, y + 1.0), 0.0, t.line);
        y += 1.0;

        let rows = [
            ("Node.js", t!("运行时"), setup.node.as_str(), setup.node_state),
            ("DeepSeek Harness", t!("本地 AI 后端"), setup.dsh.as_str(), setup.dsh_state),
        ];
        for (name, sub, status, state) in rows {
            c.text(name, area(left, y + 10.0, right - 180.0, y + 30.0), Font::Strong, t.text, Align::Left);
            c.text(sub, area(left, y + 30.0, right - 180.0, y + 48.0), Font::Small, t.faint, Align::Left);
            let (dot, ink) = match state {
                0 => (t.warn_text, t.dim),
                1 | 3 => (t.good, t.dim),
                2 => (t.brand, t.text),
                _ => (t.faint, t.faint),
            };
            let status_width = c.kit.width(status, Font::Small) + 12.0;
            let status_left = right - status_width;
            c.round(area(status_left, y + 25.0, status_left + 5.0, y + 30.0), 2.5, dot);
            c.text(status, area(status_left + 10.0, y + 16.0, right, y + 36.0), Font::Small, ink, Align::Left);
            y += 64.0;
            c.round(area(left, y, right, y + 1.0), 0.0, t.line);
        }
        y += 20.0;

        if setup.running {
            let step = match setup.step {
                1 => t!("下载 Node.js"),
                2 => t!("解压 Node.js"),
                3 => t!("安装 DeepSeek Harness"),
                4 => t!("安装完成"),
                _ => t!("准备安装"),
            };
            c.spinner(left + 5.0, y + 10.0, 6.0, s.clock * 1.1, t.line, t.text, 1.4);
            c.text(step, area(left + 18.0, y, right - 80.0, y + 20.0), Font::Section, t.text, Align::Left);
            let percent = format!("{:.0}%", setup.percent);
            c.text(&percent, area(right - 70.0, y, right, y + 20.0), Font::Mono, t.dim, Align::Right);
            let bar = area(left, y + 30.0, right, y + 32.0);
            c.round(bar, 1.0, t.line);
            let fill = (bar.right - bar.left) * (setup.percent / 100.0).clamp(0.0, 1.0);
            if fill > 0.5 {
                c.round(area(bar.left, bar.top, bar.left + fill, bar.bottom), 1.0, t.text);
            }
            c.paragraph(&setup.message, area(left, y + 40.0, right, y + 72.0), Font::Small, t.dim);
        } else {
            if !setup.error.is_empty() {
                c.round(area(left, y, left + 2.0, y + 48.0), 1.0, t.bad);
                c.paragraph(&setup.error, area(left + 12.0, y, right, y + 48.0), Font::Small, t.bad);
                y += 54.0 + 12.0;
            }
            let label = if setup.error.is_empty() { t!("自动安装") } else { t!("重试") };
            self.button(
                Action::InstallRuntime,
                area(left, y, left + 220.0, y + 44.0),
                label,
                None,
                Look::Primary,
                Font::Strong,
            );
        }
        let meta = t!("约 40 MB · 装在数据目录里 · 首次可能需要几分钟");
        c.text(meta, area(left, top + total - 24.0, right, top + total - 6.0), Font::Small, t.faint, Align::Left);
    }
    fn failure(&mut self, a: Area) {
        let state = self.scene.state;
        let back = t!("退回 {previous}", previous = state.previous);
        let mut items: Vec<(Action, &str)> = Vec::new();
        if !state.previous.is_empty() {
            items.push((Action::GoBack, &back));
        }
        items.push((Action::Retry, t!("重试")));
        if state.conflict {
            items.push((Action::AnotherBackend, t!("另开一个后端")));
        }
        items.push((Action::OpenLogFolder, t!("日志文件夹")));
        items.push((Action::CopyLog, t!("复制日志")));
        items.push((Action::OpenLogs, t!("打开日志文件")));
        let headline = if state.conflict { t!("已经有一个 DSH 在运行") } else { t!("后端没有启动起来") };
        self.problem(a, headline, &state.error, state.conflict, &items);
    }

    fn problem(&mut self, a: Area, headline: &str, message: &str, mild: bool, items: &[(Action, &str)]) {
        let (c, t) = (self.canvas, self.scene.theme);
        let width = (a.right - a.left - 80.0).min(620.0);
        let left = (a.left + a.right - width) / 2.0;
        // “最近的输出”单独放进浅色块，和说明分开
        // 守护按同一种语言拼出这一句，见 guard 里的“最近的输出”
        let mark = format!("\n\n{}\n", t!("最近的输出："));
        let (text, output) = message.split_once(mark.as_str()).unwrap_or((message, ""));
        let text_height = c.kit.height(text, Font::Body, width);
        // 空间不够时依次收起图标和输出，按钮必须始终看得见
        let space = a.bottom - a.top - 32.0;
        let with_badge = space >= 114.0 + text_height + 60.0;
        let needed = if with_badge { 114.0 } else { 40.0 } + text_height + 60.0;
        let room = space - needed - 16.0;
        let output = if room < 50.0 { "" } else { output };
        let output_height = if output.is_empty() { 0.0 } else { (c.kit.height(output, Font::Mono, width - 28.0) + 22.0).min(room) };
        let total = needed + if output.is_empty() { 0.0 } else { output_height + 16.0 };
        let mut y = a.top + ((a.bottom - a.top - total) / 2.0).max(16.0);

        let (ink, wash) = if mild { (t.warn_text, t.warn_bg) } else { (t.bad, t.bad_bg) };
        if with_badge {
            let badge = area(left, y, left + 56.0, y + 56.0);
            c.round(badge, 16.0, wash);
            let path = if mild { icon::INFO } else { icon::SHIELD_ALERT };
            c.icon(path, inset(badge, 15.0, 15.0), ink, 1.6);
            y += 74.0;
        }
        c.text(headline, area(left, y, left + width, y + 30.0), Font::Heading, t.text, Align::Left);
        y += 40.0;
        c.paragraph(text, area(left, y, left + width, y + text_height + 2.0), Font::Body, t.dim);
        y += text_height;
        if !output.is_empty() {
            y += 16.0;
            let block = area(left, y, left + width, y + output_height);
            c.round(block, 10.0, t.card);
            c.paragraph(output, inset(block, 14.0, 11.0), Font::Mono, t.dim);
            // 日志块换成原生只读编辑框，能选中、复制、滚动；下面这层文字是它打不开时的后备
            self.log_view = Some((inset(block, 14.0, 11.0), output.to_string()));
            y += output_height;
        }
        y += 24.0;
        let mut x = left;
        for (index, &(action, label)) in items.iter().enumerate() {
            let spot = area(x, y, x + c.kit.width(label, Font::Strong) + 36.0, y + 36.0);
            let look = if index == 0 { Look::Primary } else { Look::Outline };
            self.button(action, spot, label, None, look, Font::Strong);
            x = spot.right + 10.0;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Level {
    Info,
    Notice,
    Trouble,
}

/// 日志行的级别，从文字里看出来。
fn level_of(text: &str) -> (&'static str, Level) {
    match harness::i18n::tone(text) {
        harness::i18n::Tone::Trouble => (t!("出错"), Level::Trouble),
        harness::i18n::Tone::Notice => (t!("提醒"), Level::Notice),
        harness::i18n::Tone::Info => (t!("信息"), Level::Info),
    }
}

/// 启动进度：前两步很快，主要时间花在等后端就绪，按往常用时慢慢往前推。
fn progress(steps: &crate::view::Steps, active: usize, elapsed: f32, expected: f32) -> f32 {
    let expected = expected.max(3.0);
    let ratio = elapsed / expected;
    let creep = if ratio <= 1.0 { ratio * 0.9 } else { 0.9 + 0.08 * (1.0 - (1.0 - ratio).exp()) };
    let step_start = |i: usize| if i == 0 { 0.0 } else { steps.done[i - 1].unwrap_or(0.0) };
    let fraction = match active {
        0 => 0.03 + 0.07 * (steps.since / 1.0).min(1.0),
        1 => 0.10 + 0.15 * ((steps.since - step_start(1)) / 2.0).clamp(0.0, 1.0),
        2 => 0.25 + 0.70 * creep,
        _ => 0.98,
    };
    fraction.clamp(0.0, 0.99)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_levels_come_from_words() {
        assert_eq!(level_of("后端已就绪").1, Level::Info);
        assert_eq!(level_of("「x」请求批准").1, Level::Notice);
        assert_eq!(level_of("启动失败：端口被占用").1, Level::Trouble);
    }

    #[test]
    fn progress_never_goes_back_to_zero() {
        let steps = crate::view::Steps { done: [Some(0.3), Some(1.5), None], since: 4.0 };
        let p = progress(&steps, 2, 4.0, 7.0);
        assert!(p > 0.25 && p < 0.99);
        let late = progress(&steps, 2, 30.0, 7.0);
        assert!(late > p && late < 0.99);
    }
}
