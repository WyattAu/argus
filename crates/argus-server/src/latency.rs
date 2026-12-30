//! Request latency capture at the dispatch site and the committed SLO
//! read side, over the estate obs plane (ADR-0027).
//!
//! The axum middleware ([`record`]) wraps the `/api` router in
//! [`crate::api::router`]: every request's wall-clock handler time is
//! pushed as an [`obs_sample::Sample`] (epoch ns, milliseconds) into a
//! fixed-capacity [`obs_sample::SampleRing`] on [`AppState::latency`].
//! The read side replays the ring through [`obs_window::violation_reads`]
//! minute buckets and evaluates the committed latency SLO with
//! [`obs_slo::budget_read`] and [`obs_slo::burn_read`] — the same
//! budget/burn formalism eventbusd's tracker read side uses.
//!
//! Evidence class: `recorded`. The rings and the read side do no I/O and
//! never panic on degenerate input (L-1: zero-volume buckets yield no
//! row).

use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;
use obs_sample::{Sample, SampleRing};
use obs_slo::{budget_read, burn_read, BudgetRead, BurnRead, Slo, WindowRead};
use obs_window::{violation_reads, BucketSpan};
use serde_json::json;

use crate::state::AppState;

/// Ring capacity: the newest 4096 request samples (128 KiB in `AppState`).
const RING_CAPACITY: usize = 4096;

/// Committed latency budget: a request is "bad" when its handler time
/// strictly exceeds 250 ms (the SLO indicator).
const THRESHOLD_MS: f64 = 250.0;

/// Committed SLO target: 99.9% of requests within the budget.
const SLO_TARGET: f64 = 0.999;

/// Bucket width for the read side: one minute, in nanoseconds.
const MINUTE_NS: u64 = 60_000_000_000;

/// Latency capture state: one ring for the whole `/api` surface.
pub struct Latency {
    ring: Mutex<SampleRing<RING_CAPACITY>>,
}

/// One minute-window SLO row: the budget state plus the burn rate.
#[derive(Clone, Copy, Debug)]
pub struct SloRow {
    /// Inclusive window start (epoch ns).
    pub start_ns: u64,
    /// Requests recorded in the window.
    pub total: usize,
    /// Requests over the latency budget.
    pub bad: usize,
    /// Error-budget state under the committed target.
    pub budget: BudgetRead,
    /// Burn rate under the committed target.
    pub burn: BurnRead,
}

impl Latency {
    /// Empty capture state.
    #[must_use]
    pub fn new() -> Self {
        Self {
            ring: Mutex::new(SampleRing::new()),
        }
    }

    /// Records one request's handler time in milliseconds at the current
    /// wall clock. Oldest samples evict once the ring is full; a poisoned
    /// lock drops the sample rather than panic.
    pub fn record(&self, value_ms: f64) {
        let ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
        if let Ok(mut ring) = self.ring.lock() {
            ring.push(Sample::new(ns, value_ms));
        }
    }

    /// Snapshot of the recorded samples (oldest first).
    fn samples(&self) -> Vec<Sample> {
        self.ring
            .lock()
            .map_or_else(|_| Vec::new(), |ring| ring.iter().copied().collect())
    }

    /// The committed SLO read side: one [`SloRow`] per minute bucket that
    /// held requests, in chronological order. Buckets below the
    /// disclosure minimum are still reported — their tier travels with
    /// the row (`obs_sample::DISCLOSURE_MIN_SAMPLES`), never dropped.
    #[must_use]
    pub fn slo_rows(&self) -> Vec<SloRow> {
        let samples = self.samples();
        let span = BucketSpan::new(MINUTE_NS);
        let slo = Slo::new(SLO_TARGET);
        violation_reads(samples.iter(), span, THRESHOLD_MS)
            .iter()
            .map(|vr| {
                let window = WindowRead::from_violation(vr, span);
                SloRow {
                    start_ns: window.start_ns,
                    total: window.total,
                    bad: window.bad,
                    budget: budget_read(window, slo),
                    burn: burn_read(window, slo),
                }
            })
            .collect()
    }

    /// The SLO rows as the JSON shape consumers read: window bounds,
    /// volume, violations, budget state, burn rate.
    #[must_use]
    pub fn slo_report(&self) -> serde_json::Value {
        let rows: Vec<serde_json::Value> = self
            .slo_rows()
            .iter()
            .map(|row| {
                json!({
                    "start_ns": row.start_ns,
                    "total": row.total,
                    "bad": row.bad,
                    "budget_exhausted": row.budget.exhausted,
                    "consumed_fraction": row.budget.consumed_fraction,
                    "burn": row.burn.burn,
                })
            })
            .collect();
        json!({
            "threshold_ms": THRESHOLD_MS,
            "target": SLO_TARGET,
            "rows": rows,
        })
    }
}

