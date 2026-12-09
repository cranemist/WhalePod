//! 标签页。大多数标签是 DSH 网页，也可以开 DeepSeek 的网站（对话、开放平台）。
//! 所有标签共用一个网页环境（同一组浏览器进程）。
//! 环境在打开第一个标签时才启动，关掉最后一个标签就整个释放；
//! 看不见的页面交出用不着的内存，十分钟没看的页面睡眠，点一下就醒。
//! DeepSeek 网站不经过后端：后端重启、没就绪都不影响它，批准请求和空闲压缩也不把它算作开着的页面。
//!
//! 调用网页组件时不拿着 `tabs` 的可变借用：组件可能当场发来焦点消息，处理时还要读标签。
//! 所以页面放在 `Rc` 里，先取出来再调用。

use super::*;
use crate::view::{icon, Dot, Site, TabLook};
use crate::web::Page;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED, COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE,
    COREWEBVIEW2_WEB_ERROR_STATUS, COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT, COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED,
    COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_RESET, COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED, COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED,
    COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED, COREWEBVIEW2_WEB_ERROR_STATUS_SERVER_UNREACHABLE, COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT,
    COREWEBVIEW2_WEB_ERROR_STATUS_VALID_AUTHENTICATION_CREDENTIALS_REQUIRED,
};

/// 最多同时开几个标签页。
const MAX_TABS: usize = 12;
/// 多久没看过的标签页让它睡眠。
const SLEEP_AFTER: Duration = Duration::from_secs(600);
/// 打开页面时连不上后端，最多重试几次。
const OPEN_RETRIES: u32 = 12;
const RETRY_GAP: Duration = Duration::from_millis(700);
/// 网页组件整个崩溃时，十分钟内最多自动重启几次。
const WEB_RESTARTS: usize = 6;
/// 页面标题末尾的产品名。
const PRODUCT: &str = "DeepSeek Harness";

#[derive(Clone, PartialEq)]
pub enum Status {
    /// 正在打开，还没显示出内容。
    Opening,
    Shown,
    Failed(String),
}

/// 标签里开的是什么。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// DSH 网页，来自本机后端。
    Dsh,
    /// DeepSeek 的网站，不经过后端。
    Site,
}

/// 关掉的标签，重新打开时用。
pub struct Closed {
    pub label: String,
    pub kind: Kind,
    pub address: String,
}

pub struct Tab {
    pub id: u32,
    pub kind: Kind,
    /// DeepSeek 网站的标签正在看的网址，重试和重新打开都用它；DSH 标签为空（地址由后端定）。
    pub address: String,
    /// 页面正在看的会话名；在首页时为空。DeepSeek 网站的标签不用它。
    pub title: String,
    pub page: Option<Rc<Page>>,
    /// 网页正在创建。
    pub creating: bool,
    pub status: Status,
    /// 页面正在载入，标签上转圈。
    pub loading: bool,
    /// 显示过内容，标题为空时叫“DSH 首页”而不是“新标签页”。
    pub ever_shown: bool,
    pub asleep: bool,
    /// 睡着或后端没就绪期间地址变了，醒来要重新打开。
    pub stale: bool,
    /// 网页当前显示着。
    pub visible: bool,
    /// 最后一次被看到的时刻。
    pub used: Instant,
    pub retries: u32,
    pub retry_at: Option<Instant>,
    /// 页面进程崩溃的时刻，太频繁就不再自动重新载入。
    pub crashes: Vec<Instant>,
}

impl Tab {
    fn new(id: u32, kind: Kind, address: &str) -> Tab {
        Tab {
            id,
            kind,
            address: address.to_string(),
            title: String::new(),
            page: None,
            creating: false,
            status: Status::Opening,
            loading: true,
            ever_shown: false,
            asleep: false,
            stale: false,
            visible: false,
            used: Instant::now(),
            retries: 0,
            retry_at: None,
            crashes: Vec::new(),
        }
    }

    pub fn is_dsh(&self) -> bool {
        self.kind == Kind::Dsh
    }

    /// 标签上显示的名字。
    pub fn label(&self) -> String {
        if self.kind == Kind::Site {
            site_label(&self.address)
        } else if !self.title.is_empty() {
            self.title.clone()
        } else if self.ever_shown {
            t!("DSH 首页").into()
        } else {
            t!("新标签页").into()
        }
    }
}

impl App {
    pub(super) fn pages(&self) -> Vec<Rc<Page>> {
        self.tabs.borrow().iter().filter_map(|t| t.page.clone()).collect()
    }

