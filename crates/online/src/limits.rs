//! GGG's rate limits as its answers give them (`X-Rate-Limit-*`,
//! `Retry-After`), and waiting after answers that were errors: a port of
//! `Classes/TradeQueryRateLimiter.lua`'s rules for one request at a time.
//!
//! An answer names its policy and, per rule (`ip`, `client`, `account`),
//! the limits and the state as `hits:period:restriction` lists. Hits from
//! elsewhere (the browser, another tool) count too, so the state counts,
//! not only our own requests.

use crate::http::Answer;
use std::collections::BTreeMap;

/// Left free of each limit, for the user's own visits to the site
const MARGIN: u64 = 1;
/// A wait is never longer, whatever a header says
const LONGEST: i64 = 24 * 3600;
/// The wait after an answer that was an error, doubled for each more in a
/// row up to [`LONGEST_BACK_OFF`]: errors count against the user
const REFUSED: i64 = 60;
/// ... and after no answer, or a server's own failure
const FAILED: i64 = 15;
const LONGEST_BACK_OFF: i64 = 3600;

/// A limit with its state when last seen
#[derive(Clone, Debug, PartialEq)]
struct Bucket {
    /// How many requests a period takes
    limit: u64,
    /// In seconds
    period: i64,
    hits: u64,
}

#[derive(Clone, Debug, Default)]
struct Policy {
    buckets: Vec<Bucket>,
    /// When its state was given
    seen: i64,
    /// No request before this
    until: i64,
    /// When our requests under it were sent, oldest first
    sent: Vec<i64>,
}

/// When which request may be sent
#[derive(Clone, Debug, Default)]
pub struct Limits {
    policies: BTreeMap<String, Policy>,
    /// The policy an endpoint's last answer named
    named: BTreeMap<String, String>,
    /// Errors in a row, and no request at all before `until`
    errors: u32,
    until: i64,
}

/// `hits:period:restriction`, comma-separated; parts that aren't are left out
fn triples(s: &str) -> Vec<(u64, i64, i64)> {
    s.split(',')
        .filter_map(|t| {
            let mut n = t.trim().split(':').map(|n| n.trim().parse::<u32>().ok());
            let (a, b, c) = (n.next()??, n.next()??, n.next()??);
            n.next().is_none().then_some((a.into(), b.into(), c.into()))
        })
        .collect()
}

impl Policy {
    /// Until when requests must wait: 0 for now
    fn next(&self, now: i64) -> i64 {
        let mut at = self.until;
        for b in &self.buckets {
            let allowed = b.limit.saturating_sub(MARGIN).max(1);
            // The state's period is over: none of its hits count any more.
            // A second more, as our clock has whole seconds
            let over = self.seen + b.period + 1;
            if b.hits < allowed || over <= now {
                continue;
            }
            // Our own requests leave the period one by one; hits from
            // elsewhere at an unknown time, by its end at the latest
            let ours: Vec<i64> = self
                .sent
                .iter()
                .copied()
                .filter(|t| *t + b.period + 1 > self.seen)
                .collect();
            let excess = (b.hits - allowed) as usize;
            at = at.max(match ours.get(excess) {
                Some(t) if ours.len() as u64 >= b.hits => t + b.period + 1,
                _ => over,
            });
        }
        at
    }
}

impl Limits {
    /// How many seconds a request to `endpoint` must wait; `None` if it
    /// may be sent now
    pub fn wait(&self, endpoint: &str, now: i64) -> Option<i64> {
        let policy = self.named.get(endpoint).and_then(|p| self.policies.get(p));
        let at = self.until.max(policy.map_or(0, |p| p.next(now)));
        (at > now).then(|| (at - now).min(LONGEST))
    }

