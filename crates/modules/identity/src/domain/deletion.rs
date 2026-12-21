//! The deletion of an account (BAR-97 spec §3.10, §3.11; ADR-0045): when it is due, what a second
//! request keeps of the first, and when it may go. Pure, so that the routes, the job and the
//! store's locked row decide by the same rules.

use thiserror::Error;
use time::{Duration, OffsetDateTime};

/// No account is deleted less than this after its warning left: the owner's time to read it and
/// stop a thief who asked for the deletion (ADR-0045).
pub const WARNING_NOTICE: Duration = Duration::hours(24);

/// After this from its request, a deletion whose time has come goes without its warning, so that
/// an address that takes no email never keeps an account for ever (BAR-97 spec §3.11).
pub const UNWARNED_GRACE: Duration = Duration::days(7);

/// When a person wants their account deleted: 30 days later, which the app offers first, or 24
/// hours later, for who does not want to wait (BAR-97 spec §3.10, §9 Q1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeletionTiming {
    In30Days,
    In24Hours,
}

/// A code that names no `DeletionTiming`. It never quotes the code, which the caller sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a deletion's timing is `in_30_days` or `in_24_hours`")]
pub struct NotADeletionTiming;

impl DeletionTiming {
    pub const ALL: [Self; 2] = [Self::In30Days, Self::In24Hours];

    /// The code the app sends, which `openapi.json` lists.
    pub const fn code(self) -> &'static str {
        match self {
            Self::In30Days => "in_30_days",
            Self::In24Hours => "in_24_hours",
        }
    }

    /// Reads a timing from its code, as the app sends it.
    pub fn parse(code: &str) -> Result<Self, NotADeletionTiming> {
        Self::ALL
            .into_iter()
            .find(|timing| timing.code() == code)
            .ok_or(NotADeletionTiming)
    }

    /// When a deletion asked for at `now` is due. It stops at the calendar's end rather than
    /// panic, since `now` is whatever a clock says.
    pub fn due_at(self, now: OffsetDateTime) -> OffsetDateTime {
        now.saturating_add(self.wait())
    }

    const fn wait(self) -> Duration {
        match self {
            Self::In30Days => Duration::days(30),
            Self::In24Hours => Duration::hours(24),
        }
    }
}

/// A deletion asked for and not completed: a row of `barras.account_deletions` whose
/// `completed_at` is empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingDeletion {
    /// The newest request's time, from which `UNWARNED_GRACE` counts (BAR-112 plan R1).
    pub requested_at: OffsetDateTime,
    /// The earliest time the account may go: the time asked for, or the one its warning named.
    pub due_at: OffsetDateTime,
    /// When the mail server took its warning; empty until then, so the job warns.
    pub warned_at: Option<OffsetDateTime>,
}

/// The deletion pending once a person asks at `now` for one due at `due_at`, over the one
/// `pending` already, if any. The newest word counts, so `requested_at` is `now` (BAR-112 plan
/// R1). A warning that left is kept only when the new time is not earlier than the one it named:
/// otherwise the job warns again, so that no one shortens 30 days to 24 hours in silence (BAR-97
/// spec §3.10).
pub fn request(
    pending: Option<PendingDeletion>,
    due_at: OffsetDateTime,
    now: OffsetDateTime,
) -> PendingDeletion {
    let warned_at = pending
        .filter(|pending| due_at >= pending.due_at)
        .and_then(|pending| pending.warned_at);
    PendingDeletion {
        requested_at: now,
        due_at,
        warned_at,
    }
}

/// The time a warning that leaves at `now` names, and that the job writes as the deletion's
/// `due_at`: the time asked for, or `WARNING_NOTICE` from now when that is later, so that no
/// account goes less than 24 hours after its warning left (BAR-97 spec §3.11).
pub fn warned_due(due_at: OffsetDateTime, now: OffsetDateTime) -> OffsetDateTime {
    due_at.max(now.saturating_add(WARNING_NOTICE))
}

/// Whether `pending` may go at `now`: its time has come, and it was warned or `UNWARNED_GRACE`
/// has passed since its request. The job asks it to choose the rows, and the store asks it again
/// on the locked row, so that a deletion cancelled or made again a moment before is safe (BAR-97
/// spec §3.11).
pub fn may_go(pending: &PendingDeletion, now: OffsetDateTime) -> bool {
    let due = pending.due_at <= now;
    let grace_over = pending.requested_at.saturating_add(UNWARNED_GRACE) <= now;
    due && (pending.warned_at.is_some() || grace_over)
}

#[cfg(test)]
mod tests {
    use time::PrimitiveDateTime;
    use time::macros::datetime;

    use super::*;

    const SECOND: Duration = Duration::seconds(1);

    fn now() -> OffsetDateTime {
        datetime!(2026-12-20 15:00 UTC)
    }

    fn pending(
        requested_at: OffsetDateTime,
        due_at: OffsetDateTime,
        warned_at: Option<OffsetDateTime>,
    ) -> PendingDeletion {
        PendingDeletion {
            requested_at,
            due_at,
            warned_at,
        }
    }

