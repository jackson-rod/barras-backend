//! The template's metrics (BAR-6 spec §4.3), registered in the registry the composition root hands
//! in: nothing is global. Every label takes a value from code alone: a provider's name or an
//! outcome.

use std::time::{Duration, Instant};

use prometheus::{
    Histogram, HistogramOpts, HistogramVec, IntCounter, IntCounterVec, Opts, Registry,
};

use crate::error::ProviderError;

/// The edges of the histogram of the attempts' durations, in seconds: from a cached answer to the
/// default request timeout, 10 seconds, and past it for a provider that sets a longer one.
const DURATION_BUCKETS: [f64; 10] = [0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0];

/// The metrics of every provider, registered once and shared: `provider_requests_total`, by
/// provider and outcome, and `provider_request_seconds`, by provider. Each attempt counts as a
/// request, so a request made again shows its failed attempts too.
#[derive(Debug, Clone)]
pub struct ProviderMetrics {
    requests: IntCounterVec,
    durations: HistogramVec,
}

impl ProviderMetrics {
    /// Registers the families in `registry`, which refuses a name it holds already.
    pub fn register(registry: &Registry) -> Result<Self, prometheus::Error> {
        let requests = IntCounterVec::new(
            Opts::new(
                "provider_requests_total",
                "Attempts at a request to each provider, by outcome: succeeded, timeout, \
                 unavailable, rate_limited, rejected or unexpected_response.",
            ),
            &["provider", "outcome"],
        )?;
        let durations = HistogramVec::new(
            HistogramOpts::new(
                "provider_request_seconds",
                "Time from the start of each attempt at a request to a provider to its end, the \
                 body read, in seconds.",
            )
            .buckets(DURATION_BUCKETS.to_vec()),
            &["provider"],
        )?;
        registry.register(Box::new(requests.clone()))?;
        registry.register(Box::new(durations.clone()))?;
        Ok(Self {
            requests,
            durations,
        })
    }

    /// The series of the provider `provider`, each made now, so that it reads zero until it moves.
    pub(crate) fn of(&self, provider: &'static str) -> Result<Series, prometheus::Error> {
        let outcome = |outcome| {
            self.requests
                .get_metric_with_label_values(&[provider, outcome])
        };
        Ok(Series {
            succeeded: outcome("succeeded")?,
            timeout: outcome("timeout")?,
            unavailable: outcome("unavailable")?,
            rate_limited: outcome("rate_limited")?,
            rejected: outcome("rejected")?,
            unexpected_response: outcome("unexpected_response")?,
            duration: self.durations.get_metric_with_label_values(&[provider])?,
        })
    }
}

/// The series of one provider.
#[derive(Debug, Clone)]
pub(crate) struct Series {
    succeeded: IntCounter,
    timeout: IntCounter,
    unavailable: IntCounter,
    rate_limited: IntCounter,
    rejected: IntCounter,
    unexpected_response: IntCounter,
    duration: Histogram,
}

impl Series {
    /// Runs `attempt`, and counts and times it.
    pub(crate) async fn time<T>(
        &self,
        attempt: impl Future<Output = Result<T, ProviderError>>,
    ) -> Result<T, ProviderError> {
        let started = Instant::now();
        let result = attempt.await;
        self.observe(result.as_ref().err(), started.elapsed());
        result
    }

    /// Counts and times an attempt that took `took` and failed with `failure`, or succeeded.
    fn observe(&self, failure: Option<&ProviderError>, took: Duration) {
        let outcome = match failure {
            None => &self.succeeded,
            Some(ProviderError::Timeout(_)) => &self.timeout,
            Some(ProviderError::Unavailable(_)) => &self.unavailable,
            Some(ProviderError::RateLimited { .. }) => &self.rate_limited,
            Some(ProviderError::Rejected { .. }) => &self.rejected,
            Some(ProviderError::UnexpectedResponse(_)) => &self.unexpected_response,
            // Refused before it was sent: no attempt, so nothing to count.
            Some(ProviderError::InsecureOrigin) => return,
        };
        self.duration.observe(took.as_secs_f64());
        outcome.inc();
    }
}

