//! When each account's usage may be asked for next: every polling number of
//! the desktop app is here.
//!
//! The usage endpoint admits about 28-30 requests per account in a trailing
//! hour, as measured for the Python tool (`src/claude_swap/poll_policy.py`).
//! Capacity returns only as old requests age out, so going over the budget
//! costs up to an hour or more without readings. The plan here keeps under it:
//!
//! - The active account is asked every `poll_secs`, never below `MIN_POLL`
//!   (20 an hour). The others are asked every `IDLE_POLL` or slower.
//! - While auto-switch is on and the active account is climbing towards its
//!   switch line, it is asked every `URGENT_POLL`. At most `URGENT_PER_HOUR`
//!   of those are granted per trailing hour: each replaces a third of a normal
//!   interval, so the total stays near 27 an hour.
//! - After a 429 the server's wait is honoured, then the interval starts at
//!   `LIMITED_POLL` and grows with each reading for an hour.
//!
//! The plan outlives the process (`SavedPace`, kept in `desktop-state.json`):
//! a relaunch would otherwise ask for every account at once and forget a
//! 429's wait, and a request sent inside that wait can renew the block.

use crate::{
    oauth::{UsageError, UsageReading},
    settings::Settings,
};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// The shortest "Check every" a user can choose, and the default.
pub const MIN_POLL_SECS: u64 = 180;
pub const MAX_POLL_SECS: u64 = 900;
const MIN_POLL: Duration = Duration::from_secs(MIN_POLL_SECS);
const IDLE_POLL: Duration = Duration::from_secs(300);
const URGENT_POLL: Duration = Duration::from_secs(60);
const URGENT_PER_HOUR: usize = 10;
/// How far under its switch line a window starts to count as close, in points.
const URGENT_BAND: f64 = 15.0;
/// The rise between two readings that counts as climbing, in points.
const RISE: f64 = 1.0;

pub const ERROR_BACKOFF: Duration = Duration::from_secs(180);
const HOUR: Duration = Duration::from_secs(3600);
const LIMITED_POLL: Duration = Duration::from_secs(360);
const LIMITED_POLL_MAX: Duration = Duration::from_secs(1800);
/// The wait after a 429 that names no time, or a shorter one.
const LIMITED_WAIT_SECS: u64 = 300;
/// Long blocks often renew when asked right at their deadline, so a wait
/// longer than `LONG_WAIT_SECS` gets this margin (measurements:
/// `RETRY_AFTER_MARGIN_S` in `src/claude_swap/usage_store.py`).
const LONG_WAIT_SECS: u64 = 600;
const LONG_WAIT_MARGIN_SECS: u64 = 900;
const LIMITED_WAIT_MAX_SECS: u64 = 4500;

/// One account's polling plan.
#[derive(Default)]
pub struct Pace {
    next_due: Option<Instant>,
    fetched_at: Option<Instant>,
    interval: Option<Duration>,
    /// When the wait after the latest 429 ends.
    limited_until: Option<Instant>,
    /// When each urgent interval of the trailing hour was granted.
    urgent: Vec<Instant>,
}

impl Pace {
    pub fn due(&self, now: Instant) -> bool {
        self.next_due.is_none_or(|at| now >= at)
    }

    pub fn fetched_at(&self) -> Option<Instant> {
        self.fetched_at
    }

    /// Inside the wait the server asked for after a 429.
    pub fn limited(&self, now: Instant) -> bool {
        self.limited_until.is_some_and(|t| now < t)
    }

    /// How long until the next request may be sent.
    pub fn due_in(&self, now: Instant) -> Duration {
        self.next_due.map_or(Duration::ZERO, |at| at.saturating_duration_since(now))
    }

    /// Plan the next request after a reading arrived.
    pub fn succeeded(
        &mut self,
        now: Instant,
        before: Option<&UsageReading>,
        reading: &UsageReading,
        active: bool,
        s: &Settings,
    ) {
        let chosen = Duration::from_secs(s.poll_secs).max(MIN_POLL);
        let base = if active { chosen } else { chosen.max(IDLE_POLL) };
        self.urgent.retain(|t| now.duration_since(*t) < HOUR);
        let interval = if self.limited_until.is_some_and(|t| now < t + HOUR) {
            let grown = self.interval.unwrap_or(base).mul_f64(1.5);
            grown.clamp(LIMITED_POLL, LIMITED_POLL_MAX).max(base)
        } else if active
            && s.auto_enabled
            && self.urgent.len() < URGENT_PER_HOUR
            && before.is_some_and(|b| climbing(b, reading, s))
        {
            self.urgent.push(now);
            URGENT_POLL
        } else {
            base
        };
        self.fetched_at = Some(now);
        self.interval = Some(interval);
        self.next_due = Some(now + interval);
    }

