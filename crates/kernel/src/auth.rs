//! The port that tells who an access token belongs to, and what the token says of them.

use thiserror::Error;
use time::OffsetDateTime;

use crate::access::Permission;
use crate::entitlements::Entitlements;
use crate::error::{AppError, ErrorKind};
use crate::id::{SessionId, UserId};

#[cfg(any(test, feature = "testing"))]
pub use fixed::FixedTokens;

/// A role a user holds. Barras has one, Trader, so every user is a trader (design §1); a new
/// role, and the permissions it grants, comes only through a decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    Trader,
}

impl Role {
    pub const ALL: &'static [Self] = &[Self::Trader];

    /// The permissions the role grants, each named: a permission added to the catalog is
    /// granted to no role until its stage names it here.
    pub const fn permissions(self) -> &'static [Permission] {
        match self {
            Self::Trader => &[
                Permission::AccountRead,
                Permission::AccountWrite,
                Permission::SettingsRead,
                Permission::SettingsWrite,
                Permission::CapitalRead,
                Permission::CapitalWrite,
                Permission::BudgetsRead,
                Permission::BudgetsWrite,
                Permission::GoalsRead,
                Permission::GoalsWrite,
                Permission::MarketsRead,
                Permission::MarketsWrite,
                Permission::NewsRead,
                Permission::IndicatorsRead,
            ],
        }
    }

    /// The stable code of the role, as `barras.roles` and the access token hold it. It is
    /// public API, like an error code.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Trader => "trader",
        }
    }

    /// The role whose code is `code`, or `None` for a code no role has.
    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|role| role.code() == code)
    }
}

/// Who an access token belongs to, as the token says. The role and the entitlements travel in
/// it, so that no request reads the database to authorise (ADR-0010).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Principal {
    pub user_id: UserId,
    /// The session the token was issued for, which tells the phone that asks from the person's
    /// other ones.
    pub session_id: SessionId,
    pub role: Role,
    pub entitlements: Entitlements,
    /// The instant the token is no longer accepted.
    pub expires_at: OffsetDateTime,
    /// When the token's session started: its sign-in, which every refresh keeps. `None` for a
    /// token issued before the token carried it, which counts as an old sign-in.
    pub signed_in_at: Option<OffsetDateTime>,
}

/// Why a token was refused. Neither message quotes the token: an error's text reaches the
/// client and the log, and a token is a credential (ADR-0038, ADR-0015).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AuthError {
    /// Not a token the verifier accepts: malformed, signed with another key, or for another
    /// audience.
    #[error("the access token is not valid")]
    Invalid,
    /// A token the verifier accepts, whose expiry has come.
    #[error("the access token has expired")]
    Expired,
}

impl AppError for AuthError {
    fn code(&self) -> &'static str {
        match self {
            Self::Invalid => "UNAUTHENTICATED",
            Self::Expired => "TOKEN_EXPIRED",
        }
    }

    fn kind(&self) -> ErrorKind {
        ErrorKind::Unauthenticated
    }
}

/// The port every adapter that authenticates a request or a socket asks who a token belongs
/// to. Synchronous: checking a signed token reads no network and no database.
pub trait AccessTokenVerifier: Send + Sync {
    /// The principal of `token` at `now`: `Expired` once the token's expiry has come, `Invalid`
    /// for a token the verifier does not accept at all.
    fn verify(&self, token: &str, now: OffsetDateTime) -> Result<Principal, AuthError>;
}

/// The verifier of a binary that cannot verify tokens yet: it refuses every one, the empty one
/// included, so that nothing authenticates until identity lands (BAR-15).
#[derive(Debug, Clone, Copy, Default)]
pub struct RefuseEveryToken;

impl AccessTokenVerifier for RefuseEveryToken {
    fn verify(&self, _token: &str, _now: OffsetDateTime) -> Result<Principal, AuthError> {
        Err(AuthError::Invalid)
    }
}

#[cfg(any(test, feature = "testing"))]
mod fixed {
    use std::collections::HashMap;

    use time::OffsetDateTime;

    use super::{AccessTokenVerifier, AuthError, Principal};

