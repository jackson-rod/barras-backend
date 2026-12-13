//! The decision of a refresh (BAR-14 spec §3.5): rotate the token, rotate once more within
//! the grace, revoke the session on a reuse, or refuse an ended session. Pure: the store reads
//! the state under its session's lock, calls `decide`, and applies the answer in the same
//! transaction (BAR-15 plan, R14).

use time::{Duration, OffsetDateTime};

use super::session::{Ended, Revocation, Session, SessionLifetimes, has_passed};

/// How long after its rotation a token may be presented again, while its successor is unused,
/// so that an answer lost on a weak network does not end the session.
pub const GRACE: Duration = Duration::seconds(30);

/// What a refresh reads under its session's lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefreshState {
    pub session: Session,
    pub token: PresentedToken,
}

/// The refresh token presented, as its row stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentedToken {
    /// The session's live token, never replaced.
    Live,
    /// Replaced by a rotation at `at`. `successor_unused` while the token that replaced it has
    /// not been replaced itself: never presented, and not retired.
    Replaced {
        at: OffsetDateTime,
        successor_unused: bool,
    },
    /// Retired unused when its predecessor rotated once more: no answer that reached the app
    /// carried it, so whoever presents it holds what the session's owner does not.
    Retired,
}

/// What a refresh does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rotation {
    /// Replace the live token with a new one, and move the session's last use.
    Rotate,
    /// The answer to the token's rotation was lost: replace it once more, retire the successor
    /// it was given, so that one token alone goes on, and move the session's last use.
    RotateAgain,
    /// A replaced token was presented again: revoke the session, so that a stolen token and
    /// the real app cannot both go on.
    Revoke(Revocation),
    /// The session has ended already: change nothing.
    Refuse(Ended),
}

/// Decides a refresh at `now`. An ended session is refused before its token is looked at, so
/// a refusal changes nothing.
pub fn decide(state: &RefreshState, lifetimes: SessionLifetimes, now: OffsetDateTime) -> Rotation {
    if let Some(ended) = state.session.ended(lifetimes, now) {
        return Rotation::Refuse(ended);
    }
    match state.token {
        PresentedToken::Live => Rotation::Rotate,
        PresentedToken::Replaced {
            at,
            successor_unused: true,
        } if !has_passed(at, GRACE, now) => Rotation::RotateAgain,
        PresentedToken::Replaced { .. } | PresentedToken::Retired => {
            Rotation::Revoke(Revocation::Reuse)
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::UserId;

    use super::*;
    use crate::domain::session::SessionId;

    fn at(seconds: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_800_000_000 + seconds).unwrap()
    }

    const DAY: i64 = 86_400;

    /// A session started at 0 and last refreshed at `last_used`.
    fn state(last_used: i64, revoked: bool, token: PresentedToken) -> RefreshState {
        let session = Session {
            id: SessionId::generate(),
            user: UserId::generate(),
            created_at: at(0),
            last_used_at: at(last_used),
            revoked,
        };
        RefreshState { session, token }
    }

    fn replaced(at_second: i64, successor_unused: bool) -> PresentedToken {
        PresentedToken::Replaced {
            at: at(at_second),
            successor_unused,
        }
    }

    fn decide_at(state: &RefreshState, now: i64) -> Rotation {
        decide(state, SessionLifetimes::STANDARD, at(now))
    }

    const REUSE: Rotation = Rotation::Revoke(Revocation::Reuse);

    #[test]
    fn the_live_token_of_a_live_session_rotates() {
        assert_eq!(
            decide_at(&state(DAY, false, PresentedToken::Live), DAY + 5),
            Rotation::Rotate
        );
    }

    #[test]
    fn a_token_presented_again_within_30_seconds_with_its_successor_unused_rotates_again() {
        let state = state(DAY, false, replaced(DAY, true));
        assert_eq!(decide_at(&state, DAY + 29), Rotation::RotateAgain);
        assert_eq!(decide_at(&state, DAY + 30), REUSE);
    }

    #[test]
    fn a_token_whose_successor_was_used_is_a_reuse_even_within_the_grace() {
        assert_eq!(
            decide_at(&state(DAY, false, replaced(DAY, false)), DAY + 1),
            REUSE
        );
    }

    #[test]
    fn a_retired_token_is_a_reuse_and_earns_no_grace() {
        assert_eq!(
            decide_at(&state(DAY, false, PresentedToken::Retired), DAY + 1),
            REUSE
        );
    }

    #[test]
    fn a_revoked_session_is_refused_whatever_the_token() {
        for token in [
            PresentedToken::Live,
            replaced(DAY, true),
            PresentedToken::Retired,
        ] {
            let decision = decide_at(&state(DAY, true, token), DAY + 1);
            assert_eq!(decision, Rotation::Refuse(Ended::Revoked), "{token:?}");
        }
    }

    #[test]
    fn a_session_is_refused_at_its_idle_end_and_not_before() {
        let state = state(DAY, false, PresentedToken::Live);
        assert_eq!(decide_at(&state, 31 * DAY - 1), Rotation::Rotate);
        assert_eq!(decide_at(&state, 31 * DAY), Rotation::Refuse(Ended::Idle));
    }

    #[test]
    fn a_session_is_refused_at_its_absolute_end_and_not_before() {
        let state = state(89 * DAY, false, PresentedToken::Live);
        assert_eq!(decide_at(&state, 90 * DAY - 1), Rotation::Rotate);
        assert_eq!(
            decide_at(&state, 90 * DAY),
            Rotation::Refuse(Ended::Absolute)
        );
    }

    #[test]
    fn an_ended_session_is_refused_rather_than_revoked_on_a_reuse() {
        let state = state(DAY, false, replaced(DAY, false));
        assert_eq!(decide_at(&state, 31 * DAY), Rotation::Refuse(Ended::Idle));
    }

    #[test]
    fn a_grace_past_the_last_time_there_is_never_ends() {
        let last = time::PrimitiveDateTime::MAX.assume_utc();
        let mut state = state(0, false, PresentedToken::Live);
        state.session.created_at = last;
        state.session.last_used_at = last;
        state.token = PresentedToken::Replaced {
            at: last,
            successor_unused: true,
        };
        assert_eq!(
            decide(&state, SessionLifetimes::STANDARD, last),
            Rotation::RotateAgain
        );
    }
}