    /// Plan the next request after the endpoint gave no reading.
    pub fn failed(&mut self, now: Instant, error: &UsageError) {
        let UsageError::RateLimited(asked) = error else {
            return self.wait(now, ERROR_BACKOFF);
        };
        let wait = Duration::from_secs(limited_wait_secs(*asked));
        self.limited_until = Some(now + wait);
        self.wait(now, wait);
    }

    pub fn wait(&mut self, now: Instant, wait: Duration) {
        self.next_due = Some(now + wait);
    }

    /// Ask again as soon as the budget allows: not during the wait after a
    /// 429, and not within `MIN_POLL` of the last reading.
    pub fn hurry(&mut self, now: Instant) {
        if self.limited_until.is_some_and(|t| now < t) {
            return;
        }
        let earliest = self.fetched_at.map(|t| t + MIN_POLL);
        // `None` sorts first: an account never read is due at once.
        self.next_due = self.next_due.min(earliest);
    }
}

/// A `Pace` in wall-clock milliseconds since the Unix epoch, since an
/// `Instant` means nothing to the next process. Urgent grants are not kept: a
/// relaunch allows at most `URGENT_PER_HOUR` more in that hour.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SavedPace {
    pub next_due_at: Option<i64>,
    pub fetched_at: Option<i64>,
    pub interval_secs: Option<u64>,
    pub limited_until: Option<i64>,
}

impl Pace {
    pub fn save(&self, now: Instant, now_ms: i64) -> SavedPace {
        let ms = |t: Instant| -> i64 {
            match t.checked_duration_since(now) {
                Some(ahead) => now_ms.saturating_add(ahead.as_millis() as i64),
                None => now_ms.saturating_sub(now.duration_since(t).as_millis() as i64),
            }
        };
        SavedPace {
            next_due_at: self.next_due.map(ms),
            fetched_at: self.fetched_at.map(ms),
            interval_secs: self.interval.map(|d| d.as_secs()),
            limited_until: self.limited_until.map(ms),
        }
    }

    pub fn restore(saved: &SavedPace, now: Instant, now_ms: i64) -> Self {
        // A time too far back for this machine's `Instant` (before boot) is
        // also too old to matter, except a fetch time: that one only keeps
        // `hurry` from asking again within `MIN_POLL`, which it would allow.
        let at = |ms: i64| -> Option<Instant> {
            let d = Duration::from_millis(ms.abs_diff(now_ms));
            if ms >= now_ms { now.checked_add(d) } else { now.checked_sub(d) }
        };
        Self {
            next_due: saved.next_due_at.and_then(at),
            fetched_at: saved.fetched_at.and_then(at),
            interval: saved.interval_secs.map(Duration::from_secs),
            limited_until: saved.limited_until.and_then(at),
            urgent: Vec::new(),
        }
    }
}

fn limited_wait_secs(asked: Option<u64>) -> u64 {
    let asked = asked.unwrap_or(0);
    let margin = if asked > LONG_WAIT_SECS { LONG_WAIT_MARGIN_SECS } else { 0 };
    asked.saturating_add(margin).clamp(LIMITED_WAIT_SECS, LIMITED_WAIT_MAX_SECS)
}