impl Default for Latency {
    fn default() -> Self {
        Self::new()
    }
}

/// Dispatch-site middleware: measures the handler's wall-clock time and
/// records it as a latency sample. Mounted over the `/api` routes in
/// [`crate::api::router`]; the health probes are excluded.
pub async fn record(State(state): State<Arc<AppState>>, request: Request, next: Next) -> Response {
    let start = Instant::now();
    let response = next.run(request).await;
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    state.latency.record(ms);
    response
}

#[cfg(test)]
mod tests {
    #![allow(clippy::indexing_slicing)] // tests read the single committed bucket by index

    use super::*;

    /// Synthetic samples: the first `bad` values violate the threshold,
    /// the rest sit well under it.
    fn ring_samples(count: usize, bad: usize) -> Vec<Sample> {
        (0..count)
            .map(|i| {
                let ns = u64::try_from(i).unwrap_or(0) * 1000;
                if i < bad {
                    Sample::new(ns, THRESHOLD_MS * 2.0)
                } else {
                    Sample::new(ns, 5.0)
                }
            })
            .collect()
    }

    /// The committed budget semantics: one violating request in 2000 is
    /// inside the 99.9% target; one in 1000 is exactly at the target
    /// (spent, not overspent); one in 500 exhausts it.
    #[test]
    fn committed_budget_matches_obs_slo_semantics() {
        let span = BucketSpan::new(MINUTE_NS);
        let slo = Slo::new(SLO_TARGET);
        let eval = |samples: &[Sample]| {
            let vr = &violation_reads(samples.iter(), span, THRESHOLD_MS)[0];
            budget_read(WindowRead::from_violation(vr, span), slo)
        };

        assert!(!eval(&ring_samples(2000, 1)).exhausted);
        let at_target = eval(&ring_samples(1000, 1));
        assert!(
            !at_target.exhausted,
            "budget at zero remaining is spent, not overspent"
        );
        // Tolerated comparison: f64 target arithmetic carries ~1 ulp.
        assert!(
            at_target.remaining_bad.abs() < 1e-9,
            "remaining budget should be zero, got {}",
            at_target.remaining_bad
        );
        assert!(eval(&ring_samples(500, 1)).exhausted);
    }

    /// The value exactly at the threshold does not violate (strictly
    /// greater comparison).
    #[test]
    fn threshold_violation_is_strict() {
        let span = BucketSpan::new(MINUTE_NS);
        let slo = Slo::new(SLO_TARGET);
        let boundary = ring_samples(200, 0)
            .into_iter()
            .map(|s| Sample::new(s.ns(), THRESHOLD_MS))
            .collect::<Vec<_>>();
        let vr = &violation_reads(boundary.iter(), span, THRESHOLD_MS)[0];
        let window = WindowRead::from_violation(vr, span);
        assert_eq!((window.total, window.bad), (200, 0));
        assert!(!budget_read(window, slo).exhausted);
    }

    /// The default state yields no rows (L-1: nothing recorded, nothing
    /// presented).
    #[test]
    fn empty_state_yields_no_rows() {
        assert!(Latency::new().slo_rows().is_empty());
        assert_eq!(
            Latency::new().slo_report()["rows"]
                .as_array()
                .map_or(0, Vec::len),
            0
        );
    }

    /// Recording lands in the ring and the read side sees the exact
    /// counts back (L-9).
    #[test]
    fn recorded_samples_round_trip_through_the_slo_read() {
        let latency = Latency::new();
        latency.record(5.0);
        latency.record(THRESHOLD_MS + 1.0);
        let rows = latency.slo_rows();
        assert_eq!(rows.len(), 1, "both records land in the same minute bucket");
        assert_eq!(rows[0].total, 2);
        assert_eq!(rows[0].bad, 1);
        assert!(
            rows[0].budget.exhausted,
            "1 bad of 2 at a 99.9% target overspends"
        );
        let burn = rows[0].burn.burn.unwrap_or(0.0);
        assert!(
            (burn - 500.0).abs() < 1e-6,
            "burn should be 500x (1 bad of 2 at a 99.9% target), got {burn}"
        );

        let report = latency.slo_report();
        assert_eq!(report["rows"][0]["bad"], 1);
        assert_eq!(report["threshold_ms"], THRESHOLD_MS);
    }
}
