//! `Session`: one sign-in on one device, how long it lives (BAR-14 spec §3.5), and who may close
//! it (BAR-97 spec §3.6).

use barras_kernel::{SessionId, UserId};
use time::{Duration, OffsetDateTime};

use crate::domain::device_name::DeviceName;
use crate::domain::digests::TokenHash;

/// The most sessions a person's list shows: the ones used last.
pub const LISTED_SESSIONS: usize = 50;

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

    /// `Session::ended` at `now` as two instants, for a query that judges many rows at once: a
    /// session that is not revoked is live while it started and was last used strictly after
    /// them. A lifetime longer than the calendar ends no session in either form.
    pub fn live_after(self, now: OffsetDateTime) -> LiveAfter {
        LiveAfter {
            created_at: now.saturating_sub(self.absolute),
            last_used_at: now.saturating_sub(self.idle),
        }
    }
}

/// The instants after which a live session started and was last used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveAfter {
    pub created_at: OffsetDateTime,
    pub last_used_at: OffsetDateTime,
}

/// What a sign-in gives the session it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSession {
    /// The hash of its first refresh token.
    pub token: TokenHash,
    /// The device it signs in, when the app names it; no refresh changes it.
    pub device_name: Option<DeviceName>,
}

/// Who asks, and from which of their sessions, as their access token names both. The token outlives
/// a session closed, so a write on the account's security checks the session first (ADR-0047).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asker {
    pub user: UserId,
    pub session: SessionId,
}

/// A live session as its person's list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveSession {
    pub id: SessionId,
    /// The device it signed in, when the app named it.
    pub device_name: Option<DeviceName>,
    pub created_at: OffsetDateTime,
    pub last_used_at: OffsetDateTime,
}

/// A session as a refresh, or the check of a write, reads it.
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
    /// Signed out, closed, or revoked on the reuse of a refresh token.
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
    /// Its person closed it from a live session, itself or another.
    Closed,
    /// Its person asked for their account's deletion, which ends every live session of theirs.
    AccountDeletion,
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

    /// Whether the session is one of `user`'s and has not ended by `now`.
    pub fn is_live_of(
        &self,
        user: UserId,
        lifetimes: SessionLifetimes,
        now: OffsetDateTime,
    ) -> bool {
        self.user == user && self.ended(lifetimes, now).is_none()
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

    const MICROSECOND: Duration = Duration::MICROSECOND;

    /// Whether a query that binds the two instants of `live_after` takes the session, as the
    /// session store writes it.
    fn is_listed(session: &Session, lifetimes: SessionLifetimes, now: OffsetDateTime) -> bool {
        let after = lifetimes.live_after(now);
        !session.revoked
            && session.created_at > after.created_at
            && session.last_used_at > after.last_used_at
    }

    #[test]
    fn the_two_instants_of_a_query_agree_with_the_end_at_each_boundary() {
        let lifetimes = SessionLifetimes::STANDARD;
        let idle = session(at(0), at(10 * DAY));
        let absolute = session(at(0), at(89 * DAY));

        for (session, end) in [(&idle, at(40 * DAY)), (&absolute, at(90 * DAY))] {
            for (now, live) in [
                (end - MICROSECOND, true),
                (end, false),
                (end + MICROSECOND, false),
            ] {
                assert_eq!(ended(session, now).is_none(), live, "{now}");
                assert_eq!(is_listed(session, lifetimes, now), live, "{now}");
            }
        }
    }

    #[test]
    fn a_lifetime_longer_than_the_calendar_ends_no_session_by_either_form() {
        let endless = SessionLifetimes {
            idle: Duration::MAX,
            absolute: Duration::MAX,
        };
        let session = session(at(0), at(0));
        let last = time::PrimitiveDateTime::MAX.assume_utc();

        for now in [at(0), last] {
            assert_eq!(session.ended(endless, now), None);
            assert!(is_listed(&session, endless, now));
        }
    }

    #[test]
    fn a_live_session_is_its_user_s_alone_and_no_longer_once_it_ends() {
        let session = session(at(0), at(0));
        let is_live_of = |session: &Session, user, now| {
            session.is_live_of(user, SessionLifetimes::STANDARD, now)
        };

        assert!(is_live_of(&session, session.user, at(30 * DAY - 1)));
        assert!(!is_live_of(&session, UserId::generate(), at(0)));
        assert!(!is_live_of(&session, session.user, at(30 * DAY)));
        let revoked = Session {
            revoked: true,
            ..session.clone()
        };
        assert!(!is_live_of(&revoked, session.user, at(0)));
    }
}