    pub(super) fn active_page(&self) -> Option<Rc<Page>> {
        self.page_of(self.active.get())
    }

    fn page_of(&self, id: u32) -> Option<Rc<Page>> {
        self.tabs.borrow().iter().find(|t| t.id == id).and_then(|t| t.page.clone())
    }

    /// 改某个标签的状态。闭包里只改字段，不要调用别的。
    fn with_tab<R>(&self, id: u32, change: impl FnOnce(&mut Tab) -> R) -> Option<R> {
        self.tabs.borrow_mut().iter_mut().find(|t| t.id == id).map(change)
    }

    pub(super) fn tab_looks(&self) -> Vec<TabLook> {
        let sessions = self.sessions.borrow();
        let requests = self.requests.borrow();
        self.tabs
            .borrow()
            .iter()
            .map(|tab| {
                // 页面标题就是它正在看的会话名，据此标出 AI 在跑还是在等批准
                let session = sessions.iter().find(|s| !tab.title.is_empty() && !s.child && s.title.trim() == tab.title);
                let dot = match session {
                    Some(s) if requests.iter().any(|r| r.session_id == s.id) => Dot::Waiting,
                    Some(s) if s.running => Dot::Running,
                    _ => Dot::None,
                };
                let loading = !tab.asleep && (tab.loading || tab.creating) && !matches!(tab.status, Status::Failed(_));
                let mark = (!tab.is_dsh()).then(|| site_mark(&tab.address));
                TabLook { id: tab.id, title: tab.label(), dot, asleep: tab.asleep, loading, mark }
            })
            .collect()
    }

    /// 当前是网页标签、网页又没盖住画面时，下面显示什么。
    pub(super) fn cover(&self) -> Cover {
        let active = self.active.get();
        if active == 0 {
            return Cover::Web;
        }
        let tabs = self.tabs.borrow();
        let Some(tab) = tabs.iter().find(|t| t.id == active) else { return Cover::Web };
        let phase = self.state.borrow().phase;
        if tab.is_dsh() && phase != Phase::Ready {
            let reason = match phase {
                Phase::Recovering => t!("后端意外停止了，正在自动恢复。恢复后页面会自动回来，对话记录不会丢。"),
                Phase::Updating => t!("正在更新 DSH，装好后页面会自动回来。"),
                Phase::Failed => t!("后端没有运行。回到控制台可以看到原因，也可以在那里重试。"),
                Phase::Stopping => t!("正在收尾。"),
                _ => t!("后端正在启动，好了以后页面会自动打开。"),
            };
            return Cover::Paused(reason.into());
        }
        match &tab.status {
            Status::Failed(reason) => Cover::Failed(active, reason.clone(), !tab.is_dsh()),
            Status::Opening if tab.is_dsh() => Cover::Opening("DSH".into()),
            Status::Opening => Cover::Opening(tab.label()),
            Status::Shown => Cover::Web,
        }
    }

    pub(super) fn pages_note(&self) -> String {
        let tabs = self.tabs.borrow();
        let asleep = tabs.iter().filter(|t| t.asleep).count();
        match (tabs.len(), asleep) {
            (0, _) => t!("没有打开").into(),
            (n, 0) => t!("{n} 个标签页", n = n),
            (n, m) => t!("{n} 个标签页，{m} 个休眠", n = n, m = m),
        }
    }

    // ---------- 打开、切换、关闭 ----------

    /// 新开一个 DSH 标签。开不了（后端没就绪、标签太多）时提示一声，返回假。
    pub(super) fn new_tab(&self) -> bool {
        if self.state.borrow().phase != Phase::Ready {
            self.say(t!("后端还没准备好，稍等一下再打开"));
            return false;
        }
        self.add_tab(Kind::Dsh, "")
    }

    fn add_tab(&self, kind: Kind, address: &str) -> bool {
        if self.tabs.borrow().len() >= MAX_TABS {
            self.say(&t!("最多同时开 {MAX_TABS} 个标签页，先关掉一些吧", MAX_TABS = MAX_TABS));
            return false;
        }
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        self.tabs.borrow_mut().push(Tab::new(id, kind, address));
        self.activate(id);
        true
    }

    /// 新开一个 DeepSeek 网站的标签，同一个网站开着也另开。
    pub(super) fn add_site_tab(&self, url: &str) -> bool {
        self.add_tab(Kind::Site, url)
    }

    /// 在 APP 里打开 DeepSeek 的网页。同一个网站已经开着就切过去，要看的是某一页（用量、充值）时再转过去。
    pub(super) fn open_site(&self, site: Site) -> bool {
        self.open_address(site.url(), site.exact())
    }

