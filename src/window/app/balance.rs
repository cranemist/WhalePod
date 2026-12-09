//! 控制台的 DeepSeek 账户卡片：余额、今天和本月的消耗。
//! 查询在 `account.rs` 的线程里做，这里把结果记账、排成卡片上的文字。

use super::*;
use crate::account::{Event, Outcome, Wallet};
use crate::ledger::{book_key, Summary};
use crate::view::{money, spent, AccountLook, AccountState};

#[derive(Default)]
pub struct Balance {
    /// 最近一次查询的结果；还没查过为空。查到过余额以后再查失败，这里保留上次的余额。
    outcome: Option<Outcome>,
    /// 正在查。
    checking: bool,
    /// 最近一次查到结果的时刻，“12:30”，和那天的日期。
    updated: String,
    updated_day: (i32, u32, u32),
    /// 查到过余额、但最近一次没查到：没查到的原因。
    trouble: Option<String>,
}

impl App {
    pub(super) fn account_event(&self, event: Event) {
        match event {
            Event::Checking => self.balance.borrow_mut().checking = true,
            Event::Done(outcome) => {
                if let Outcome::Ready { wallets, bonus, profile } = &outcome {
                    let account = profile.as_ref().map(|p| p.id.as_str()).unwrap_or_default();
                    let today = harness::util::today();
                    let mut ledger = self.ledger.borrow_mut();
                    for currency in currencies(wallets, bonus) {
                        let total = sum(wallets, currency) + sum(bonus, currency);
                        ledger.record(&book_key(account, currency), total, today);
                    }
                }
                let mut balance = self.balance.borrow_mut();
                balance.checking = false;
                let had_numbers = matches!(balance.outcome, Some(Outcome::Ready { .. }));
                match outcome {
                    // 之前查到过：网络抖一下不要把数字收掉，接着显示上次的，只标出这次没查到
                    Outcome::Failed(reason) if had_numbers => {
                        if balance.trouble.is_none() {
                            harness::log!("余额暂时查不到，先显示上次的数字：{reason}");
                        }
                        balance.trouble = Some(reason);
                    }
                    outcome => {
                        log_outcome(&outcome, balance.outcome.as_ref(), balance.trouble.is_some());
                        balance.trouble = None;
                        balance.outcome = Some(outcome);
                        let now = harness::util::local_time();
                        balance.updated = format!("{:02}:{:02}", now.wHour, now.wMinute);
                        balance.updated_day = (now.wYear as i32, now.wMonth as u32, now.wDay as u32);
                    }
                }
            }
        }
        self.redraw_console();
    }

    /// 控制台露出来了：余额有一阵没查就查一下（查询线程自己会限制频率）。
    pub(super) fn console_seen(&self) {
        if self.state.borrow().phase == Phase::Ready {
            self.account.send(account::Command::Refresh { force: false });
        }
    }

    /// 没登录时的“去登录”：打开 DSH 页面，告诉用户在哪里登录。
    pub(super) fn sign_in(&self) {
        let recent = self.tabs.borrow().iter().filter(|t| t.is_dsh()).max_by_key(|t| t.used).map(|t| t.id);
        let opened = match recent {
            Some(id) => {
                self.activate(id);
                true
            }
            None => self.new_tab(),
        };
        if opened {
            self.toast(t!("在 DSH 页面里打开“设置”，到“账号”登录 DeepSeek 账号").into(), None, "");
        }
    }