    /// A verifier for tests: it knows the tokens it was given, each with its principal. Any
    /// other token is `Invalid`, and a known one is `Expired` from its principal's expiry on.
    #[derive(Debug, Clone, Default)]
    pub struct FixedTokens {
        principals: HashMap<String, Principal>,
    }

    impl FixedTokens {
        pub fn new() -> Self {
            Self::default()
        }

        /// Adds `token`, which belongs to `principal`. A token given twice keeps the last.
        pub fn with(mut self, token: impl Into<String>, principal: Principal) -> Self {
            self.principals.insert(token.into(), principal);
            self
        }
    }

    impl AccessTokenVerifier for FixedTokens {
        fn verify(&self, token: &str, now: OffsetDateTime) -> Result<Principal, AuthError> {
            let principal = self.principals.get(token).ok_or(AuthError::Invalid)?;
            if now >= principal.expires_at {
                return Err(AuthError::Expired);
            }
            Ok(*principal)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use time::Duration;

    use super::*;
    use crate::entitlements::Plan;

    const ALICE_TOKEN: &str = "token-of-alice";
    const BOB_TOKEN: &str = "token-of-bob";

    fn expiry() -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap()
    }

    fn alice() -> Principal {
        Principal {
            user_id: UserId::generate(),
            session_id: SessionId::parse("0193a5b8-7c2e-7d4f-8a1b-000000000001").unwrap(),
            role: Role::Trader,
            entitlements: Entitlements::new(Plan::Pro, None),
            expires_at: expiry(),
            signed_in_at: Some(expiry() - Duration::minutes(15)),
        }
    }

    fn bob() -> Principal {
        Principal {
            user_id: UserId::generate(),
            session_id: SessionId::parse("0193a5b8-7c2e-7d4f-8a1b-000000000002").unwrap(),
            role: Role::Trader,
            entitlements: Entitlements::lite(),
            expires_at: expiry() + Duration::minutes(10),
            signed_in_at: None,
        }
    }

    #[test]
    fn each_refusal_keeps_its_code_and_is_unauthenticated() {
        for (error, code) in [
            (AuthError::Invalid, "UNAUTHENTICATED"),
            (AuthError::Expired, "TOKEN_EXPIRED"),
        ] {
            assert_eq!(error.code(), code);
            assert_eq!(error.kind(), ErrorKind::Unauthenticated, "{code}");
            assert!(!error.to_string().is_empty(), "{code}");
        }
    }

    #[test]
    fn refusing_every_token_refuses_the_empty_one_too() {
        for token in [
            "",
            " ",
            ALICE_TOKEN,
            "eyJhbGciOiJFZERTQSJ9.e30.c2lnbmF0dXJl",
        ] {
            for now in [expiry() - Duration::minutes(5), expiry()] {
                assert_eq!(
                    RefuseEveryToken.verify(token, now),
                    Err(AuthError::Invalid),
                    "{token:?} at {now}"
                );
            }
        }
    }

    #[test]
    fn a_known_token_names_its_principal_until_its_expiry() {
        let (alice, bob) = (alice(), bob());
        let verifier = FixedTokens::new()
            .with(ALICE_TOKEN, alice)
            .with(BOB_TOKEN.to_owned(), bob);

        for now in [
            expiry() - Duration::minutes(15),
            expiry() - Duration::nanoseconds(1),
        ] {
            assert_eq!(verifier.verify(ALICE_TOKEN, now), Ok(alice), "{now}");
            assert_eq!(verifier.verify(BOB_TOKEN, now), Ok(bob), "{now}");
        }
    }

    #[test]
    fn a_known_token_is_expired_from_its_expiry_on() {
        let verifier = FixedTokens::new().with(ALICE_TOKEN, alice());

        for now in [
            expiry(),
            expiry() + Duration::seconds(1),
            expiry() + Duration::days(1),
        ] {
            assert_eq!(
                verifier.verify(ALICE_TOKEN, now),
                Err(AuthError::Expired),
                "{now}"
            );
        }
    }

    #[test]
    fn each_token_expires_at_the_expiry_of_its_own_principal() {
        let bob = bob();
        let verifier = FixedTokens::new()
            .with(ALICE_TOKEN, alice())
            .with(BOB_TOKEN, bob);

        assert_eq!(
            verifier.verify(ALICE_TOKEN, expiry()),
            Err(AuthError::Expired)
        );
        assert_eq!(verifier.verify(BOB_TOKEN, expiry()), Ok(bob));
    }

