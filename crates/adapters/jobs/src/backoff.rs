//! The waits between tries: an exponential backoff with full jitter.

use std::time::Duration;

use uuid::Uuid;

/// The bits of a UUID v4's second half that its variant leaves random.
const RANDOM_BITS: u64 = u64::MAX >> 2;

/// The wait before the `retry`-th retry, 1 for the first, by the rule the runner starts a feed again
/// with: full jitter, up to `first` doubled for each retry before it and never over `longest`. For a
/// feed that keeps its run while it connects to its source again.
pub fn backoff(first: Duration, retry: u32, longest: Duration) -> Duration {
    RandomJitter.draw(longest_wait(first, retry, longest))
}

/// The longest wait before the `retry`-th retry, 1 for the first: `first`, doubled for each
/// retry before it, up to `longest`.
pub(crate) fn longest_wait(first: Duration, retry: u32, longest: Duration) -> Duration {
    let doublings = retry.saturating_sub(1);
    first
        .saturating_mul(2_u32.saturating_pow(doublings))
        .min(longest)
}

/// Draws the wait of full jitter: any duration from zero to `upper`, both included, each as
/// likely, so that instances that failed together do not try again together.
pub(crate) trait Jitter: Send + Sync {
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
        // The remainder favours no wait by more than one in a million up to an hour, the longest
        // wait of the standard retry policy.
        Duration::from_nanos((low & RANDOM_BITS) % (span + 1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: Duration = Duration::from_secs(60);
    const HOUR: Duration = Duration::from_secs(3_600);

    #[test]
    fn the_longest_wait_starts_at_the_first_and_doubles_with_each_retry() {
        let waits: Vec<Duration> = (1..=5)
            .map(|retry| longest_wait(MINUTE, retry, HOUR))
            .collect();

        assert_eq!(
            waits,
            [MINUTE, MINUTE * 2, MINUTE * 4, MINUTE * 8, MINUTE * 16]
        );
    }

    #[test]
    fn the_longest_wait_stops_growing_at_its_cap() {
        assert_eq!(longest_wait(MINUTE, 3, MINUTE * 3), MINUTE * 3);
        assert_eq!(longest_wait(MINUTE, 7, HOUR), HOUR);
        assert_eq!(longest_wait(MINUTE, 40, HOUR), HOUR);
        assert_eq!(longest_wait(MINUTE, u32::MAX, HOUR), HOUR);
        assert_eq!(longest_wait(Duration::MAX, 2, HOUR), HOUR);
    }

    #[test]
    fn a_backoff_is_drawn_up_to_the_longest_wait_of_its_retry() {
        let draws: Vec<Duration> = (0..1_000).map(|_| backoff(MINUTE, 3, HOUR)).collect();

        assert!(draws.iter().all(|draw| *draw <= MINUTE * 4));
        // A thousand draws all within the second retry's wait would happen with a chance of 0.5 to
        // the thousandth.
        assert!(draws.iter().any(|draw| *draw > MINUTE * 2));
    }

    #[test]
    fn a_retry_numbered_zero_waits_as_the_first() {
        assert_eq!(longest_wait(MINUTE, 0, HOUR), MINUTE);
    }

    #[test]
    fn full_jitter_draws_from_zero_to_the_upper_bound_across_the_whole_span() {
        let draws: Vec<Duration> = (0..10_000).map(|_| RandomJitter.draw(HOUR)).collect();

        assert!(draws.iter().all(|draw| *draw <= HOUR));
        // Ten thousand draws all above six minutes, or all below fifty-four, would happen with a
        // chance of 0.9 to the ten thousandth.
        assert!(draws.iter().any(|draw| *draw < HOUR / 10));
        assert!(draws.iter().any(|draw| *draw > HOUR / 10 * 9));
    }

    #[test]
    fn full_jitter_can_draw_either_end() {
        let draws: Vec<Duration> = (0..1_000)
            .map(|_| RandomJitter.draw(Duration::from_nanos(1)))
            .collect();

        assert!(draws.contains(&Duration::ZERO));
        assert!(draws.contains(&Duration::from_nanos(1)));
        assert!(draws.iter().all(|draw| *draw <= Duration::from_nanos(1)));
    }

    #[test]
    fn full_jitter_under_a_bound_of_zero_waits_nothing() {
        assert_eq!(RandomJitter.draw(Duration::ZERO), Duration::ZERO);
    }

    #[test]
    fn full_jitter_under_a_bound_past_its_random_bits_stays_within_them() {
        let draw = RandomJitter.draw(Duration::MAX);

        assert!(draw <= Duration::from_nanos(u64::MAX >> 2));
    }
}