    pub(super) fn account_look(&self) -> AccountLook {
        let balance = self.balance.borrow();
        let (year, month, day) = balance.updated_day;
        // 不是今天查到的，带上日期，免得把昨天的数字当成刚查的
        let updated = if balance.updated.is_empty() || balance.updated_day == harness::util::today() {
            balance.updated.clone()
        } else if year == harness::util::today().0 {
            t!("{month} 月 {day} 日 {updated}", month = month, day = day, updated = balance.updated)
        } else {
            t!("{year} 年 {month} 月 {day} 日 {updated}", year = year, month = month, day = day, updated = balance.updated)
        };
        let mut look = AccountLook { checking: balance.checking, updated, stale: balance.trouble.is_some(), ..Default::default() };
        match &balance.outcome {
            None => look.state = AccountState::Unknown,
            Some(Outcome::SignedOut) => look.state = AccountState::SignedOut,
            Some(Outcome::Missing) => look.state = AccountState::Missing,
            Some(Outcome::Failed(reason)) => {
                look.state = AccountState::Failed;
                look.problem = reason.clone();
            }
            Some(Outcome::Ready { wallets, bonus, profile }) => {
                look.state = AccountState::Ready;
                look.name = profile.as_ref().map(|p| p.name.clone()).unwrap_or_default();
                let all = currencies(wallets, bonus);
                let main = all.first().copied().unwrap_or("CNY");
                let (paid, gift) = (sum(wallets, main), sum(bonus, main));
                look.balance = money(paid + gift, main);
                let mut notes = Vec::new();
                if gift > 0.0 {
                    notes.push(t!("充值 {paid} · 赠金 {gift}", paid = money(paid, main), gift = money(gift, main)));
                } else {
                    notes.push(t!("全部是充值余额").to_string());
                }
                for other in all.iter().skip(1) {
                    notes.push(t!("另有 {amount}", amount = money(sum(wallets, other) + sum(bonus, other), other)));
                }
                look.balance_note = notes.join(" · ");
                let account = profile.as_ref().map(|p| p.id.as_str()).unwrap_or_default();
                let today = harness::util::today();
                let summary = self.ledger.borrow().summary(&book_key(account, main), today);
                let Summary { today: day_spent, month: month_spent, since } = summary.unwrap_or(Summary { today: 0.0, month: 0.0, since: today });
                look.today = spent(day_spent, main);
                look.month = spent(month_spent, main);
                if since == today {
                    look.today_note = t!("今天开始记录").into();
                    look.month_note = t!("今天开始记录").into();
                } else if (since.0, since.1) == (today.0, today.1) {
                    look.today_note = t!("按余额变化估算").into();
                    look.month_note = t!("从 {month} 月 {day} 日开始记录", month = since.1, day = since.2);
                } else {
                    look.today_note = t!("按余额变化估算").into();
                    look.month_note = t!("按余额变化估算").into();
                }
            }
        }
        look
    }
}

/// 状态变了（或者之前没查到、这次又查到了）才记一笔日志；余额数字不写进日志。
fn log_outcome(outcome: &Outcome, before: Option<&Outcome>, recovering: bool) {
    let kind = |o: &Outcome| std::mem::discriminant(o);
    if !recovering && before.is_some_and(|b| kind(b) == kind(outcome)) {
        return;
    }
    match outcome {
        Outcome::SignedOut => harness::log!("DSH 里没有登录 DeepSeek 账号，控制台不显示余额"),
        Outcome::Missing => harness::log!("这个版本的 DSH 没有账号接口，查不到余额"),
        Outcome::Failed(reason) => harness::log!("余额暂时查不到：{reason}"),
        Outcome::Ready { .. } => harness::log!("已查到 DeepSeek 账户余额"),
    }
}

/// 出现过的货币，人民币排在前面。
fn currencies<'a>(wallets: &'a [Wallet], bonus: &'a [Wallet]) -> Vec<&'a str> {
    let mut list: Vec<&str> = wallets.iter().chain(bonus).map(|w| w.currency.as_str()).collect();
    list.sort_by_key(|c| (*c != "CNY", *c));
    list.dedup();
    list
}

fn sum(list: &[Wallet], currency: &str) -> f64 {
    list.iter().filter(|w| w.currency == currency).map(|w| w.amount).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yuan_comes_first() {
        let wallets = vec![Wallet { currency: "USD".into(), amount: 1.0 }];
        let bonus = vec![Wallet { currency: "CNY".into(), amount: 2.0 }, Wallet { currency: "USD".into(), amount: 3.0 }];
        assert_eq!(currencies(&wallets, &bonus), vec!["CNY", "USD"]);
        assert_eq!(sum(&wallets, "USD") + sum(&bonus, "USD"), 4.0);
        assert!(currencies(&[], &[]).is_empty());
    }
}