    /// 在 APP 里打开一个 DeepSeek 网址；`exact` 为假时，同一个网站已经开着就只切过去。
    pub(super) fn open_address(&self, url: &str, exact: bool) -> bool {
        let host = web::host_of(url);
        let existing = self.tabs.borrow().iter().find(|t| t.kind == Kind::Site && web::host_of(&t.address) == host).map(|t| t.id);
        let Some(id) = existing else { return self.add_tab(Kind::Site, url) };
        self.activate(id);
        if exact {
            let shown = self
                .with_tab(id, |t| {
                    t.address = url.to_string();
                    t.page.clone().filter(|_| t.status == Status::Shown)
                })
                .flatten();
            match shown {
                // 页面开着就在里面跳过去，不用盖上“正在打开”
                Some(page) => {
                    page.navigate(url);
                }
                None => self.retry_tab(id),
            }
        }
        true
    }

    pub(super) fn activate(&self, id: u32) {
        if id != 0 && !self.tabs.borrow().iter().any(|t| t.id == id) {
            return;
        }
        let previous = self.active.replace(id);
        if previous != id {
            self.with_tab(previous, |t| t.used = Instant::now());
            self.with_tab(id, |t| t.used = Instant::now());
        }
        if id != 0 {
            self.want_page(id);
        } else if previous != 0 {
            // 回到控制台时顺便看看余额有没有变（比如刚充过值）
            self.console_seen();
        }
        self.sync_pages();
        self.focus_active();
        self.review();
        self.redraw();
    }

    pub(super) fn cycle(&self, step: i32) {
        let mut order = vec![0u32];
        order.extend(self.tabs.borrow().iter().map(|t| t.id));
        let now = order.iter().position(|id| *id == self.active.get()).unwrap_or(0) as i32;
        let next = (now + step).rem_euclid(order.len() as i32) as usize;
        self.activate(order[next]);
    }

    /// 第几个标签，0 是控制台。
    pub(super) fn nth(&self, n: usize) {
        let id = if n == 0 { Some(0) } else { self.tabs.borrow().get(n - 1).map(|t| t.id) };
        if let Some(id) = id {
            self.activate(id);
        }
    }

    /// 只关这个页面，AI 的任务在后端照常进行。
    pub(super) fn close_tab(&self, id: u32) {
        let (tab, next) = {
            let mut tabs = self.tabs.borrow_mut();
            let Some(index) = tabs.iter().position(|t| t.id == id) else { return };
            let tab = tabs.remove(index);
            // 关掉当前标签后切到右边一个，没有就左边一个，再没有就回控制台
            let next = tabs.get(index).or_else(|| index.checked_sub(1).and_then(|i| tabs.get(i))).map_or(0, |t| t.id);
            (tab, next)
        };
        let label = tab.label();
        let dsh = tab.is_dsh();
        let closed = Closed { label: label.clone(), kind: tab.kind, address: tab.address.clone() };
        // 在借用之外释放网页
        drop(tab);
        {
            let mut list = self.closed.borrow_mut();
            list.push(closed);
            if list.len() > 10 {
                list.remove(0);
            }
        }
        if self.active.get() == id {
            self.activate(next);
        }
        if self.tabs.borrow().is_empty() {
            self.drop_web();
            proc::trim(std::process::id());
            self.note(t!("标签页都关了，网页组件已经释放"));
        }
        let running = dsh && self.sessions.borrow().iter().any(|s| s.running && !s.child);
        let text = if running {
            t!("已关闭「{label}」，任务在后台继续运行", label = short(&label, 16))
        } else {
            t!("已关闭「{label}」", label = short(&label, 16))
        };
        self.toast(text, Some((1, t!("重新打开").into())), "Ctrl+Shift+T");
        self.review();
        self.redraw();
    }

    /// 重新打开刚关掉的标签。会话没有单独的网址，只能打开 DSH 网页，由它回到上次看的会话；
    /// DeepSeek 网站回到关掉时看的那一页。
    pub(super) fn reopen_tab(&self) {
        let Some(last) = self.closed.borrow_mut().pop() else { return };
        let opened = match last.kind {
            Kind::Dsh => self.new_tab(),
            Kind::Site => self.open_address(&last.address, true),
        };
        if !opened {
            self.closed.borrow_mut().push(last);
        }
    }

    // ---------- 网页组件 ----------

