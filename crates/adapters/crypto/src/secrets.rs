//! `RingSecrets`: the random values and the digests of BAR-14 spec §3.2 and §3.5 and of BAR-16
//! plan R1, on ring.

use barras_identity::domain::ceremony::CeremonyId;
use barras_identity::domain::code::Code;
use barras_identity::domain::digests::{AddressDigest, CodeDigest, NonceDigest, TokenHash};
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::domain::errors::IdentityError;
use barras_identity::domain::nonce::Nonce;
use barras_identity::domain::refresh_token::RefreshToken;
use barras_identity::ports::{Digester, SecretSource};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::hmac;
use ring::rand::{SecureRandom as _, SystemRandom};

use crate::keys::{HmacKey, array, sha256};

/// Draws from the operating system's random source, and digests under the key of
/// `API_HMAC_KEY`. No `Debug`: it holds the key.
pub struct RingSecrets {
    random: SystemRandom,
    hmac: hmac::Key,
}

impl RingSecrets {
    #[must_use]
    pub fn new(key: HmacKey) -> Self {
        Self {
            random: SystemRandom::new(),
            hmac: key.key,
        }
    }

    fn draw<const N: usize>(&self) -> Result<[u8; N], IdentityError> {
        let mut bytes = [0; N];
        self.random
            .fill(&mut bytes)
            .map_err(|_| IdentityError::Unavailable("the system's random source failed".into()))?;
        Ok(bytes)
    }

    /// 32 random bytes in base64url without padding: a refresh token's or a nonce's text.
    fn draw_base64url(&self) -> Result<String, IdentityError> {
        Ok(URL_SAFE_NO_PAD.encode(self.draw::<32>()?))
    }
}

/// The HMAC-SHA-256 of an address's canonical form under `key`: the message of the sign-in's
/// digest and of the retention digest alike (BAR-112 plan S9).
pub(crate) fn address_mac(key: &hmac::Key, address: &EmailAddress) -> [u8; 32] {
    array(hmac::sign(key, address.as_str().as_bytes()).as_ref())
}

/// The code a draw of 32 bits gives, or `None` for a draw to throw away: 2^32 is not a multiple
/// of a million, so the draws from the last whole million up are refused, and every code of six
/// digits is as likely as any other.
pub(crate) fn code_digits(draw: u32) -> Option<String> {
    const LAST_WHOLE_MILLION: u32 = 4_294_000_000;
    (draw < LAST_WHOLE_MILLION).then(|| format!("{:06}", draw % 1_000_000))
}

impl SecretSource for RingSecrets {
    fn code(&self) -> Result<Code, IdentityError> {
        // A draw is refused once in about 4,400, so this loop ends at once but for that chance.
        loop {
            if let Some(digits) = code_digits(u32::from_be_bytes(self.draw()?)) {
                return Code::parse(&digits)
                    .map_err(|error| IdentityError::Unavailable(error.into()));
            }
        }
    }

    fn refresh_token(&self) -> Result<RefreshToken, IdentityError> {
        RefreshToken::parse(&self.draw_base64url()?)
            .map_err(|error| IdentityError::Unavailable(error.into()))
    }

    fn nonce(&self) -> Result<Nonce, IdentityError> {
        Nonce::parse(&self.draw_base64url()?)
            .map_err(|error| IdentityError::Unavailable(error.into()))
    }

    fn ceremony(&self) -> Result<CeremonyId, IdentityError> {
        CeremonyId::parse(&self.draw_base64url()?)
            .map_err(|error| IdentityError::Unavailable(error.into()))
    }
}

impl Digester for RingSecrets {
    fn address(&self, address: &EmailAddress) -> AddressDigest {
        AddressDigest::from_bytes(address_mac(&self.hmac, address))
    }

    fn code(&self, address: &AddressDigest, code: &Code) -> CodeDigest {
        let mut context = hmac::Context::with_key(&self.hmac);
        context.update(address.as_bytes());
        context.update(code.as_str().as_bytes());
        CodeDigest::from_bytes(array(context.sign().as_ref()))
    }

    fn token(&self, token: &RefreshToken) -> TokenHash {
        TokenHash::from_bytes(sha256(token.as_str().as_bytes()))
    }

    /// Over the text the app sends, not the bytes it encodes: the app hands the provider the
    /// hex of the same digest (BAR-16 plan R1).
    fn nonce(&self, nonce: &Nonce) -> NonceDigest {
        NonceDigest::from_bytes(sha256(nonce.as_str().as_bytes()))
    }
}