    #[test]
    fn an_unknown_token_is_invalid_whatever_the_time() {
        let verifier = FixedTokens::new().with(ALICE_TOKEN, alice());

        for token in [
            "",
            "token-of-alic",
            "TOKEN-OF-ALICE",
            " token-of-alice",
            BOB_TOKEN,
        ] {
            for now in [
                expiry() - Duration::minutes(5),
                expiry() + Duration::minutes(5),
            ] {
                assert_eq!(
                    verifier.verify(token, now),
                    Err(AuthError::Invalid),
                    "{token:?} at {now}"
                );
            }
        }
        let empty = FixedTokens::default();
        assert_eq!(
            empty.verify(ALICE_TOKEN, expiry() - Duration::minutes(5)),
            Err(AuthError::Invalid)
        );
    }

    #[test]
    fn a_token_given_twice_keeps_the_last_principal() {
        let bob = bob();
        let verifier = FixedTokens::new()
            .with(ALICE_TOKEN, alice())
            .with(ALICE_TOKEN, bob);

        assert_eq!(verifier.verify(ALICE_TOKEN, expiry()), Ok(bob));
    }

    #[test]
    fn no_refusal_quotes_the_token() {
        let fixed = FixedTokens::new().with(ALICE_TOKEN, alice());
        let verifiers: [&dyn AccessTokenVerifier; 2] = [&RefuseEveryToken, &fixed];
        for verifier in verifiers {
            for token in [ALICE_TOKEN, BOB_TOKEN] {
                for now in [
                    expiry() - Duration::minutes(5),
                    expiry() + Duration::minutes(5),
                ] {
                    let Err(error) = verifier.verify(token, now) else {
                        continue;
                    };
                    let message = error.to_string();
                    assert!(!message.contains(token), "{message}");
                    assert!(!format!("{error:?}").contains(token), "{error:?}");
                }
            }
        }
    }

    #[test]
    fn a_verifier_is_usable_as_the_port_behind_an_arc() {
        let alice = alice();
        let ports: [Arc<dyn AccessTokenVerifier>; 2] = [
            Arc::new(RefuseEveryToken),
            Arc::new(FixedTokens::new().with(ALICE_TOKEN, alice)),
        ];
        let before = expiry() - Duration::minutes(1);

        let verified: Vec<Result<Principal, AuthError>> = ports
            .iter()
            .map(|port| port.verify(ALICE_TOKEN, before))
            .collect();

        assert_eq!(verified, [Err(AuthError::Invalid), Ok(alice)]);
    }

    #[test]
    fn a_role_round_trips_through_its_code() {
        assert_eq!(Role::Trader.code(), "trader");
        assert_eq!(Role::from_code("trader"), Some(Role::Trader));
    }

    #[test]
    fn an_unknown_role_code_is_none() {
        for code in ["", "TRADER", "admin", "trader "] {
            assert_eq!(Role::from_code(code), None, "{code:?}");
        }
    }

    /// The roles of design §1. The `match` has no wildcard arm, so a new role does not compile
    /// until it has its row here; list it in `Role::ALL` as well.
    fn expected_code(role: Role) -> &'static str {
        match role {
            Role::Trader => "trader",
        }
    }

    #[test]
    fn all_lists_each_role_once_with_its_code() {
        assert_eq!(Role::ALL, [Role::Trader]);
        for role in Role::ALL {
            assert_eq!(role.code(), expected_code(*role));
        }
    }

    #[test]
    fn a_trader_is_granted_their_account_settings_capital_markets_news_and_indicators() {
        assert_eq!(
            Role::Trader.permissions(),
            [
                Permission::AccountRead,
                Permission::AccountWrite,
                Permission::SettingsRead,
                Permission::SettingsWrite,
                Permission::CapitalRead,
                Permission::CapitalWrite,
                Permission::BudgetsRead,
                Permission::BudgetsWrite,
                Permission::GoalsRead,
                Permission::GoalsWrite,
                Permission::MarketsRead,
                Permission::MarketsWrite,
                Permission::NewsRead,
                Permission::IndicatorsRead,
            ]
        );
    }
}