    /// Takes note of the answer to a request to `endpoint` sent at `sent`;
    /// `None` when there was none
    pub fn answered(&mut self, endpoint: &str, answer: Option<&Answer>, sent: i64, now: i64) {
        let status = answer.map_or(0, |a| a.status);
        // 404 is an answer about a thing that isn't there, but counts
        // against the user like every 4xx
        let first = match status {
            200..=399 => None,
            400..=499 => Some(REFUSED),
            _ => Some(FAILED),
        };
        match first {
            None => self.errors = 0,
            Some(s) => {
                let wait = s.saturating_mul(1 << self.errors.min(10));
                self.errors += 1;
                self.until = self.until.max(now + wait.min(LONGEST_BACK_OFF));
            }
        }
        let Some(a) = answer else { return };
        let retry = a
            .header("retry-after")
            .and_then(|s| s.trim().parse::<i64>().ok())
            .map(|s| now + s.clamp(0, LONGEST) + 1);
        let Some(name) = a.header("x-rate-limit-policy") else {
            // Not said what it is for: for everything
            self.until = self.until.max(retry.unwrap_or(0));
            return;
        };
        self.named.insert(endpoint.into(), name.into());
        let p = self.policies.entry(name.into()).or_default();
        p.sent.push(sent);
        p.seen = now;
        p.until = p.until.max(retry.unwrap_or(0));
        p.buckets.clear();
        for rule in a
            .header("x-rate-limit-rules")
            .unwrap_or_default()
            .split(',')
        {
            let rule = format!("x-rate-limit-{}", rule.trim().to_ascii_lowercase());
            let state = triples(a.header(&format!("{rule}-state")).unwrap_or_default());
            for (limit, period, _) in triples(a.header(&rule).unwrap_or_default()) {
                let of = state.iter().find(|(_, p, _)| *p == period);
                let (hits, restricted) = of.map_or((0, 0), |(h, _, r)| (*h, *r));
                if restricted > 0 {
                    p.until = p.until.max(now + restricted.min(LONGEST) + 1);
                }
                p.buckets.push(Bucket {
                    limit,
                    period,
                    hits,
                });
            }
        }
        let longest = p.buckets.iter().map(|b| b.period).max().unwrap_or(0);
        p.sent.retain(|t| *t + longest + 1 > now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(status: u16, headers: &[(&str, &str)]) -> Answer {
        Answer {
            status,
            headers: headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            body: Vec::new(),
        }
    }

    fn state<'a>(limits: &'a str, state: &'a str) -> Vec<(&'a str, &'a str)> {
        vec![
            ("x-rate-limit-policy", "p"),
            ("x-rate-limit-rules", "Ip"),
            ("x-rate-limit-ip", limits),
            ("x-rate-limit-ip-state", state),
        ]
    }

    #[test]
    fn requests_wait_for_their_own_to_leave_the_period() {
        let mut l = Limits::default();
        assert_eq!(l.wait("a", 1000), None);
        // 3 in 10 seconds, one of them left free
        l.answered(
            "a",
            Some(&answer(200, &state("3:10:60", "1:10:0"))),
            1000,
            1000,
        );
        assert_eq!(l.wait("a", 1001), None);
        l.answered(
            "a",
            Some(&answer(200, &state("3:10:60", "2:10:0"))),
            1004,
            1004,
        );
        assert_eq!(l.wait("a", 1005), Some(6));
        assert_eq!(l.wait("a", 1011), None);
        // Another endpoint, whose policy isn't known yet
        assert_eq!(l.wait("b", 1005), None);
    }

    #[test]
    fn hits_from_elsewhere_count() {
        let mut l = Limits::default();
        l.answered(
            "a",
            Some(&answer(
                200,
                &state("30:60:60,100:300:600", "29:60:0,40:300:0"),
            )),
            1000,
            1000,
        );
        assert_eq!(l.wait("a", 1000), Some(61));
        assert_eq!(l.wait("a", 1061), None);
    }

    #[test]
    fn restrictions_and_retry_after_are_kept() {
        let mut l = Limits::default();
        let mut h = state("10:5:10", "11:5:10");
        h.push(("retry-after", "90"));
        l.answered("a", Some(&answer(429, &h)), 1000, 1000);
        assert_eq!(l.wait("a", 1000), Some(91));
        // The error holds everything else back too
        assert_eq!(l.wait("b", 1000), Some(60));
        // Without a policy it is for everything
        let mut l = Limits::default();
        l.answered(
            "a",
            Some(&answer(503, &[("retry-after", "120")])),
            1000,
            1000,
        );
        assert_eq!(l.wait("b", 1000), Some(121));
    }

    #[test]
    fn errors_in_a_row_wait_longer() {
        let mut l = Limits::default();
        let mut waits = Vec::new();
        for _ in 0..8 {
            l.answered("a", Some(&answer(403, &[])), 0, 0);
            waits.push(l.wait("a", 0).unwrap());
        }
        assert_eq!(waits, [60, 120, 240, 480, 960, 1920, 3600, 3600]);
        l.answered("a", Some(&answer(200, &[])), 4000, 4000);
        l.answered("a", None, 4000, 4000);
        assert_eq!(l.wait("a", 4000), Some(15));
    }

    #[test]
    fn broken_headers_are_no_limit_and_no_panic() {
        let mut l = Limits::default();
        for bad in ["", "x", "1:2", "1:2:3:4", "-1:5:5", "99999999999:1:1", ",,"] {
            l.answered("a", Some(&answer(200, &state(bad, bad))), 0, 0);
            assert_eq!(l.wait("a", 0), None, "{bad}");
        }
        let big = u32::MAX.to_string();
        let big = format!("{big}:{big}:{big}");
        l.answered("a", Some(&answer(200, &state(&big, &big))), 0, 0);
        assert_eq!(l.wait("a", 0), Some(LONGEST));
    }
}