    /// 标签还没有网页就建一个；网页组件没启动就先启动。
    fn want_page(&self, id: u32) {
        let needed = self.with_tab(id, |t| t.page.is_none() && !t.creating && !matches!(t.status, Status::Failed(_))).unwrap_or(false);
        if !needed {
            return;
        }
        let environment = self.environment.borrow().clone();
        match environment {
            Some(environment) => self.create_page(&environment, id),
            None => self.start_web(),
        }
    }

    fn start_web(&self) {
        if self.environment.borrow().is_some() || self.env_starting.replace(true) {
            return;
        }
        harness::log!("启动网页组件");
        let epoch = self.env_epoch.get();
        let data = self.paths.webview.clone();
        // 失败时回调可能当场执行，这里不能拿着任何借用
        web::create_environment(
            &data,
            Box::new(move |result| {
                if let Some(app) = app() {
                    app.web_started(epoch, result);
                }
            }),
        );
    }

    fn web_started(&self, epoch: u32, result: Result<web::Environment, String>) {
        // 等待期间网页组件被释放了，结果作废
        if epoch != self.env_epoch.get() {
            return;
        }
        self.env_starting.set(false);
        match result {
            Ok(environment) => {
                self.environment.replace(Some(environment));
                // 只给当前标签建网页，其余的切过去时再建
                self.want_page(self.active.get());
            }
            Err(e) => {
                harness::log!("网页组件启动失败：{e}");
                let reason = t!("网页组件（Microsoft Edge WebView2）没能启动：{e}", e = e);
                for tab in self.tabs.borrow_mut().iter_mut().filter(|t| t.page.is_none()) {
                    tab.status = Status::Failed(reason.clone());
                    tab.loading = false;
                }
                self.redraw();
            }
        }
    }

    fn create_page(&self, environment: &web::Environment, id: u32) {
        self.with_tab(id, |t| {
            t.creating = true;
            t.status = Status::Opening;
        });
        let epoch = self.env_epoch.get();
        let site = self.with_tab(id, |t| t.kind == Kind::Site).unwrap_or(false);
        let options = web::Options { zoom: self.zoom.get(), background: self.theme.get().background(), site };
        web::create_page(
            self.window,
            environment,
            id,
            options,
            Box::new(move |result| {
                if let Some(app) = app() {
                    app.page_created(epoch, id, result);
                }
            }),
        );
    }

    fn page_created(&self, epoch: u32, id: u32, result: Result<Page, String>) {
        // 网页组件已经释放过，这个网页作废（离开函数时关掉）
        if epoch != self.env_epoch.get() {
            return;
        }
        let page = match result {
            Ok(page) => Rc::new(page),
            Err(e) => {
                harness::log!("标签页的网页没能创建：{e}");
                self.with_tab(id, |t| {
                    t.creating = false;
                    t.loading = false;
                    t.status = Status::Failed(t!("网页组件出错：{e}", e = e));
                });
                self.redraw();
                return;
            }
        };
        let kept = self
            .with_tab(id, |t| {
                t.creating = false;
                t.page = Some(page.clone());
                t.visible = false;
            })
            .is_some();
        // 标签在等待期间被关掉了：网页离开函数时释放
        if !kept {
            return;
        }
        page.place(self.content_rect());
        self.load(id);
        self.sync_pages();
        self.redraw();
    }

    /// 打开标签的网页：DSH 标签开 DSH 首页，后端没就绪就等它就绪；DeepSeek 网站开它记着的网址。
    /// 调用方随后要 `sync_pages`。
    fn load(&self, id: u32) {
        let Some((kind, address)) = self.with_tab(id, |t| (t.kind, t.address.clone())) else { return };
        let url = match kind {
            Kind::Site => address,
            Kind::Dsh => {
                let state = self.state.borrow();
                if state.phase == Phase::Ready {
                    state.url.clone()
                } else {
                    String::new()
                }
            }
        };
        let Some(page) = self.page_of(id) else { return };
        self.with_tab(id, |t| {
            t.status = Status::Opening;
            t.loading = true;
            t.stale = url.is_empty();
            t.retry_at = None;
        });
        if !url.is_empty() && !page.navigate(&url) {
            self.with_tab(id, |t| {
                t.status = Status::Failed(t!("网页组件没有响应。").into());
                t.loading = false;
            });
        }
    }

