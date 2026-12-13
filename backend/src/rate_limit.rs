//! Per-person rate limits on the expensive routes: live Windchill calls
//! (search, resolve, sync, pull preview) and spreadsheet imports (preview,
//! dry run, commit). One token bucket per person per kind, kept in memory.
//!
//! `main` reads the limits from the environment and adds them to the router
//! as an `Extension`; a router without one (tests, the seeder) has no limits.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use axum::Extension;
use uuid::Uuid;

use crate::error::{AppError, AppResult};

/// What a request counts against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Windchill,
    Import,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Windchill => "Windchill requests",
            Kind::Import => "spreadsheet uploads",
        }
    }
}

/// Default requests per person per minute.
pub const DEFAULT_WINDCHILL_PER_MINUTE: u32 = 60;
pub const DEFAULT_IMPORTS_PER_MINUTE: u32 = 30;

/// Past this many tracked buckets, full (idle) ones are dropped.
const PRUNE_AT: usize = 10_000;

#[derive(Clone)]
pub struct RateLimits {
    inner: Arc<Inner>,
}

struct Inner {
    windchill_per_minute: u32,
    imports_per_minute: u32,
    buckets: Mutex<HashMap<(Kind, Uuid), Bucket>>,
}

struct Bucket {
    tokens: f64,
    at: Instant,
}

impl RateLimits {
    /// `0` turns that limit off.
    pub fn new(windchill_per_minute: u32, imports_per_minute: u32) -> Self {
        RateLimits {
            inner: Arc::new(Inner {
                windchill_per_minute,
                imports_per_minute,
                buckets: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// `RATE_LIMIT_WINDCHILL_PER_MINUTE` and `RATE_LIMIT_IMPORTS_PER_MINUTE`
    /// (whole numbers, 0 = off); unset or empty = the defaults. Anything else
    /// stops startup, so a typo can't silently turn a limit off.
    pub fn from_env() -> anyhow::Result<Self> {
        Ok(Self::new(
            read_env(
                "RATE_LIMIT_WINDCHILL_PER_MINUTE",
                DEFAULT_WINDCHILL_PER_MINUTE,
            )?,
            read_env("RATE_LIMIT_IMPORTS_PER_MINUTE", DEFAULT_IMPORTS_PER_MINUTE)?,
        ))
    }

    pub fn windchill_per_minute(&self) -> u32 {
        self.inner.windchill_per_minute
    }

    pub fn imports_per_minute(&self) -> u32 {
        self.inner.imports_per_minute
    }

    /// Takes one request from the person's bucket, or refuses with 429
    /// `RATE_LIMITED` and how many seconds until the next one is allowed.
    pub fn check(&self, kind: Kind, person: Uuid) -> AppResult<()> {
        let per_minute = match kind {
            Kind::Windchill => self.inner.windchill_per_minute,
            Kind::Import => self.inner.imports_per_minute,
        };
        if per_minute == 0 {
            return Ok(());
        }
        self.take(kind, person, per_minute, Instant::now())
    }

    fn take(&self, kind: Kind, person: Uuid, per_minute: u32, now: Instant) -> AppResult<()> {
        let capacity = f64::from(per_minute);
        let per_second = capacity / 60.0;
        let mut buckets = self
            .inner
            .buckets
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if buckets.len() >= PRUNE_AT {
            buckets.retain(|_, b| {
                b.tokens + now.duration_since(b.at).as_secs_f64() * per_second < capacity
            });
        }
        let bucket = buckets.entry((kind, person)).or_insert(Bucket {
            tokens: capacity,
            at: now,
        });
        let refilled = bucket.tokens + now.duration_since(bucket.at).as_secs_f64() * per_second;
        bucket.tokens = refilled.min(capacity);
        bucket.at = now;
        if bucket.tokens >= 1.0 {
            bucket.tokens -= 1.0;
            return Ok(());
        }
        let wait = ((1.0 - bucket.tokens) / per_second).ceil().max(1.0) as u64;
        Err(AppError::RateLimited {
            message: format!(
                "Too many {} (limit {} a minute per person). Try again in {} s.",
                kind.label(),
                per_minute,
                wait
            ),
            retry_after_secs: wait,
        })
    }
}

/// For handlers: checks the router's limits if it has any.
pub fn check(limits: &Option<Extension<RateLimits>>, kind: Kind, person: Uuid) -> AppResult<()> {
    match limits {
        Some(Extension(limits)) => limits.check(kind, person),
        None => Ok(()),
    }
}

fn read_env(name: &str, default: u32) -> anyhow::Result<u32> {
    match std::env::var(name) {
        Ok(v) if v.trim().is_empty() => Ok(default),
        Ok(v) => v.trim().parse::<u32>().map_err(|_| {
            anyhow::anyhow!(
                "{name} must be a whole number of requests a minute (0 = off), got {v:?}"
            )
        }),
        Err(_) => Ok(default),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn refuses_past_the_limit_then_refills() {
        let limits = RateLimits::new(3, 0);
        let person = Uuid::now_v7();
        let other = Uuid::now_v7();
        let t0 = Instant::now();
        for _ in 0..3 {
            limits.take(Kind::Windchill, person, 3, t0).unwrap();
        }
        let err = limits.take(Kind::Windchill, person, 3, t0).unwrap_err();
        match err {
            AppError::RateLimited {
                retry_after_secs, ..
            } => assert_eq!(retry_after_secs, 20),
            other => panic!("expected RateLimited, got {other:?}"),
        }
        // Someone else has their own bucket; imports are off (0).
        limits.take(Kind::Windchill, other, 3, t0).unwrap();
        for _ in 0..100 {
            limits.check(Kind::Import, person).unwrap();
        }
        // 20 s later one more request is allowed, but not two.
        let later = t0 + Duration::from_secs(20);
        limits.take(Kind::Windchill, person, 3, later).unwrap();
        assert!(limits.take(Kind::Windchill, person, 3, later).is_err());
    }
}
