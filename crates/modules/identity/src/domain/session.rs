//! `Session`: one sign-in on one device, and how long it lives (BAR-14 spec §3.5).

use barras_kernel::{SessionId, UserId};
use time::{Duration, OffsetDateTime};

use crate::domain::device_name::DeviceName;
use crate::domain::digests::TokenHash;

/// How long a session lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionLifetimes {
    /// Without a refresh.
    pub idle: Duration,
    /// After it started, however often it refreshes.
    pub absolute: Duration,
}

impl SessionLifetimes {
    /// The owner's choice: 30 days without a refresh, 90 days after the start.
    pub const STANDARD: Self = Self {
        idle: Duration::days(30),
        absolute: Duration::days(90),
    };
}

/// What a sign-in gives the session it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSession {
    /// The hash of its first refresh token.
    pub token: TokenHash,
    /// The device it signs in, when the app names it; no refresh changes it.
    pub device_name: Option<DeviceName>,
}

/// A session as a refresh reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub id: SessionId,
    pub user: UserId,
    pub created_at: OffsetDateTime,
    pub last_used_at: OffsetDateTime,
    pub revoked: bool,
}

/// Why a session no longer refreshes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// Signed out, or revoked on the reuse of a refresh token.
    Revoked,
    /// Its absolute lifetime has passed.
    Absolute,
    /// Its idle lifetime has passed since its last refresh.
    Idle,
}

/// Why a session was revoked, as its row records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Revocation {
    SignedOut,
    /// A replaced refresh token was presented again.
    Reuse,
}

impl Session {
    /// Why the session has ended by `now`, if it has. A session has ended at the very instant
    /// of its idle or absolute end.
    pub fn ended(&self, lifetimes: SessionLifetimes, now: OffsetDateTime) -> Option<Ended> {
        if self.revoked {
            Some(Ended::Revoked)
        } else if has_passed(self.created_at, lifetimes.absolute, now) {
            Some(Ended::Absolute)
        } else if has_passed(self.last_used_at, lifetimes.idle, now) {
            Some(Ended::Idle)
        } else {
            None
        }
    }
}

/// Whether `lifetime` from `start` has passed by `now`: it has at the very instant of its end,
/// and an end past the last time there is never comes.
pub(crate) fn has_passed(start: OffsetDateTime, lifetime: Duration, now: OffsetDateTime) -> bool {
    start.checked_add(lifetime).is_some_and(|end| now >= end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_800_000_000 + seconds).unwrap()
    }

    fn session(created_at: OffsetDateTime, last_used_at: OffsetDateTime) -> Session {
        Session {
            id: SessionId::generate(),
            user: UserId::generate(),
            created_at,
            last_used_at,
            revoked: false,
        }
    }

    const DAY: i64 = 86_400;

    fn ended(session: &Session, now: OffsetDateTime) -> Option<Ended> {
        session.ended(SessionLifetimes::STANDARD, now)
    }

    #[test]
    fn a_session_lives_30_days_from_its_last_refresh() {
        let session = session(at(0), at(10 * DAY));
        assert_eq!(ended(&session, at(40 * DAY - 1)), None);
        assert_eq!(ended(&session, at(40 * DAY)), Some(Ended::Idle));
    }

    #[test]
    fn a_session_lives_90_days_from_its_start_however_often_it_refreshes() {
        let session = session(at(0), at(89 * DAY));
        assert_eq!(ended(&session, at(90 * DAY - 1)), None);
        assert_eq!(ended(&session, at(90 * DAY)), Some(Ended::Absolute));
    }

    #[test]
    fn a_revoked_session_has_ended_whatever_its_times() {
        let session = Session {
            revoked: true,
            ..session(at(0), at(0))
        };
        assert_eq!(ended(&session, at(0)), Some(Ended::Revoked));
    }

    #[test]
    fn the_absolute_end_is_named_when_both_have_passed() {
        assert_eq!(
            ended(&session(at(0), at(0)), at(90 * DAY)),
            Some(Ended::Absolute)
        );
    }

    #[test]
    fn an_end_past_the_last_time_there_is_never_comes() {
        let last = time::PrimitiveDateTime::MAX.assume_utc();
        assert_eq!(ended(&session(last, last), last), None);
    }
}
