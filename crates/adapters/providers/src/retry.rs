//! The attempts at a request (BAR-6 spec §4.3): at most three in all, unless its client's settings
//! say otherwise, made again after a timeout,
//! a connection error, a 5xx or a 429, each after a wait of full jitter from 250 ms; a 429's
//! `Retry-After` is waited for, up to a cap. A request that must not reach the provider twice, a
//! POST's, is made again only when the provider cannot have taken it (BAR-97 spec §3.16).

use std::fmt;
use std::future::Future;
use std::time::Duration;

use tokio::time::Instant;
use uuid::Uuid;

use crate::error::{Kind, ProviderError};

/// The attempts at one request, the first included, of a client that does not set its own.
pub(crate) const ATTEMPTS: u32 = 3;

/// The longest wait before the first retry; it doubles for each retry after it.
const FIRST_BACKOFF: Duration = Duration::from_millis(250);

/// The longest `Retry-After` waited for, by a client that does not set its own. A longer one goes back to the caller at once, since a
/// job's own retries come a minute later or more: waiting here would only hold its run.
pub(crate) const LONGEST_RETRY_AFTER: Duration = Duration::from_secs(30);

/// The bits of a UUID v4's second half that its variant leaves random.
const RANDOM_BITS: u64 = u64::MAX >> 2;

/// Which failed attempts at a request may be made again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Retry {
    /// Every failure that another attempt could mend: a timeout, a connection error, a 5xx or a
    /// 429. An attempt that timed out or broke off may have reached the provider, so only a
    /// request that is harmless twice takes it: a GET, or an email, whose every attempt sends the
    /// same bytes with the same `Message-ID`, so that at worst it arrives twice.
    Always,
    /// Only a failure after which the provider cannot have taken the request: a connection that
    /// could not be opened, within its timeout or at all, a 5xx or a 429. An answer that did not
    /// come in time, or an exchange that broke off once the connection was open, goes back to the
    /// caller, since the provider may have acted on it: a POST's rule.
    UnlessSent,
}

impl Retry {
    /// Whether a request that failed with `error` may be made again under this rule, its count of
    /// attempts aside.
    fn may_try_again(self, error: &ProviderError) -> bool {
        match (self, error) {
            (Self::Always, _) | (Self::UnlessSent, ProviderError::RateLimited { .. }) => true,
            (Self::UnlessSent, ProviderError::Timeout(cause)) => {
                matches!(cause.kind(), Kind::NoConnectionWithin(_))
            }
            (Self::UnlessSent, ProviderError::Unavailable(cause)) => {
                matches!(cause.kind(), Kind::ConnectionFailed | Kind::Status(_))
            }
            (
                Self::UnlessSent,
                ProviderError::Rejected { .. }
                | ProviderError::UnexpectedResponse(_)
                | ProviderError::InsecureOrigin,
            ) => false,
        }
    }
}

/// How many attempts a request gets, after which failures, and until when.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Attempts {
    policy: Retry,
    /// The first included.
    most: u32,
    /// A `Retry-After` longer than this goes back to the caller.
    longest_retry_after: Duration,
    /// No attempt starts from then on.
    until: Option<Instant>,
}

impl Attempts {
    pub(crate) fn at_most(most: u32, policy: Retry) -> Self {
        Self {
            policy,
            most,
            longest_retry_after: LONGEST_RETRY_AFTER,
            until: None,
        }
    }

    pub(crate) fn waiting_at_most(self, longest_retry_after: Duration) -> Self {
        Self {
            longest_retry_after,
            ..self
        }
    }

    pub(crate) fn until(self, deadline: Instant) -> Self {
        Self {
            until: Some(deadline),
            ..self
        }
    }

    /// The wait before another attempt, once the `tries`-th has failed with `error`; none when the
    /// error goes back to the caller.
    fn wait_after(
        &self,
        tries: u32,
        error: &ProviderError,
        jitter: &dyn Jitter,
    ) -> Option<Duration> {
        if tries >= self.most || !self.policy.may_try_again(error) {
            return None;
        }
        // An attempt that the deadline leaves no time for is never made, so it is not waited for.
        self.wait_before_retry(tries, error, jitter).filter(|wait| {
            self.until
                .is_none_or(|until| Instant::now() + *wait < until)
        })
    }

