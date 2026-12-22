//! The pace of a provider whose source limits the rate of its requests (BAR-34 plan S8).

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tokio::time::{Instant, sleep_until};

/// Starts each request at least a set time after the one before, whoever makes them: a request
/// waits for its turn, in the order they came.
#[derive(Debug)]
pub(crate) struct Pace {
    between: Duration,
    /// When the next request may start; none before the first.
    next: Mutex<Option<Instant>>,
}

impl Pace {
    pub(crate) fn new(between: Duration) -> Self {
        Self {
            between,
            next: Mutex::new(None),
        }
    }

    /// Waits for the caller's turn. A caller dropped while it waits leaves its turn unused.
    pub(crate) async fn turn(&self) {
        let turn = {
            let mut next = self.next.lock().unwrap_or_else(PoisonError::into_inner);
            let now = Instant::now();
            let turn = next.map_or(now, |next| next.max(now));
            *next = Some(turn + self.between);
            turn
        };
        sleep_until(turn).await;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    const BETWEEN: Duration = Duration::from_millis(250);

    #[tokio::test(start_paused = true)]
    async fn the_callers_that_come_together_start_one_after_another() {
        let pace = Arc::new(Pace::new(BETWEEN));
        let start = Instant::now();
        let callers: Vec<_> = (0..5)
            .map(|_| {
                let pace = Arc::clone(&pace);
                tokio::spawn(async move {
                    pace.turn().await;
                    start.elapsed()
                })
            })
            .collect();

        let mut turns = Vec::new();
        for caller in callers {
            turns.push(caller.await.unwrap());
        }

        assert_eq!(turns, [0, 1, 2, 3, 4].map(|before| BETWEEN * before));
    }

    #[tokio::test(start_paused = true)]
    async fn a_rest_saves_up_no_turns() {
        let pace = Pace::new(BETWEEN);
        pace.turn().await;
        tokio::time::advance(BETWEEN * 10).await;
        let start = Instant::now();

        pace.turn().await;
        assert_eq!(start.elapsed(), Duration::ZERO);
        pace.turn().await;
        assert_eq!(start.elapsed(), BETWEEN);
    }
}