    /// 只有当前标签的网页显示出来；其余的藏起来并交出内存，睡着的醒过来。
    pub(super) fn sync_pages(&self) {
        let active = self.active.get();
        let ready = self.state.borrow().phase == Phase::Ready;
        let seen = self.shown();
        let mut resume = Vec::new();
        let mut navigate = Vec::new();
        let mut changes = Vec::new();
        {
            let mut tabs = self.tabs.borrow_mut();
            for tab in tabs.iter_mut() {
                let Some(page) = tab.page.clone() else {
                    tab.visible = false;
                    continue;
                };
                let current = seen && tab.id == active;
                // DeepSeek 网站不靠后端
                let usable = ready || !tab.is_dsh();
                if current && tab.asleep {
                    tab.asleep = false;
                    tab.used = Instant::now();
                    resume.push(page.clone());
                }
                if current && tab.stale && ready && tab.is_dsh() {
                    tab.stale = false;
                    tab.status = Status::Opening;
                    tab.loading = true;
                    navigate.push(page.clone());
                }
                let want = current && usable && tab.status == Status::Shown;
                if want != tab.visible {
                    tab.visible = want;
                    changes.push((page, want));
                }
            }
        }
        for page in resume {
            page.resume();
        }
        if !navigate.is_empty() {
            let url = self.state.borrow().url.clone();
            for page in navigate {
                page.navigate(&url);
            }
        }
        let area = self.content_rect();
        for (page, visible) in changes {
            if visible {
                page.place(area);
                page.save_memory(false);
                page.show(true);
            } else {
                page.show(false);
                page.save_memory(true);
            }
        }
    }

    pub(super) fn place_pages(&self) {
        let area = self.content_rect();
        for page in self.pages() {
            page.place(area);
        }
    }

    /// 后端换了地址或者重启过：醒着的 DSH 页面重新打开，睡着的醒来再开。DeepSeek 网站不受影响。
    pub(super) fn url_changed(&self, url: &str) {
        let mut targets = Vec::new();
        for tab in self.tabs.borrow_mut().iter_mut().filter(|t| t.is_dsh()) {
            let Some(page) = tab.page.clone() else { continue };
            if tab.asleep {
                tab.stale = true;
                continue;
            }
            tab.stale = false;
            tab.status = Status::Opening;
            tab.loading = true;
            tab.retries = 0;
            tab.retry_at = None;
            targets.push(page);
        }
        for page in targets {
            page.navigate(url);
        }
        self.sync_pages();
        self.redraw();
    }

    /// 释放全部网页和网页组件，标签本身留着。
    pub(super) fn drop_web(&self) {
        let pages: Vec<Rc<Page>> = self
            .tabs
            .borrow_mut()
            .iter_mut()
            .filter_map(|t| {
                t.visible = false;
                t.creating = false;
                t.asleep = false;
                t.page.take()
            })
            .collect();
        let environment = self.environment.take();
        self.env_epoch.set(self.env_epoch.get().wrapping_add(1));
        self.env_starting.set(false);
        drop(pages);
        drop(environment);
        // 网页组件的进程马上就会退出，不等下一次采样
        self.memory.set(Memory { pages: 0, ..self.memory.get() });
        self.redraw_console();
    }

    // ---------- 网页发来的消息 ----------

    pub(super) fn loading(&self, id: u32) {
        if self.with_tab(id, |t| !std::mem::replace(&mut t.loading, true)).unwrap_or(false) {
            self.redraw_strip();
        }
    }