    /// The wait before another attempt, once the `tries`-th has failed with `error`; none for an error
    /// that no wait mends.
    fn wait_before_retry(
        &self,
        tries: u32,
        error: &ProviderError,
        jitter: &dyn Jitter,
    ) -> Option<Duration> {
        match error {
            ProviderError::Timeout(_)
            | ProviderError::Unavailable(_)
            | ProviderError::RateLimited { retry_after: None } => {
                Some(jitter.draw(longest_backoff(tries)))
            }
            ProviderError::RateLimited {
                retry_after: Some(wait),
            } => (*wait <= self.longest_retry_after).then_some(*wait),
            ProviderError::Rejected { .. }
            | ProviderError::UnexpectedResponse(_)
            | ProviderError::InsecureOrigin => None,
        }
    }
}

/// Makes the attempts at a request, each by calling `attempt`, until one succeeds, one fails in a
/// way another would not mend or that `attempts` does not make again, or none is left; then
/// answers what the last one did.
pub(crate) async fn retrying<T, F, Fut>(
    provider: &'static str,
    jitter: &dyn Jitter,
    attempts: Attempts,
    mut attempt: F,
) -> Result<T, ProviderError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, ProviderError>>,
{
    let mut tries = 1;
    loop {
        let error = match attempt().await {
            Ok(value) => return Ok(value),
            Err(error) => error,
        };
        let Some(wait) = attempts.wait_after(tries, &error, jitter) else {
            return Err(error);
        };
        tracing::warn!(
            provider,
            code = error.code(),
            attempt = tries,
            ?wait,
            "a request to a provider failed, and is made again"
        );
        tokio::time::sleep(wait).await;
        tries += 1;
    }
}

/// The longest wait before the `retry`-th retry, 1 for the first: the first backoff, doubled for
/// each retry before it.
fn longest_backoff(retry: u32) -> Duration {
    FIRST_BACKOFF.saturating_mul(2_u32.saturating_pow(retry.saturating_sub(1)))
}

/// Draws the wait of full jitter: any duration from zero to `upper`, both included, each as
/// likely, so that the instances that failed together do not try again together.
pub(crate) trait Jitter: fmt::Debug + Send + Sync {
    fn draw(&self, upper: Duration) -> Duration;
}

/// Full jitter from the operating system's random generator.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct RandomJitter;

