//! In-memory process trends. Never persist process names from samples.
use crate::util::{MIB, format_freed};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub protect: bool,
    pub adaptive: bool,
    pub apps: Vec<String>,
    pub exceptions: Vec<String>,
    pub offsets: std::collections::BTreeMap<String, i32>,
}
impl Options {
    pub fn normalize(&mut self) {
        self.apps = crate::config::normalize_excluded_apps(&self.apps);
        self.exceptions = crate::config::normalize_excluded_apps(&self.exceptions);
        self.offsets
            .retain(|id, k| id.len() <= 512 && (-1000..=1000).contains(k) && *k % 100 == 0);
    }
}
#[derive(Default)]
pub struct Dashboard {
    pub top: String,
    pub status: String,
    pub warning: String,
}
pub struct Process {
    pub pid: u32,
    pub name: String,
    pub ws: u64,
    pub private: u64,
}
#[derive(Default)]
pub struct Tracker {
    samples: HashMap<(u32, String), VecDeque<(u64, u64)>>,
    weak: u32,
    until: u64,
}
impl Tracker {
    pub fn outcome(&mut self, now: u64, delta: i64) {
        if delta >= 16 * MIB as i64 {
            self.weak = 0;
            self.until = 0;
            return;
        }
        self.weak = (self.weak + 1).min(5);
        if self.weak >= 2 {
            self.until = now + (300 << (self.weak - 2));
        }
    }
    pub fn blocked(&self, now: u64, adaptive: bool) -> bool {
        adaptive && now < self.until
    }
    pub fn observe(&mut self, now: u64, rows: &mut [Process], dashboard: &mut Dashboard) {
        self.samples
            .retain(|_, v| v.back().is_some_and(|(t, _)| now.saturating_sub(*t) <= 80));
        let mut warning = String::new();
        for row in rows.iter() {
            let points = self.samples.entry((row.pid, row.name.clone())).or_default();
            if points.back().is_none_or(|(t, _)| now >= t + 60) {
                points.push_back((now, row.private));
                if points.len() > 11 {
                    points.pop_front();
                }
            }
            let growth = row.private.saturating_sub(points[0].1);
            if points.len() == 11
                && growth >= 256 * MIB
                && points
                    .iter()
                    .zip(points.iter().skip(1))
                    .filter(|(a, b)| b.1 > a.1)
                    .count()
                    >= 8
            {
                warning = format!("누수 의심 · {}  +{}", row.name, format_freed(growth));
            }
        }
        rows.sort_unstable_by_key(|p| std::cmp::Reverse(p.ws));
        dashboard.top = rows
            .iter()
            .take(10)
            .enumerate()
            .map(|(i, p)| {
                format!(
                    "{:02}   {}   {}   ·   PID {}",
                    i + 1,
                    format_freed(p.ws),
                    p.name.chars().take(24).collect::<String>(),
                    p.pid
                )
            })
            .collect::<Vec<_>>()
            .join("\r\n");
        dashboard.warning = warning;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn day_long_samples_are_bounded_and_steady_usage_does_not_alert() {
        let mut t = Tracker::default();
        let mut d = Dashboard::default();
        let mut rows = [Process {
            pid: 1,
            name: "steady".into(),
            private: 1024 * MIB,
            ws: 100 * MIB,
        }];
        for tick in (0..86400).step_by(5) {
            t.observe(tick, &mut rows, &mut d);
        }
        assert_eq!(t.samples.len(), 1);
        assert_eq!(t.samples.values().next().unwrap().len(), 11);
        assert!(d.warning.is_empty());
    }

    #[test]
    fn bounded_opt_in_backoff() {
        let mut t = Tracker::default();
        t.outcome(0, -1);
        assert!(!t.blocked(1, true));
        t.outcome(60, 0);
        assert!(t.blocked(359, true));
        assert!(!t.blocked(359, false));
        assert!(!t.blocked(360, true));
        t.outcome(400, 0);
        assert!(t.blocked(999, true));
        t.outcome(500, 64 * MIB as i64);
        assert!(!t.blocked(501, true));
    }
    #[test]
    fn growth_requires_history_and_expires() {
        let mut t = Tracker::default();
        let mut d = Dashboard::default();
        for i in 0..=10 {
            t.observe(
                i * 60,
                &mut [Process {
                    pid: 1,
                    name: "test".into(),
                    ws: 0,
                    private: i * 30 * MIB,
                }],
                &mut d,
            );
            assert_eq!(d.warning.is_empty(), i < 10);
        }
        t.observe(720, &mut [], &mut d);
        assert!(d.warning.is_empty());
        assert!(t.samples.is_empty());
    }
}