    pub(super) fn navigated(&self, id: u32, ok: bool, status: isize) {
        let status = COREWEBVIEW2_WEB_ERROR_STATUS(status as i32);
        let network = matches!(
            status,
            COREWEBVIEW2_WEB_ERROR_STATUS_SERVER_UNREACHABLE
                | COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT
                | COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED
                | COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_RESET
                | COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED
                | COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT
                | COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED
        );
        let Some((was, retries, kind, address)) = self.with_tab(id, |t| (t.status.clone(), t.retries, t.kind, t.address.clone())) else { return };
        // DeepSeek 网站：服务器回的出错页、验证页也是内容，照常显示；只有根本没连上（网络、证书）才盖上说明
        let certificate = (1..=5).contains(&status.0);
        let site_failed = kind == Kind::Site
            && !ok
            && status != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED
            && was != Status::Shown
            && (network || certificate);
        let ok = ok || (kind == Kind::Site && !site_failed && status != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED);
        if site_failed {
            let host = web::host_of(&address).unwrap_or_default();
            let reason = site_error(status, &host);
            harness::log!("网页打不开：{reason}");
            self.with_tab(id, |t| {
                t.status = Status::Failed(reason);
                t.loading = false;
                t.retries = 0;
                t.retry_at = None;
            });
            self.sync_pages();
            self.redraw();
            return;
        }
        if ok {
            self.with_tab(id, |t| {
                t.status = Status::Shown;
                t.ever_shown = true;
                t.loading = false;
                t.retries = 0;
                t.retry_at = None;
            });
            if was == Status::Opening && id == self.active.get() {
                self.sync_pages();
                // 新开的标签直接能打字；窗口不在前台时不抢焦点
                if self.foreground() {
                    self.focus_active();
                }
                self.redraw();
                return;
            }
        } else if status == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
            // 被新的跳转取代了，等新的结果
            return;
        } else if was == Status::Opening && network && retries < OPEN_RETRIES {
            // 后端刚就绪时偶尔还接不住，过一会儿再试
            self.with_tab(id, |t| {
                t.retries += 1;
                t.retry_at = Some(Instant::now() + RETRY_GAP);
            });
            return;
        } else if was == Status::Shown && !network {
            // 页面里面的跳转出错，网页自己会显示
            self.with_tab(id, |t| t.loading = false);
        } else {
            let reason = web_error(status);
            harness::log!("标签页打不开：{reason}");
            self.with_tab(id, |t| {
                t.status = Status::Failed(reason);
                t.loading = false;
                t.retries = 0;
                t.retry_at = None;
            });
        }
        self.sync_pages();
        self.redraw();
    }

    /// DeepSeek 网站的页面结构出来了：先露出来，图片和脚本边加载边显示；标签上继续转圈到全部加载完。
    pub(super) fn content_ready(&self, id: u32) {
        let revealed = self
            .with_tab(id, |t| {
                if t.kind != Kind::Site || t.status != Status::Opening {
                    return false;
                }
                t.status = Status::Shown;
                t.ever_shown = true;
                t.retries = 0;
                t.retry_at = None;
                true
            })
            .unwrap_or(false);
        if revealed {
            self.sync_pages();
            // 新开的标签直接能操作；窗口不在前台时不抢焦点
            if id == self.active.get() && self.foreground() {
                self.focus_active();
            }
            self.redraw();
        }
    }

    /// 每秒看一次，有到点的就重试。DSH 标签要等后端就绪。
    pub(super) fn retry_tabs(&self) {
        let (ready, url) = {
            let state = self.state.borrow();
            (state.phase == Phase::Ready, state.url.clone())
        };
        let now = Instant::now();
        let due: Vec<(u32, String)> = self
            .tabs
            .borrow()
            .iter()
            .filter(|t| t.retry_at.is_some_and(|at| at <= now) && (ready || !t.is_dsh()))
            .map(|t| (t.id, if t.is_dsh() { url.clone() } else { t.address.clone() }))
            .collect();
        for (id, target) in due {
            self.with_tab(id, |t| t.retry_at = None);
            if let Some(page) = self.page_of(id) {
                page.navigate(&target);
            }
        }
    }

    /// 打不开的页面上点了“重试”，或者按了 F5。
    pub(super) fn retry_tab(&self, id: u32) {
        let known = self
            .with_tab(id, |t| {
                t.status = Status::Opening;
                t.loading = true;
                t.retries = 0;
                t.crashes.clear();
            })
            .is_some();
        if !known {
            return;
        }
        if self.page_of(id).is_some() {
            self.load(id);
        } else {
            self.want_page(id);
        }
        self.sync_pages();
        self.redraw();
    }

    pub(super) fn title_changed(&self, id: u32, title: &str) {
        let name = session_name(title);
        let changed = self.with_tab(id, |t| t.is_dsh() && std::mem::replace(&mut t.title, name.clone()) != name).unwrap_or(false);
        if changed {
            self.redraw_strip();
        }
    }

    /// DeepSeek 网站的标签转到了新地址：记下来，标签名跟着网站变。
    pub(super) fn address_changed(&self, id: u32, address: String) {
        let changed = self
            .with_tab(id, |t| {
                if t.kind != Kind::Site {
                    return false;
                }
                let before = t.label();
                t.address = address;
                t.label() != before
            })
            .unwrap_or(false);
        if changed {
            self.redraw_strip();
        }
    }

    /// 用系统浏览器打开某个标签正在看的网页；DSH 标签就是 DSH 的访问链接。
    /// 网站标签现在的地址：页面开着就问页面（站内换页不经过导航事件），否则用最近一次打开的地址。
    /// DSH 标签没有（它的链接要带登录令牌，另外处理）。
    pub(super) fn tab_link(&self, id: u32) -> Option<String> {
        let (address, page) = self.tabs.borrow().iter().find(|t| t.id == id && !t.is_dsh()).map(|t| (t.address.clone(), t.page.clone()))?;
        let live = page.and_then(|p| p.source()).filter(|uri| web::host_of(uri).is_some());
        Some(live.unwrap_or(address))
    }

    /// 右键菜单里的“重新加载”：页面开着就让它自己刷新；打不开、正在打开、睡着的重新打开。
    pub(super) fn reload_tab(&self, id: u32) {
        // 睡着的页面先切过去叫醒，再刷新
        if self.with_tab(id, |t| t.asleep).unwrap_or(false) {
            self.activate(id);
        }
        let shown = self.with_tab(id, |t| t.status == Status::Shown && !t.asleep).unwrap_or(false);
        match self.page_of(id) {
            Some(page) if shown => page.reload(),
            _ => self.retry_tab(id),
        }
    }

    pub(super) fn tab_in_browser(&self, id: u32) {
        let target = self.tab_link(id).unwrap_or_else(|| self.state.borrow().url.clone());
        if target.is_empty() || !shell::open(&target) {
            self.say(t!("没能打开系统浏览器"));
        }
    }

    pub(super) fn web_failed(&self, id: u32, kind: usize) {
        match COREWEBVIEW2_PROCESS_FAILED_KIND(kind as i32) {
            COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => self.web_crashed(),
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => {
                let crashes = self.with_tab(id, |t| {
                    t.crashes.retain(|at| at.elapsed() < Duration::from_secs(60));
                    t.crashes.push(Instant::now());
                    t.crashes.len()
                });
                match crashes {
                    Some(n) if n <= 3 => {
                        harness::log!("标签页的页面崩溃了，重新载入");
                        if let Some(page) = self.page_of(id) {
                            self.with_tab(id, |t| {
                                t.status = Status::Opening;
                                t.loading = true;
                            });
                            page.reload();
                        }
                    }
                    Some(_) => {
                        harness::log!("标签页的页面一分钟内反复崩溃，停止自动重新载入");
                        self.with_tab(id, |t| {
                            t.status = Status::Failed(t!("页面反复崩溃，已停止自动重新载入。").into());
                            t.loading = false;
                        });
                    }
                    None => {}
                }
                self.sync_pages();
                self.redraw();
            }
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE => harness::log!("标签页的页面暂时没有响应"),
            other => harness::log!("网页组件的辅助进程退出了（类型 {}），会自动恢复", other.0),
        }
    }

    /// 网页组件的主进程没了，所有页面都跟着没了：整个重启，标签留着。
    fn web_crashed(&self) {
        let give_up = {
            let mut restarts = self.web_restarts.borrow_mut();
            // 每个标签都会报告一次，只处理第一次
            if restarts.last().is_some_and(|at| at.elapsed() < Duration::from_secs(3)) {
                return;
            }
            restarts.retain(|at| at.elapsed() < Duration::from_secs(600));
            restarts.push(Instant::now());
            restarts.len() > WEB_RESTARTS
        };
        harness::log!("网页组件的主进程退出了{}", if give_up { t!("，十分钟内已经重启多次，不再自动重启") } else { t!("，重新启动") });
        self.drop_web();
        for tab in self.tabs.borrow_mut().iter_mut() {
            tab.loading = !give_up;
            tab.status = if give_up {
                Status::Failed(t!("网页组件反复崩溃。可以点“重试”，或者先用系统浏览器打开。").into())
            } else {
                Status::Opening
            };
        }
        if !give_up && self.active.get() != 0 {
            self.want_page(self.active.get());
        }
        self.redraw();
    }

    /// 十分钟没看的页面让它睡眠：脚本暂停，几乎不占 CPU，内容原样保留。
    pub(super) fn sleep_tabs(&self) {
        let active = self.active.get();
        let seen = self.shown();
        let mut sleepy = Vec::new();
        for tab in self.tabs.borrow_mut().iter_mut() {
            if tab.id == active && seen {
                tab.used = Instant::now();
                continue;
            }
            if tab.asleep || tab.visible || tab.creating || tab.used.elapsed() < SLEEP_AFTER {
                continue;
            }
            if let Some(page) = tab.page.clone() {
                tab.asleep = true;
                sleepy.push(page);
            }
        }
        if !sleepy.is_empty() {
            for page in &sleepy {
                page.suspend();
            }
            harness::log!("{} 个标签页 10 分钟没用，已休眠", sleepy.len());
            self.redraw_strip();
        }
    }
}

