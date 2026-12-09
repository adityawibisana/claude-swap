//! Auto-switch: watch the active account and move to another one before it
//! reaches its limit. One `tick` collects usage, decides, and switches at most
//! once. It never panics and never returns an error: everything that happens
//! comes back as an event.
//!
//! The rules follow the Python tool's `best` and `weekly-first` strategies:
//!
//! - Switch away when the 5-hour window reaches `threshold`, or a weekly
//!   window reaches `weekly_threshold`.
//! - Candidates are accounts that are enabled, signed in, have a reading, and
//!   sit at least `MARGIN` points under both lines, so it doesn't flip-flop.
//! - `best` takes the lowest peak usage; `weekly-first` takes the soonest
//!   weekly reset, so weekly quota is used before it expires.
//! - After a switch nothing happens for `cooldown_secs`.

use crate::{
    core::{AccountView, Core, Status},
    cred,
    settings::{Settings, Strategy},
};
use serde::Serialize;

pub const MARGIN: f64 = 5.0;

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Event {
    Off,
    Hold { reason: String },
    Switched { from: Option<u32>, to: u32, reason: String },
    Blocked { reason: String },
    Error { reason: String },
}

fn util(w: Option<&crate::oauth::Window>) -> Option<f64> {
    w.and_then(|w| w.utilization)
}

fn weekly_peak(a: &AccountView) -> f64 {
    a.windows
        .iter()
        .filter(|w| w.key != "five_hour")
        .filter_map(|w| w.utilization)
        .fold(0.0, f64::max)
}

fn has_reading(a: &AccountView) -> bool {
    a.five_hour.is_some() || a.seven_day.is_some()
}

/// Why the active account should be left, or `None` to stay.
pub fn over_line(a: &AccountView, s: &Settings) -> Option<String> {
    if let Some(u) = util(a.five_hour.as_ref()).filter(|u| *u >= s.threshold) {
        return Some(format!("5-hour window at {u:.0}%"));
    }
    let weekly = weekly_peak(a);
    if weekly >= s.weekly_threshold {
        return Some(format!("weekly window at {weekly:.0}%"));
    }
    None
}

/// The account to move to, if any.
pub fn pick<'a>(accounts: &'a [AccountView], s: &Settings) -> Option<&'a AccountView> {
    let mut candidates: Vec<&AccountView> = accounts
        .iter()
        .filter(|a| !a.active && !a.disabled && a.status == Status::Ok && has_reading(a))
        .filter(|a| util(a.five_hour.as_ref()).unwrap_or(0.0) < s.threshold - MARGIN)
        .filter(|a| weekly_peak(a) < s.weekly_threshold - MARGIN)
        .collect();
    let peak = |a: &AccountView| util(a.five_hour.as_ref()).unwrap_or(0.0).max(weekly_peak(a));
    match s.strategy {
        Strategy::Best => candidates.sort_by(|a, b| peak(a).total_cmp(&peak(b)).then(a.number.cmp(&b.number))),
        Strategy::WeeklyFirst => candidates.sort_by(|a, b| {
            let reset = |x: &AccountView| {
                x.seven_day
                    .as_ref()
                    .and_then(|w| w.resets_at.clone())
                    .and_then(|r| chrono::DateTime::parse_from_rfc3339(&r).ok())
                    .map(|d| d.timestamp())
                    .unwrap_or(i64::MAX)
            };
            reset(a).cmp(&reset(b)).then(peak(a).total_cmp(&peak(b)))
        }),
    }
    candidates.into_iter().next()
}

pub fn tick(core: &Core) -> Event {
    let s = core.settings();
    if !s.auto_enabled {
        return Event::Off;
    }
    let snap = match core.snapshot(true) {
        Ok(snap) => snap,
        Err(e) => return Event::Error { reason: e.to_string() },
    };
    let Some(active) = snap.accounts.iter().find(|a| a.active) else {
        return Event::Blocked {
            reason: "Claude Code isn't using a saved account".into(),
        };
    };
    let Some(reason) = over_line(active, &s) else {
        let shown = util(active.five_hour.as_ref())
            .map(|u| format!("5h {u:.0}%"))
            .unwrap_or_else(|| "no reading yet".into());
        return Event::Hold {
            reason: format!("{} {shown}, under {:.0}%", active.email, s.threshold),
        };
    };
    if let Some(at) = core.last_switch_at() {
        let wait = s.cooldown_secs as i64 * 1000 - (cred::now_ms() - at);
        if wait > 0 {
            return Event::Hold {
                reason: format!("{reason}, but cooling down for {} s", wait / 1000),
            };
        }
    }
    let Some(target) = pick(&snap.accounts, &s) else {
        return Event::Blocked {
            reason: format!("{reason}, and every other account is near its limit"),
        };
    };
    let (to, email) = (target.number, target.email.clone());
    match core.switch_to(to, "Auto-switch") {
        Ok(outcome) => Event::Switched {
            from: outcome.from,
            to,
            reason: format!("{reason}; moved to {email}"),
        },
        Err(e) => Event::Error { reason: e.to_string() },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oauth::Window;

    fn acct(n: u32, active: bool, h5: f64, d7: f64, reset: &str) -> AccountView {
        let w = |key: &str, label: &str, u: f64, r: Option<&str>| Window {
            key: key.into(),
            label: label.into(),
            utilization: Some(u),
            resets_at: r.map(str::to_owned),
        };
        let five = w("five_hour", "5h", h5, None);
        let seven = w("seven_day", "7d", d7, Some(reset));
        AccountView {
            number: n,
            email: format!("{n}@example.com"),
            alias: None,
            plan: None,
            organization: None,
            active,
            disabled: false,
            status: Status::Ok,
            switchable: !active,
            five_hour: Some(five.clone()),
            seven_day: Some(seven.clone()),
            windows: vec![five, seven],
            usage_error: None,
            usage_age_secs: Some(1),
        }
    }

    #[test]
    fn leaves_at_threshold_and_picks_most_room() {
        let s = Settings::default();
        let accounts = vec![
            acct(1, true, 91.0, 40.0, "2026-12-12T00:00:00Z"),
            acct(2, false, 10.0, 60.0, "2026-12-10T00:00:00Z"),
            acct(3, false, 5.0, 20.0, "2026-12-14T00:00:00Z"),
        ];
        assert!(over_line(&accounts[0], &s).is_some());
        assert_eq!(pick(&accounts, &s).unwrap().number, 3);
        let weekly = Settings { strategy: Strategy::WeeklyFirst, ..s };
        assert_eq!(pick(&accounts, &weekly).unwrap().number, 2);
    }

    #[test]
    fn skips_disabled_near_limit_and_signed_out() {
        let s = Settings::default();
        let mut accounts = vec![
            acct(1, true, 95.0, 40.0, "2026-12-12T00:00:00Z"),
            acct(2, false, 86.0, 10.0, "2026-12-10T00:00:00Z"),
            acct(3, false, 0.0, 0.0, "2026-12-14T00:00:00Z"),
            acct(4, false, 0.0, 0.0, "2026-12-14T00:00:00Z"),
        ];
        accounts[2].disabled = true;
        accounts[3].status = Status::Dead;
        assert!(pick(&accounts, &s).is_none());
        assert!(over_line(&acct(1, true, 50.0, 97.5, "x"), &s).is_some());
        assert!(over_line(&acct(1, true, 50.0, 50.0, "x"), &s).is_none());
    }
}