#[cfg(test)]
mod tests {
    use prometheus::{Encoder as _, TextEncoder};

    use super::*;
    use crate::error::{Cause, Kind};

    /// The count of `provider_requests_total` for the provider `sample` and `outcome`, as the
    /// text format writes it.
    fn requests(registry: &Registry, outcome: &str) -> Option<String> {
        let mut text = Vec::new();
        TextEncoder::new()
            .encode(&registry.gather(), &mut text)
            .unwrap();
        let series =
            format!("provider_requests_total{{outcome=\"{outcome}\",provider=\"sample\"}} ");
        String::from_utf8(text)
            .unwrap()
            .lines()
            .find_map(|line| line.strip_prefix(&series).map(str::to_owned))
    }

    #[test]
    fn a_provider_s_series_read_zero_until_an_attempt_moves_one() {
        let registry = Registry::new();
        let metrics = ProviderMetrics::register(&registry).unwrap();

        metrics.of("sample").unwrap();

        for outcome in [
            "succeeded",
            "timeout",
            "unavailable",
            "rate_limited",
            "rejected",
            "unexpected_response",
        ] {
            assert_eq!(
                requests(&registry, outcome).as_deref(),
                Some("0"),
                "{outcome}"
            );
        }
    }

    #[test]
    fn each_attempt_counts_under_its_outcome_and_is_timed() {
        let registry = Registry::new();
        let metrics = ProviderMetrics::register(&registry).unwrap();
        let series = metrics.of("sample").unwrap();

        series.observe(None, Duration::from_millis(30));
        series.observe(
            Some(&ProviderError::Timeout(Cause::new(Kind::NoAnswerWithin(
                Duration::from_secs(10),
            )))),
            Duration::from_secs(10),
        );
        series.observe(
            Some(&ProviderError::Unavailable(Cause::new(
                Kind::ConnectionFailed,
            ))),
            Duration::from_millis(1),
        );
        series.observe(
            Some(&ProviderError::RateLimited { retry_after: None }),
            Duration::from_millis(1),
        );
        series.observe(
            Some(&ProviderError::Rejected { status: 404 }),
            Duration::from_millis(1),
        );
        series.observe(
            Some(&ProviderError::UnexpectedResponse(Cause::new(
                Kind::CutShort,
            ))),
            Duration::from_millis(1),
        );
        series.observe(None, Duration::from_millis(30));

        assert_eq!(requests(&registry, "succeeded").as_deref(), Some("2"));
        for outcome in [
            "timeout",
            "unavailable",
            "rate_limited",
            "rejected",
            "unexpected_response",
        ] {
            assert_eq!(
                requests(&registry, outcome).as_deref(),
                Some("1"),
                "{outcome}"
            );
        }
        let durations = metrics.durations.with_label_values(&["sample"]);
        assert_eq!(durations.get_sample_count(), 7);
    }

    #[test]
    fn a_request_refused_before_it_was_sent_counts_nothing() {
        let registry = Registry::new();
        let metrics = ProviderMetrics::register(&registry).unwrap();
        let series = metrics.of("sample").unwrap();

        series.observe(Some(&ProviderError::InsecureOrigin), Duration::ZERO);

        for outcome in [
            "succeeded",
            "timeout",
            "unavailable",
            "rate_limited",
            "rejected",
            "unexpected_response",
        ] {
            assert_eq!(
                requests(&registry, outcome).as_deref(),
                Some("0"),
                "{outcome}"
            );
        }
        let durations = metrics.durations.with_label_values(&["sample"]);
        assert_eq!(durations.get_sample_count(), 0);
    }

    #[test]
    fn the_families_register_once_in_a_registry() {
        let registry = Registry::new();
        ProviderMetrics::register(&registry).unwrap();

        assert!(ProviderMetrics::register(&registry).is_err());
    }
}
