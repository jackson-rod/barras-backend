//! What a sign-in answers (BAR-14 spec §3.11): `SignedIn`, its `Me` and its access token.

use std::fmt;

use barras_kernel::{Entitlements, PersonName, PhoneNumber, Role, UserId};
use time::{Duration, OffsetDateTime};

use super::consent::ConsentVersion;
use super::email_address::EmailAddress;
use super::refresh_token::RefreshToken;

/// How long an access token lives (ADR-0038).
pub const ACCESS_TOKEN_LIFETIME: Duration = Duration::minutes(15);

/// An access token as issued: the signed text and its expiry. `Debug` hides the text.
#[derive(Clone, PartialEq, Eq)]
pub struct IssuedToken {
    pub token: String,
    pub expires_at: OffsetDateTime,
}

impl fmt::Debug for IssuedToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IssuedToken")
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

/// The signed-in user, as the app shows them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Me {
    pub id: UserId,
    pub email: EmailAddress,
    pub role: Role,
    pub entitlements: Entitlements,
    /// The latest version the user accepted.
    pub consent_version: ConsentVersion,
    /// Whether that version is the current one.
    pub consent_current: bool,
    pub created_at: OffsetDateTime,
    /// Empty until the person saves onboarding's first step (BAR-96 spec §3.4).
    pub name: Option<PersonName>,
    /// Empty unless the person gave one with their name.
    pub phone: Option<PhoneNumber>,
    /// When the deletion the person asked for is due, while one is pending (BAR-97 spec §3.19).
    pub deletion_due_at: Option<OffsetDateTime>,
}

/// What a sign-in, a sign-up or a refresh answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedIn {
    pub access_token: IssuedToken,
    pub refresh_token: RefreshToken,
    /// Whether this sign-in created the account.
    pub new_user: bool,
    pub user: Me,
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACCESS: &str = "eyJhbGciOiJFZERTQSJ9.e30.c2lnbmF0dXJl";
    const REFRESH: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJ0189-_Q";
    const NAME: &str = "Ana María";
    const PHONE: &str = "+573001234567";

    fn signed_in() -> SignedIn {
        let at = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
        SignedIn {
            access_token: IssuedToken {
                token: ACCESS.to_owned(),
                expires_at: at,
            },
            refresh_token: RefreshToken::parse(REFRESH).unwrap(),
            new_user: true,
            user: Me {
                id: UserId::generate(),
                email: EmailAddress::parse("ana@example.com").unwrap(),
                role: Role::Trader,
                entitlements: Entitlements::lite(),
                consent_version: ConsentVersion::parse("draft-1").unwrap(),
                consent_current: true,
                created_at: at,
                name: Some(PersonName::parse(NAME).unwrap()),
                phone: Some(PhoneNumber::parse(PHONE).unwrap()),
                deletion_due_at: None,
            },
        }
    }

    #[test]
    fn debug_shows_neither_token_nor_the_person_s_details() {
        let shown = format!("{:?}", signed_in());
        assert!(
            !shown.contains(ACCESS) && !shown.contains(REFRESH),
            "{shown}"
        );
        assert!(!shown.contains(NAME) && !shown.contains(PHONE), "{shown}");
        assert!(shown.contains("expires_at"));
    }
}