    #[test]
    fn each_timing_has_its_code_and_is_read_from_it() {
        let cases = [
            (DeletionTiming::In30Days, "in_30_days"),
            (DeletionTiming::In24Hours, "in_24_hours"),
        ];
        for (timing, code) in cases {
            assert_eq!(timing.code(), code);
            assert_eq!(DeletionTiming::parse(code), Ok(timing));
        }
    }

    #[test]
    fn any_other_code_is_refused() {
        for code in [
            "",
            "in_7_days",
            "IN_30_DAYS",
            " in_24_hours",
            "in_30_days\n",
        ] {
            assert_eq!(
                DeletionTiming::parse(code),
                Err(NotADeletionTiming),
                "{code:?}"
            );
        }
    }

    #[test]
    fn a_refusal_never_quotes_the_code() {
        let message = DeletionTiming::parse("Secret").unwrap_err().to_string();
        assert!(!message.contains("Secret"), "{message}");
    }

    #[test]
    fn thirty_days_are_due_thirty_days_later() {
        assert_eq!(
            DeletionTiming::In30Days.due_at(now()),
            datetime!(2027-01-19 15:00 UTC)
        );
    }

    #[test]
    fn twenty_four_hours_are_due_a_day_later() {
        assert_eq!(
            DeletionTiming::In24Hours.due_at(now()),
            datetime!(2026-12-21 15:00 UTC)
        );
    }

    #[test]
    fn a_time_past_the_calendar_s_end_stops_at_its_end() {
        let end = PrimitiveDateTime::MAX.assume_utc();
        for timing in DeletionTiming::ALL {
            assert_eq!(timing.due_at(end), end);
        }
        assert_eq!(warned_due(end - SECOND, end), end);
    }

    #[test]
    fn a_first_request_is_not_warned() {
        let due_at = now() + Duration::days(30);

        assert_eq!(request(None, due_at, now()), pending(now(), due_at, None));
    }

    #[test]
    fn a_request_over_an_unwarned_one_is_not_warned_and_counts_from_now() {
        let earlier = pending(now() - Duration::days(3), now() + Duration::days(27), None);
        let due_at = now() + Duration::days(30);

        assert_eq!(
            request(Some(earlier), due_at, now()),
            pending(now(), due_at, None)
        );
    }

    #[test]
    fn a_warned_deletion_moved_later_or_kept_keeps_its_warning() {
        let warned_at = now() - Duration::days(1);
        let earlier = pending(
            now() - Duration::days(29),
            now() + Duration::days(1),
            Some(warned_at),
        );
        for due_at in [
            earlier.due_at,
            earlier.due_at + SECOND,
            now() + Duration::days(30),
        ] {
            assert_eq!(
                request(Some(earlier), due_at, now()),
                pending(now(), due_at, Some(warned_at)),
                "{due_at}"
            );
        }
    }

    #[test]
    fn a_warned_deletion_moved_earlier_is_warned_again() {
        let warned_at = now() - Duration::days(1);
        let earlier = pending(
            now() - Duration::days(9),
            now() + Duration::days(21),
            Some(warned_at),
        );
        for due_at in [earlier.due_at - SECOND, now() + Duration::hours(24)] {
            assert_eq!(
                request(Some(earlier), due_at, now()),
                pending(now(), due_at, None),
                "{due_at}"
            );
        }
    }

    #[test]
    fn a_warning_names_the_time_due_when_it_is_a_day_away_or_more() {
        for due_at in [now() + WARNING_NOTICE, now() + Duration::days(30)] {
            assert_eq!(warned_due(due_at, now()), due_at, "{due_at}");
        }
    }

    #[test]
    fn a_warning_names_a_day_from_now_when_the_time_due_is_sooner() {
        let cases = [
            now() + WARNING_NOTICE - SECOND,
            now() + Duration::hours(1),
            now(),
            now() - Duration::days(3),
        ];
        for due_at in cases {
            assert_eq!(
                warned_due(due_at, now()),
                now() + WARNING_NOTICE,
                "{due_at}"
            );
        }
    }

    #[test]
    fn a_warned_deletion_goes_once_it_is_due() {
        let warned = pending(
            now() - Duration::days(1),
            now(),
            Some(now() - Duration::days(1)),
        );

        assert!(may_go(&warned, now()));
        assert!(may_go(&warned, now() + SECOND));
        assert!(!may_go(&warned, now() - SECOND));
    }

    #[test]
    fn an_unwarned_deletion_due_waits_seven_days_from_its_request() {
        let requested_at = now() - UNWARNED_GRACE;
        let unwarned = pending(requested_at, requested_at + Duration::hours(24), None);

        assert!(!may_go(&unwarned, now() - SECOND));
        assert!(may_go(&unwarned, now()));
        assert!(may_go(&unwarned, now() + Duration::days(1)));
    }

    #[test]
    fn an_unwarned_deletion_past_seven_days_waits_for_its_time_due() {
        let requested_at = now() - Duration::days(8);
        let unwarned = pending(requested_at, requested_at + Duration::days(30), None);

        assert!(!may_go(&unwarned, now()));
        assert!(may_go(&unwarned, unwarned.due_at));
    }
}