fn web_error(status: COREWEBVIEW2_WEB_ERROR_STATUS) -> String {
    match status {
        COREWEBVIEW2_WEB_ERROR_STATUS_SERVER_UNREACHABLE | COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT => t!("连不上后端。").into(),
        COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT => t!("后端响应超时。").into(),
        COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED | COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_RESET | COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED => {
            t!("和后端的连接断开了。").into()
        }
        COREWEBVIEW2_WEB_ERROR_STATUS_VALID_AUTHENTICATION_CREDENTIALS_REQUIRED => t!("后端要求重新登录，访问链接可能变了。").into(),
        other => t!("页面打开出错（错误码 {code}）。", code = other.0),
    }
}

/// DeepSeek 网站打不开的原因。
fn site_error(status: COREWEBVIEW2_WEB_ERROR_STATUS, host: &str) -> String {
    match status {
        COREWEBVIEW2_WEB_ERROR_STATUS_SERVER_UNREACHABLE | COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT | COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED => {
            t!("连不上 {host}，看看网络是否正常。", host = host)
        }
        COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT => t!("{host} 响应超时，可能是网络不稳定。", host = host),
        COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED | COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_RESET | COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED => {
            t!("和 {host} 的连接断开了。", host = host)
        }
        other if (1..=5).contains(&other.0) => t!("{host} 的安全证书有问题，为了安全没有打开。网络可能被代理或劫持了。", host = host),
        other => t!("网页打开出错（错误码 {code}）。", code = other.0),
    }
}