impl Jitter for RandomJitter {
    fn draw(&self, upper: Duration) -> Duration {
        // A UUID v4 is 122 bits from the operating system's generator, which the build has
        // already: a jitter needs no more than the 62 of its second half.
        let (_, low) = Uuid::new_v4().as_u64_pair();
        let span =
            u64::try_from(upper.as_nanos()).map_or(RANDOM_BITS, |span| span.min(RANDOM_BITS));
        // The remainder favours the shortest waits by less than one in a billion at the longest
        // wait drawn here, half a second.
        Duration::from_nanos((low & RANDOM_BITS) % (span + 1))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use super::*;
    use crate::error::{Cause, Kind};

    /// Waits as long as full jitter ever does, so that each wait is known.
    #[derive(Debug)]
    struct Longest;

    impl Jitter for Longest {
        fn draw(&self, upper: Duration) -> Duration {
            upper
        }
    }

    /// Keeps the bound of each draw, and waits nothing.
    #[derive(Debug, Default)]
    struct Bounds(Mutex<Vec<Duration>>);

    impl Jitter for Bounds {
        fn draw(&self, upper: Duration) -> Duration {
            self.0.lock().unwrap().push(upper);
            Duration::ZERO
        }
    }

    fn unavailable() -> ProviderError {
        ProviderError::Unavailable(Cause::new(Kind::Status(503)))
    }

    fn timeout() -> ProviderError {
        ProviderError::Timeout(Cause::new(Kind::NoAnswerWithin(Duration::from_secs(10))))
    }

    fn rate_limited(seconds: Option<u64>) -> ProviderError {
        ProviderError::RateLimited {
            retry_after: seconds.map(Duration::from_secs),
        }
    }

    /// The attempts made, their count, the answer, and how long they took on tokio's clock.
    struct Run {
        attempts: u32,
        result: Result<&'static str, ProviderError>,
        took: Duration,
    }

    /// Makes a request that may always be made again, a GET's, whose attempts answer `outcomes` in
    /// turn, with `jitter`.
    async fn run(jitter: &dyn Jitter, outcomes: Vec<Result<&'static str, ProviderError>>) -> Run {
        run_under(Retry::Always, jitter, outcomes).await
    }

    /// Makes a request under `policy`, whose attempts answer `outcomes` in turn, with `jitter`.
    async fn run_under(
        policy: Retry,
        jitter: &dyn Jitter,
        outcomes: Vec<Result<&'static str, ProviderError>>,
    ) -> Run {
        run_at_most(Attempts::at_most(ATTEMPTS, policy), jitter, outcomes).await
    }

    async fn run_at_most(
        allowed: Attempts,
        jitter: &dyn Jitter,
        outcomes: Vec<Result<&'static str, ProviderError>>,
    ) -> Run {
        let mut outcomes = VecDeque::from(outcomes);
        let mut attempts = 0;
        let started = Instant::now();
        let result = retrying("sample", jitter, allowed, || {
            attempts += 1;
            std::future::ready(outcomes.pop_front().expect("an attempt too many"))
        })
        .await;
        Run {
            attempts,
            result,
            took: started.elapsed(),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_success_takes_one_attempt_and_no_wait() {
        let run = run(&Longest, vec![Ok("document")]).await;

        assert_eq!(run.attempts, 1);
        assert_eq!(run.result.unwrap(), "document");
        assert_eq!(run.took, Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn a_5xx_is_tried_again_after_a_wait_then_answers_the_success() {
        let run = run(&Longest, vec![Err(unavailable()), Ok("document")]).await;

        assert_eq!(run.attempts, 2);
        assert_eq!(run.result.unwrap(), "document");
        assert_eq!(run.took, Duration::from_millis(250));
    }

    #[tokio::test(start_paused = true)]
    async fn three_failed_attempts_answer_the_last_error() {
        let run = run(
            &Longest,
            vec![Err(timeout()), Err(unavailable()), Err(timeout())],
        )
        .await;

        assert_eq!(run.attempts, 3);
        assert_eq!(run.result.unwrap_err().code(), "PROVIDER_TIMEOUT");
        assert_eq!(run.took, Duration::from_millis(250 + 500));
    }

    #[tokio::test(start_paused = true)]
    async fn a_client_that_allows_two_attempts_makes_no_third() {
        let two = Attempts::at_most(2, Retry::Always);

        let run = run_at_most(two, &Longest, vec![Err(timeout()), Err(unavailable())]).await;

        assert_eq!(run.attempts, 2);
        assert_eq!(run.result.unwrap_err().code(), "PROVIDER_UNAVAILABLE");
    }

    #[tokio::test(start_paused = true)]
    async fn a_client_waits_for_no_longer_a_retry_after_than_it_allows() {
        for (asked, attempts) in [(1, 2), (2, 1)] {
            let short =
                Attempts::at_most(2, Retry::UnlessSent).waiting_at_most(Duration::from_secs(1));

            let run = run_at_most(
                short,
                &Longest,
                vec![Err(rate_limited(Some(asked))), Err(unavailable())],
            )
            .await;

            assert_eq!(run.attempts, attempts, "{asked} seconds asked");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_attempt_the_deadline_leaves_no_time_for_is_not_waited_for() {
        for (left, attempts) in [(250, 1), (251, 2)] {
            let deadline = Instant::now() + Duration::from_millis(left);
            let until = Attempts::at_most(ATTEMPTS, Retry::Always).until(deadline);
            let outcomes = vec![Err(unavailable()), Err(rate_limited(Some(9)))];

            let run = run_at_most(until, &Longest, outcomes).await;

            assert_eq!(run.attempts, attempts, "{left} ms left");
            assert!(run.took < Duration::from_millis(left), "{left} ms left");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn each_wait_is_full_jitter_from_250_milliseconds_doubling() {
        let bounds = Bounds::default();

        let run = run(
            &bounds,
            vec![Err(unavailable()), Err(timeout()), Err(unavailable())],
        )
        .await;

        assert_eq!(run.attempts, 3);
        assert_eq!(
            *bounds.0.lock().unwrap(),
            [Duration::from_millis(250), Duration::from_millis(500)]
        );
        assert_eq!(run.took, Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn a_rejection_is_not_tried_again() {
        let run = run(&Longest, vec![Err(ProviderError::Rejected { status: 404 })]).await;

        assert_eq!(run.attempts, 1);
        assert_eq!(run.result.unwrap_err().code(), "PROVIDER_REJECTED");
        assert_eq!(run.took, Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_the_adapter_cannot_read_is_not_tried_again() {
        let run = run(
            &Longest,
            vec![Err(ProviderError::UnexpectedResponse(Cause::new(
                Kind::CutShort,
            )))],
        )
        .await;

        assert_eq!(run.attempts, 1);
        assert_eq!(
            run.result.unwrap_err().code(),
            "PROVIDER_UNEXPECTED_RESPONSE"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_429_waits_what_its_retry_after_asks_then_tries_again() {
        let bounds = Bounds::default();

        let run = run(&bounds, vec![Err(rate_limited(Some(7))), Ok("document")]).await;

        assert_eq!(run.attempts, 2);
        assert_eq!(run.result.unwrap(), "document");
        assert_eq!(run.took, Duration::from_secs(7));
        assert!(bounds.0.lock().unwrap().is_empty(), "no jitter is drawn");
    }

    #[tokio::test(start_paused = true)]
    async fn a_retry_after_of_30_seconds_is_waited_for() {
        let run = run(&Longest, vec![Err(rate_limited(Some(30))), Ok("document")]).await;

        assert_eq!(run.attempts, 2);
        assert_eq!(run.took, Duration::from_secs(30));
    }

    #[tokio::test(start_paused = true)]
    async fn a_retry_after_past_30_seconds_goes_back_at_once_with_its_wait() {
        let run = run(&Longest, vec![Err(rate_limited(Some(31)))]).await;

        assert_eq!(run.attempts, 1);
        assert!(matches!(
            run.result,
            Err(ProviderError::RateLimited { retry_after: Some(wait) }) if wait == Duration::from_secs(31)
        ));
        assert_eq!(run.took, Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn a_429_without_a_retry_after_waits_as_a_5xx_does() {
        let run = run(&Longest, vec![Err(rate_limited(None)), Ok("document")]).await;

        assert_eq!(run.attempts, 2);
        assert_eq!(run.took, Duration::from_millis(250));
    }

    #[tokio::test(start_paused = true)]
    async fn three_429s_answer_the_last_limit() {
        let run = run(
            &Longest,
            vec![
                Err(rate_limited(Some(1))),
                Err(rate_limited(Some(2))),
                Err(rate_limited(Some(3))),
            ],
        )
        .await;

        assert_eq!(run.attempts, 3);
        assert!(matches!(
            run.result,
            Err(ProviderError::RateLimited { retry_after: Some(wait) }) if wait == Duration::from_secs(3)
        ));
        assert_eq!(run.took, Duration::from_secs(1 + 2));
    }

    #[tokio::test(start_paused = true)]
    async fn an_exchange_that_broke_off_is_tried_again_when_the_request_may_always_be() {
        let run = run(
            &Longest,
            vec![
                Err(ProviderError::Unavailable(Cause::new(Kind::ExchangeFailed))),
                Ok("document"),
            ],
        )
        .await;

        assert_eq!(run.attempts, 2);
        assert_eq!(run.result.unwrap(), "document");
    }

    #[tokio::test(start_paused = true)]
    async fn unless_sent_a_connection_that_could_not_be_opened_is_tried_again() {
        let run = run_under(
            Retry::UnlessSent,
            &Longest,
            vec![
                Err(ProviderError::Unavailable(Cause::new(
                    Kind::ConnectionFailed,
                ))),
                Err(ProviderError::Timeout(Cause::new(
                    Kind::NoConnectionWithin(Duration::from_secs(2)),
                ))),
                Ok("document"),
            ],
        )
        .await;

        assert_eq!(run.attempts, 3);
        assert_eq!(run.result.unwrap(), "document");
        assert_eq!(run.took, Duration::from_millis(250 + 500));
    }

    #[tokio::test(start_paused = true)]
    async fn unless_sent_a_5xx_and_a_429_are_tried_again() {
        let run = run_under(
            Retry::UnlessSent,
            &Longest,
            vec![
                Err(unavailable()),
                Err(rate_limited(Some(1))),
                Ok("document"),
            ],
        )
        .await;

        assert_eq!(run.attempts, 3);
        assert_eq!(run.result.unwrap(), "document");
        assert_eq!(run.took, Duration::from_millis(250 + 1_000));
    }

    #[tokio::test(start_paused = true)]
    async fn unless_sent_a_retry_after_past_30_seconds_goes_back_at_once() {
        let run = run_under(
            Retry::UnlessSent,
            &Longest,
            vec![Err(rate_limited(Some(31)))],
        )
        .await;

        assert_eq!(run.attempts, 1);
        assert_eq!(run.result.unwrap_err().code(), "PROVIDER_RATE_LIMITED");
    }

    #[tokio::test(start_paused = true)]
    async fn unless_sent_an_answer_that_did_not_come_in_time_is_not_tried_again() {
        let run = run_under(Retry::UnlessSent, &Longest, vec![Err(timeout())]).await;

        assert_eq!(run.attempts, 1);
        assert_eq!(run.result.unwrap_err().code(), "PROVIDER_TIMEOUT");
        assert_eq!(run.took, Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn unless_sent_an_exchange_that_broke_off_is_not_tried_again() {
        let run = run_under(
            Retry::UnlessSent,
            &Longest,
            vec![Err(ProviderError::Unavailable(Cause::new(
                Kind::ExchangeFailed,
            )))],
        )
        .await;

        assert_eq!(run.attempts, 1);
        assert_eq!(run.result.unwrap_err().code(), "PROVIDER_UNAVAILABLE");
        assert_eq!(run.took, Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn unless_sent_a_rejection_is_not_tried_again() {
        let run = run_under(
            Retry::UnlessSent,
            &Longest,
            vec![Err(ProviderError::Rejected { status: 400 })],
        )
        .await;

        assert_eq!(run.attempts, 1);
        assert_eq!(run.result.unwrap_err().code(), "PROVIDER_REJECTED");
    }

    #[test]
    fn full_jitter_draws_from_zero_to_the_upper_bound_across_the_whole_span() {
        let upper = Duration::from_millis(500);
        let draws: Vec<Duration> = (0..10_000).map(|_| RandomJitter.draw(upper)).collect();

        assert!(draws.iter().all(|draw| *draw <= upper));
        // Ten thousand draws all above 50 ms, or all below 450, would happen with a chance of
        // 0.9 to the ten thousandth.
        assert!(draws.iter().any(|draw| *draw < upper / 10));
        assert!(draws.iter().any(|draw| *draw > upper / 10 * 9));
    }

    #[test]
    fn full_jitter_can_draw_either_end() {
        let draws: Vec<Duration> = (0..1_000)
            .map(|_| RandomJitter.draw(Duration::from_nanos(1)))
            .collect();

        assert!(draws.contains(&Duration::ZERO));
        assert!(draws.contains(&Duration::from_nanos(1)));
    }

    #[test]
    fn full_jitter_under_a_bound_past_its_random_bits_stays_within_them() {
        assert!(RandomJitter.draw(Duration::MAX) <= Duration::from_nanos(RANDOM_BITS));
    }
}
