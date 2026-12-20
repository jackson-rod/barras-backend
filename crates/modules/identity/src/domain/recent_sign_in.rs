//! The rule of a recent sign-in (BAR-95 plan, Q2): a step that a stolen access token must not
//! take, as registering or removing a passkey, asks that the token's session started at most
//! `RECENT_SIGN_IN` ago. The time is the session's start, which every refresh keeps, so a stolen
//! refresh token never makes a sign-in recent.

use time::{Duration, OffsetDateTime};

use super::errors::IdentityError;

/// How old a sign-in may be for a step that asks for a recent one.
pub const RECENT_SIGN_IN: Duration = Duration::minutes(10);

/// Whether a session that started at `signed_in_at` is recent at `now`. `None`, a token that
/// does not say when its session started, counts as an old sign-in. A sign-in ahead of `now`,
/// by another task's clock, passes.
///
/// # Errors
///
/// `RecentSignInRequired` unless the sign-in is at most `RECENT_SIGN_IN` old.
pub fn check(
    signed_in_at: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> Result<(), IdentityError> {
    match signed_in_at {
        Some(signed_in_at) if now - signed_in_at <= RECENT_SIGN_IN => Ok(()),
        _ => Err(IdentityError::RecentSignInRequired),
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    fn now() -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap()
    }

    fn refusal(signed_in_at: Option<OffsetDateTime>) -> Option<&'static str> {
        check(signed_in_at, now()).err().map(|error| error.code())
    }

    #[test]
    fn a_token_that_does_not_say_when_it_signed_in_is_refused() {
        assert_eq!(refusal(None), Some("RECENT_SIGN_IN_REQUIRED"));
    }

    #[test]
    fn a_sign_in_ten_minutes_old_passes() {
        assert_eq!(refusal(Some(now() - RECENT_SIGN_IN)), None);
    }

    #[test]
    fn a_sign_in_a_second_older_than_ten_minutes_is_refused() {
        let signed_in_at = now() - RECENT_SIGN_IN - Duration::seconds(1);

        assert_eq!(refusal(Some(signed_in_at)), Some("RECENT_SIGN_IN_REQUIRED"));
    }

    #[test]
    fn a_sign_in_ahead_of_now_passes() {
        assert_eq!(refusal(Some(now() + Duration::minutes(1))), None);
    }
}