/// DeepSeek 网站标签的名字，按网站来起。
pub fn site_label(address: &str) -> String {
    let host = web::host_of(address).unwrap_or_default();
    match host.as_str() {
        "chat.deepseek.com" => t!("DeepSeek 对话").into(),
        "platform.deepseek.com" => t!("DeepSeek 开放平台").into(),
        "api-docs.deepseek.com" => t!("DeepSeek API 文档").into(),
        "deepseek.com" | "www.deepseek.com" => t!("DeepSeek 官网").into(),
        "" => t!("网页").into(),
        other => other.strip_prefix("www.").unwrap_or(other).to_string(),
    }
}

/// 网站标签前面的图标，几个 DeepSeek 网页开在一起时靠它分清。
pub fn site_mark(address: &str) -> &'static str {
    match web::host_of(address).unwrap_or_default().as_str() {
        "chat.deepseek.com" => icon::CHAT,
        "platform.deepseek.com" => icon::CODE,
        "api-docs.deepseek.com" => icon::BOOK,
        _ => icon::GLOBE,
    }
}

/// 从页面标题里取出会话名：“会话名 — DeepSeek Harness”。在首页、还没有标题时为空。
fn session_name(title: &str) -> String {
    let title = title.trim();
    // 页面还没有标题时网页组件报的是网址，里面带着登录令牌，不能显示出来
    let address = title.contains("://") || title.contains("token=") || title.starts_with("127.0.0.1") || title.starts_with("localhost");
    if title.is_empty() || title == PRODUCT || address {
        return String::new();
    }
    match title.rsplit_once(" — ") {
        Some((name, product)) if product.trim() == PRODUCT => name.trim().to_string(),
        _ => title.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{session_name, site_label, site_mark};
    use crate::view::icon;

    #[test]
    fn site_tabs_are_named_after_the_site() {
        assert_eq!(site_label("https://chat.deepseek.com/a/chat/s/1"), "DeepSeek 对话");
        assert_eq!(site_label("https://platform.deepseek.com/usage"), "DeepSeek 开放平台");
        assert_eq!(site_label("https://www.example.com/x"), "example.com");
        assert_eq!(site_label("about:blank"), "网页");
        assert_eq!(site_mark("https://chat.deepseek.com/"), icon::CHAT);
        assert_eq!(site_mark("https://platform.deepseek.com/top_up"), icon::CODE);
        assert_eq!(site_mark("https://api-docs.deepseek.com/zh-cn/"), icon::BOOK);
        assert_eq!(site_mark("https://accounts.google.com/"), icon::GLOBE);
    }

    #[test]
    fn titles_become_session_names() {
        assert_eq!(session_name("修复登录接口超时 — DeepSeek Harness"), "修复登录接口超时");
        assert_eq!(session_name("A — B — DeepSeek Harness"), "A — B");
        assert_eq!(session_name("DeepSeek Harness"), "");
        assert_eq!(session_name("127.0.0.1:3080/?token=abc"), "");
        assert_eq!(session_name("http://127.0.0.1:3080/?token=abc"), "");
        assert_eq!(session_name("  "), "");
    }
}
