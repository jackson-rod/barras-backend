//! The attempts at a request (BAR-6 spec §4.3): at most three in all, made again after a timeout,
//! a connection error, a 5xx or a 429, each after a wait of full jitter from 250 ms; a 429's
//! `Retry-After` is waited for, up to a cap.

use std::fmt;
use std::future::Future;
use std::time::Duration;

use uuid::Uuid;

use crate::error::ProviderError;

/// The attempts at one request, the first included.
const ATTEMPTS: u32 = 3;

/// The longest wait before the first retry; it doubles for each retry after it.
const FIRST_BACKOFF: Duration = Duration::from_millis(250);

/// The longest `Retry-After` waited for. A longer one goes back to the caller at once, since a
/// job's own retries come a minute later or more: waiting here would only hold its run.
const LONGEST_RETRY_AFTER: Duration = Duration::from_secs(30);

/// The bits of a UUID v4's second half that its variant leaves random.
const RANDOM_BITS: u64 = u64::MAX >> 2;

/// Makes the attempts at a request, each by calling `attempt`, until one succeeds, one fails in a
/// way another would not mend, or three have failed; then answers what the last one did. An
/// attempt that timed out may have reached the provider, so a request goes through it only when
/// doing it twice is harmless: a GET, or an email, whose every attempt sends the same bytes with
/// the same `Message-ID`, so that at worst it arrives twice.
pub(crate) async fn retrying<T, F, Fut>(
    provider: &'static str,
    jitter: &dyn Jitter,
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
        let Some(wait) = wait_before_retry(tries, &error, jitter) else {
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

/// The wait before another attempt, once the `tries`-th has failed with `error`; none when the
/// error goes back to the caller.
fn wait_before_retry(tries: u32, error: &ProviderError, jitter: &dyn Jitter) -> Option<Duration> {
    if tries >= ATTEMPTS {
        return None;
    }
    match error {
        ProviderError::Timeout(_)
        | ProviderError::Unavailable(_)
        | ProviderError::RateLimited { retry_after: None } => {
            Some(jitter.draw(longest_backoff(tries)))
        }
        ProviderError::RateLimited {
            retry_after: Some(wait),
        } => (*wait <= LONGEST_RETRY_AFTER).then_some(*wait),
        ProviderError::Rejected { .. }
        | ProviderError::UnexpectedResponse(_)
        | ProviderError::InsecureOrigin => None,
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

    use tokio::time::Instant;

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

    /// Makes a request whose attempts answer `outcomes` in turn, with `jitter`.
    async fn run(jitter: &dyn Jitter, outcomes: Vec<Result<&'static str, ProviderError>>) -> Run {
        let mut outcomes = VecDeque::from(outcomes);
        let mut attempts = 0;
        let started = Instant::now();
        let result = retrying("sample", jitter, || {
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
