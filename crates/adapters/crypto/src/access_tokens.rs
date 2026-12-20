//! `AccessTokens`: the access tokens of BAR-14 spec §3.4, JWTs signed with EdDSA.

use barras_identity::domain::errors::IdentityError;
use barras_identity::domain::sign_in::{ACCESS_TOKEN_LIFETIME, IssuedToken};
use barras_identity::ports::AccessTokenIssuer;
use barras_kernel::{
    AccessTokenVerifier, AuthError, Entitlements, Plan, Principal, Role, SessionId, UserId,
};
use jsonwebtoken::{Algorithm, Header, Validation};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::keys::AccessTokenKeys;

/// Who issues the tokens: `barras-api`, named in code so that no domain is (BAR-14 spec §3.4).
pub(crate) const ISSUER: &str = "barras-api";
/// Whom they are for: the app.
pub(crate) const AUDIENCE: &str = "barras-app";
/// The header's `typ`, which tells an access token from any other JWT (RFC 9068 §2.1).
const TYPE: &str = "at+jwt";

/// Signs access tokens with the first key of `API_ACCESS_TOKEN_KEYS`, and verifies them with
/// the key their `kid` names. No `Debug`: it holds the private keys.
pub struct AccessTokens {
    keys: AccessTokenKeys,
    validation: Validation,
}

/// The claims of an access token. Each has one type: a token whose claim has another fails to
/// deserialize, so it is refused.
#[derive(Serialize, Deserialize)]
struct Claims {
    sub: String,
    sid: String,
    role: String,
    plan: String,
    /// When the plan ends, if it does: Lite never does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    plan_exp: Option<i64>,
    /// When the token's session started, OpenID Connect's name for the time of the sign-in.
    /// Written on every token; read as optional and left out of the required claims, so that a
    /// token issued before it existed verifies as an old sign-in.
    #[serde(default)]
    auth_time: Option<i64>,
    iat: i64,
    exp: i64,
    iss: String,
    aud: String,
}

impl AccessTokens {
    #[must_use]
    pub fn new(keys: AccessTokenKeys) -> Self {
        let mut validation = Validation::new(Algorithm::EdDSA);
        // The expiry is checked against the `now` the caller gives, not the system's clock.
        validation.validate_exp = false;
        // No check reads it while both time checks are off; set so that turning one on never brings
        // the library's default of 60 seconds.
        validation.leeway = 0;
        validation.set_issuer(&[ISSUER]);
        validation.set_audience(&[AUDIENCE]);
        validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
        Self { keys, validation }
    }

    /// The header's key, when the header is one this issuer writes.
    fn key_of(&self, token: &str) -> Option<&jsonwebtoken::DecodingKey> {
        let header = jsonwebtoken::decode_header(token).ok()?;
        if header.alg != Algorithm::EdDSA || header.typ.as_deref() != Some(TYPE) {
            return None;
        }
        self.keys
            .find(header.kid.as_deref()?)
            .map(|key| &key.decoding)
    }
}

impl AccessTokenIssuer for AccessTokens {
    fn issue(
        &self,
        user: UserId,
        session: SessionId,
        role: Role,
        entitlements: Entitlements,
        signed_in_at: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Result<IssuedToken, IdentityError> {
        // In whole seconds, as the token carries them, so that `expires_at` is the token's `exp`.
        let iat = now.unix_timestamp();
        let exp = iat + ACCESS_TOKEN_LIFETIME.whole_seconds();
        let expires_at = OffsetDateTime::from_unix_timestamp(exp)
            .map_err(|_| IdentityError::Unavailable("the token's expiry is out of range".into()))?;
        let claims = Claims {
            sub: user.to_string(),
            sid: session.to_string(),
            role: role.code().to_owned(),
            plan: entitlements.plan().code().to_owned(),
            plan_exp: entitlements
                .expires_at()
                .map(OffsetDateTime::unix_timestamp),
            auth_time: Some(signed_in_at.unix_timestamp()),
            iat,
            exp,
            iss: ISSUER.to_owned(),
            aud: AUDIENCE.to_owned(),
        };
        let signing = self.keys.signing();
        let mut header = Header::new(Algorithm::EdDSA);
        header.typ = Some(TYPE.to_owned());
        header.kid = Some(signing.kid.clone());
        let token = jsonwebtoken::encode(&header, &claims, &signing.encoding).map_err(|_| {
            IdentityError::Unavailable("the access token could not be signed".into())
        })?;
        Ok(IssuedToken { token, expires_at })
    }
}

impl AccessTokenVerifier for AccessTokens {
    fn verify(&self, token: &str, now: OffsetDateTime) -> Result<Principal, AuthError> {
        let key = self.key_of(token).ok_or(AuthError::Invalid)?;
        let claims = jsonwebtoken::decode::<Claims>(token, key, &self.validation)
            .map_err(|_| AuthError::Invalid)?
            .claims;
        let expires_at = timestamp(claims.exp)?;
        // A token is valid before its `exp` alone (RFC 7519 §4.1.4).
        if now >= expires_at {
            return Err(AuthError::Expired);
        }
        principal(&claims, expires_at)
    }
}

/// The principal an unexpired token's claims name, or `Invalid` when one of them is not a value
/// of its kind.
fn principal(claims: &Claims, expires_at: OffsetDateTime) -> Result<Principal, AuthError> {
    let plan_end = claims.plan_exp.map(timestamp).transpose()?;
    Ok(Principal {
        user_id: UserId::parse(&claims.sub).map_err(|_| AuthError::Invalid)?,
        session_id: SessionId::parse(&claims.sid).map_err(|_| AuthError::Invalid)?,
        role: Role::from_code(&claims.role).ok_or(AuthError::Invalid)?,
        entitlements: Entitlements::new(
            Plan::from_code(&claims.plan).ok_or(AuthError::Invalid)?,
            plan_end,
        ),
        expires_at,
        signed_in_at: claims.auth_time.map(timestamp).transpose()?,
    })
}

fn timestamp(seconds: i64) -> Result<OffsetDateTime, AuthError> {
    OffsetDateTime::from_unix_timestamp(seconds).map_err(|_| AuthError::Invalid)
}
