//! `MarkTourSeen`: a first-visit tour the person has seen, so that it shows once per person
//! (BAR-96 spec §3.7).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::errors::SettingsError;
use crate::domain::tour::Tour;
use crate::ports::SettingsStore;

/// The tour seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarkTourSeenInput {
    pub user: UserId,
    pub tour: Tour,
}

/// Adds the tour to those seen, after the others; a tour seen already is kept once.
pub struct MarkTourSeen {
    pub settings: Arc<dyn SettingsStore>,
    pub clock: Arc<dyn Clock>,
}

impl MarkTourSeen {
    pub async fn execute(&self, input: MarkTourSeenInput) -> Result<(), SettingsError> {
        self.settings
            .mark_tour_seen(input.user, input.tour, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::*;

    use crate::application::tests::assert_unavailable;
    use crate::testing::{Fakes, Times};

    async fn mark(fakes: &Fakes, user: UserId, tour: Tour) {
        let input = MarkTourSeenInput { user, tour };
        fakes.mark_tour_seen().execute(input).await.unwrap();
    }

    #[tokio::test]
    async fn a_tour_marked_twice_is_kept_once_in_the_order_marked() {
        let fakes = Fakes::default();
        let user = UserId::generate();

        mark(&fakes, user, Tour::News).await;
        mark(&fakes, user, Tour::Home).await;
        mark(&fakes, user, Tour::News).await;

        let settings = fakes.get_settings().execute(user).await.unwrap();
        assert_eq!(settings.tours_seen, vec![Tour::News, Tour::Home]);
    }

    #[tokio::test]
    async fn writes_at_the_clocks_time_and_a_tour_held_already_changes_nothing() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        fakes.clock.advance(Duration::minutes(1));
        let made = fakes.clock.now();
        mark(&fakes, user, Tour::News).await;
        fakes.clock.advance(Duration::minutes(2));
        let changed = fakes.clock.now();
        mark(&fakes, user, Tour::Home).await;
        fakes.clock.advance(Duration::minutes(3));

        mark(&fakes, user, Tour::News).await;

        let times = Times {
            created_at: made,
            updated_at: changed,
        };
        assert_eq!(fakes.store.times(user), Some(times));
    }

    #[tokio::test]
    async fn the_store_failing_is_unavailable() {
        let fakes = Fakes::default();
        fakes.store.outage.set(true);
        let input = MarkTourSeenInput {
            user: UserId::generate(),
            tour: Tour::Capital,
        };

        assert_unavailable(fakes.mark_tour_seen().execute(input).await);
    }
}