/// Whether a window rose into the band just under its own switch line.
fn climbing(before: &UsageReading, after: &UsageReading, s: &Settings) -> bool {
    after.windows.iter().any(|w| {
        let line = if w.key == "five_hour" { s.threshold } else { s.weekly_threshold };
        let old = before.get(&w.key).and_then(|b| b.utilization);
        match (old, w.utilization) {
            (Some(old), Some(new)) => new - old >= RISE && new >= line - URGENT_BAND && new < line,
            _ => false,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oauth::Window;

    fn at(u: f64) -> UsageReading {
        UsageReading {
            windows: vec![Window { key: "five_hour".into(), label: "5h".into(), utilization: Some(u), resets_at: None }],
        }
    }

    fn auto() -> Settings {
        Settings { auto_enabled: true, ..Settings::default() }
    }

    /// The interval planned after going from one reading to the next.
    fn planned(old: f64, new: f64, active: bool, s: &Settings) -> u64 {
        let mut p = Pace::default();
        p.succeeded(Instant::now(), Some(&at(old)), &at(new), active, s);
        p.interval.unwrap().as_secs()
    }

    #[test]
    fn normal_intervals_never_go_below_the_floor() {
        let s = auto();
        assert_eq!(planned(10.0, 20.0, true, &s), 180);
        assert_eq!(planned(10.0, 20.0, false, &s), 300);
        assert_eq!(planned(10.0, 20.0, true, &Settings { poll_secs: 1, ..s.clone() }), 180);
        let slow = Settings { poll_secs: 600, ..s };
        assert_eq!(planned(10.0, 20.0, true, &slow), 600);
        assert_eq!(planned(10.0, 20.0, false, &slow), 600);
    }

    #[test]
    fn checks_faster_only_while_climbing_to_the_line() {
        let s = auto(); // 5-hour line at 90
        assert_eq!(planned(74.0, 76.0, true, &s), 60);
        assert_eq!(planned(76.0, 76.5, true, &s), 180, "not rising");
        assert_eq!(planned(60.0, 70.0, true, &s), 180, "far from the line");
        assert_eq!(planned(89.0, 92.0, true, &s), 180, "already over it");
        assert_eq!(planned(99.0, 80.0, true, &s), 180, "dropped into the band");
        assert_eq!(planned(74.0, 76.0, false, &s), 300, "not the active account");
        assert_eq!(planned(74.0, 76.0, true, &Settings::default()), 180, "auto-switch off");
    }

    #[test]
    fn stays_inside_the_hourly_budget_at_worst() {
        let s = auto();
        let start = Instant::now();
        let mut p = Pace::default();
        let mut sent = Vec::new();
        // Every reading looks like a climb, for four hours.
        for sec in 0..4 * 3600 {
            let now = start + Duration::from_secs(sec);
            p.hurry(now);
            if p.due(now) {
                p.succeeded(now, Some(&at(76.0)), &at(80.0), true, &s);
                sent.push(sec);
            }
        }
        let busiest = sent.iter().map(|a| sent.iter().filter(|b| **b >= *a && **b < a + 3600).count()).max();
        assert!(busiest.unwrap() <= 28, "{busiest:?} requests in one hour");
    }

    #[test]
    fn honours_the_wait_after_a_rate_limit() {
        assert_eq!(limited_wait_secs(None), 300);
        assert_eq!(limited_wait_secs(Some(0)), 300);
        assert_eq!(limited_wait_secs(Some(400)), 400);
        assert_eq!(limited_wait_secs(Some(3600)), 4500);
        assert_eq!(limited_wait_secs(Some(u64::MAX)), 4500);
    }

    #[test]
    fn slows_down_for_an_hour_after_a_rate_limit() {
        let s = auto();
        let mut now = Instant::now();
        let mut p = Pace::default();
        p.failed(now, &UsageError::RateLimited(Some(0)));
        p.hurry(now);
        assert!(!p.due(now + Duration::from_secs(299)), "hurry must not cut the wait short");
        now += Duration::from_secs(300);
        assert!(p.due(now));
        for expected in [360, 540, 810, 1215] {
            p.succeeded(now, Some(&at(76.0)), &at(80.0), true, &s);
            assert_eq!(p.interval.unwrap().as_secs(), expected);
            now += p.interval.unwrap();
        }
        now += HOUR;
        p.succeeded(now, Some(&at(10.0)), &at(10.0), true, &s);
        assert_eq!(p.interval.unwrap().as_secs(), 180);
    }

    #[test]
    fn a_saved_plan_keeps_the_wait_after_a_rate_limit() {
        let now = Instant::now();
        let mut p = Pace::default();
        p.succeeded(now, None, &at(10.0), true, &auto());
        p.failed(now + Duration::from_secs(60), &UsageError::RateLimited(Some(3600)));
        let saved = p.save(now + Duration::from_secs(60), 1_000_000_000);
        assert_eq!(saved.next_due_at, Some(1_000_000_000 + 4_500_000));
        assert_eq!(saved.fetched_at, Some(1_000_000_000 - 60_000));
        // A process started ten minutes later reads it back.
        let later = Instant::now() + Duration::from_secs(600);
        let mut q = Pace::restore(&saved, later, 1_000_600_000);
        q.hurry(later);
        assert!(!q.due(later + Duration::from_secs(3899)), "the 429's wait survives");
        assert!(q.due(later + Duration::from_secs(3900)));
        q.succeeded(later + Duration::from_secs(3900), None, &at(10.0), true, &auto());
        assert_eq!(q.interval.unwrap().as_secs(), 360, "still slowed down after the wait");
    }

    #[test]
    fn hurry_brings_an_idle_account_forward_to_the_floor() {
        let now = Instant::now();
        let mut p = Pace::default();
        p.succeeded(now, None, &at(10.0), false, &auto());
        p.hurry(now);
        assert!(!p.due(now + Duration::from_secs(179)));
        assert!(p.due(now + Duration::from_secs(180)));
    }
}
