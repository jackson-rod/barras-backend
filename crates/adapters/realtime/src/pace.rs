//! How the gateway paces what it does again (ADR-0012; the review of the gateway): a backoff that
//! doubles, each wait drawn at random from the upper half of its step, so that the hubs that
//! failed together try again apart; and a sampler, which lets one warning of a kind out a period,
//! so that a failure every hub or connection meets at once logs once.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

/// The wait before try `attempt` again, `0` after the first failure: `first` doubled with each
/// attempt, at most `most`, drawn between half of that step and all of it.
pub(crate) fn backoff(attempt: u32, first: Duration, most: Duration) -> Duration {
    let step = first
        .saturating_mul(2_u32.saturating_pow(attempt))
        .min(most);
    let half = step / 2;
    half + up_to(step - half)
}

/// A wait drawn at random between none and `most`.
pub(crate) fn up_to(most: Duration) -> Duration {
    let nanos = u64::try_from(most.as_nanos()).unwrap_or(u64::MAX);
    Duration::from_nanos(random() % nanos.saturating_add(1))
}

/// A number no caller can foresee: std seeds each hasher's keys at random, and the keys of every
/// new one differ. Enough to spread waits; never for a secret.
fn random() -> u64 {
    RandomState::new().build_hasher().finish()
}

/// How often one warning of a kind may be logged.
pub(crate) const WARN_EVERY: Duration = Duration::from_secs(10);

/// Lets one log line of a kind out per period, and counts those it held back meanwhile.
pub(crate) struct Sampler {
    period: Duration,
    state: Mutex<Sampled>,
}

#[derive(Default)]
struct Sampled {
    /// When a line last went out.
    last: Option<Instant>,
    held_back: u64,
}

impl Sampler {
    pub(crate) fn new(period: Duration) -> Self {
        Self {
            period,
            state: Mutex::new(Sampled::default()),
        }
    }

    /// Whether a line may go out now: `Some` with how many were held back since the last one
    /// that did, or `None`, counted, within the period.
    pub(crate) fn admit(&self) -> Option<u64> {
        let now = Instant::now();
        // A count of log lines is whole enough after any panic.
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        match state.last {
            Some(last) if now < last + self.period => {
                state.held_back += 1;
                None
            }
            _ => {
                state.last = Some(now);
                Some(std::mem::take(&mut state.held_back))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn each_wait_is_drawn_from_the_upper_half_of_a_step_that_doubles_up_to_the_most() {
        for (attempt, step) in [(0, 1), (1, 2), (2, 4), (3, 8), (4, 16), (5, 30), (40, 30)] {
            let step = SECOND * step;
            for _ in 0..100 {
                let wait = backoff(attempt, SECOND, SECOND * 30);

                assert!(wait >= step / 2 && wait <= step, "{attempt}: {wait:?}");
            }
        }
    }

    #[test]
    fn waits_are_spread() {
        let waits: std::collections::BTreeSet<Duration> =
            (0..20).map(|_| backoff(3, SECOND, SECOND * 30)).collect();

        assert!(waits.len() > 15, "{waits:?}");
    }

    #[test]
    fn a_wait_up_to_nothing_is_nothing() {
        assert_eq!(up_to(Duration::ZERO), Duration::ZERO);
        assert!(up_to(SECOND) <= SECOND);
    }

    #[tokio::test(start_paused = true)]
    async fn the_sampler_lets_one_line_out_a_period_and_counts_those_it_held_back() {
        let sampler = Sampler::new(SECOND * 10);

        assert_eq!(sampler.admit(), Some(0));
        assert_eq!(sampler.admit(), None);
        tokio::time::advance(SECOND * 9).await;
        assert_eq!(sampler.admit(), None);
        tokio::time::advance(SECOND).await;

        assert_eq!(sampler.admit(), Some(2));
        assert_eq!(sampler.admit(), None);
    }
}
