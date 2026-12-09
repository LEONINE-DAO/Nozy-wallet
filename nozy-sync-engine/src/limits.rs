//! Caps for public `GetBlockRange` so one client cannot pull the whole chain in one call.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub struct RangeGuard {
    max_span: u64,
    rpm: u32,
    hits: Mutex<HashMap<String, VecDeque<Instant>>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardDeny {
    Span { span: u64, max: u64 },
    Rate { rpm: u32 },
}

impl std::fmt::Display for GuardDeny {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GuardDeny::Span { span, max } => {
                write!(f, "GetBlockRange span {span} exceeds max {max}")
            }
            GuardDeny::Rate { rpm } => {
                write!(f, "GetBlockRange rate limit {rpm}/min for this peer")
            }
        }
    }
}

impl RangeGuard {
    pub fn new(max_span: u64, rpm: u32) -> Self {
        Self {
            max_span,
            rpm,
            hits: Mutex::new(HashMap::new()),
        }
    }

    /// `max_span == 0` and `rpm == 0` allow every call (local default).
    pub fn check(&self, client: &str, start: u64, end: u64) -> Result<(), GuardDeny> {
        let span = end.saturating_sub(start).saturating_add(1);
        if self.max_span > 0 && span > self.max_span {
            return Err(GuardDeny::Span {
                span,
                max: self.max_span,
            });
        }
        if self.rpm == 0 {
            return Ok(());
        }
        let mut map = self.hits.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let window = Duration::from_secs(60);
        if map.len() > 10_000 {
            map.retain(|_, q| q.back().is_some_and(|t| now.duration_since(*t) < window));
        }
        let q = map.entry(client.to_string()).or_default();
        while q.front().is_some_and(|t| now.duration_since(*t) >= window) {
            q.pop_front();
        }
        if q.len() as u32 >= self.rpm {
            return Err(GuardDeny::Rate { rpm: self.rpm });
        }
        q.push_back(now);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlimited_when_caps_are_zero() {
        let g = RangeGuard::new(0, 0);
        assert!(g.check("a", 1, 1_000_000).is_ok());
    }

    #[test]
    fn span_cap_rejects_wide_ranges() {
        let g = RangeGuard::new(2000, 0);
        assert!(g.check("a", 100, 2099).is_ok());
        assert_eq!(
            g.check("a", 100, 2100).unwrap_err(),
            GuardDeny::Span {
                span: 2001,
                max: 2000
            }
        );
    }

    #[test]
    fn rpm_counts_per_peer() {
        let g = RangeGuard::new(0, 2);
        assert!(g.check("a", 1, 1).is_ok());
        assert!(g.check("a", 2, 2).is_ok());
        assert_eq!(g.check("a", 3, 3).unwrap_err(), GuardDeny::Rate { rpm: 2 });
        assert!(g.check("b", 3, 3).is_ok());
    }
}
