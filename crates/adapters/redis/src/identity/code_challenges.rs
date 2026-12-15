//! The email codes' challenges: each address's live code, kept as its digest with the attempts it
//! has had and the consent version it was asked under, and each address's wrong guesses in a
//! window, both on Valkey's clock (BAR-14 spec §3.2; BAR-15 plan, refinements 22 and 28).

use async_trait::async_trait;
use barras_identity::domain::code::Guesses;
use barras_identity::domain::consent::ConsentVersion;
use barras_identity::domain::digests::{AddressDigest, CodeDigest};
use barras_identity::domain::errors::IdentityError;
use barras_identity::ports::{Attempt, CodeChallenges};
use redis::{FromRedisValue, Script, Value};
use time::Duration;

use crate::ValkeyError;
use crate::client::Commands;
use crate::wire::hex_of;

/// The prefix of each address's challenge, `barras:auth:code:{address digest}`.
const CHALLENGE_PREFIX: &str = "barras:auth:code:";

/// The prefix of the keys that count each address's wrong guesses, one a window:
/// `barras:auth:wrong:{address digest}:{window}`.
const WRONG_PREFIX: &str = "barras:auth:wrong:";

/// The longest time the scripts are handed, in milliseconds: Lua counts in doubles, which hold
/// every whole number up to 2^53 exactly, about 285,000 years.
const MOST_MS: i64 = (1 << 53) - 1;

/// Replaces the address's challenge with a new code, its attempts at zero, in one step.
///
/// KEYS[1] the challenge. ARGV[1] the code's digest, in hex; ARGV[2] the consent version;
/// ARGV[3] its lifetime, in milliseconds.
const STORE: &str = r"
redis.call('DEL', KEYS[1])
redis.call('HSET', KEYS[1], 'code', ARGV[1], 'attempts', 0, 'consent', ARGV[2])
redis.call('PEXPIRE', KEYS[1], ARGV[3])
return 1
";

/// Weighs one guess at the address's challenge, in one step, and answers `{'none'}` without a
/// challenge, `{'locked', ms left of the window}` once the address's wrong guesses of the window
/// reached their limit, `{'signed', consent}` for the right code, which ends the challenge, or
/// `{'wrong', attempts left}`, which ends it when none is left. Only a guess at a live challenge
/// below the limit spends an attempt, and only a wrong one counts in the window. Every read comes
/// before the first write, since a script that fails halfway keeps what it wrote.
///
/// KEYS[1] the challenge; KEYS[2] the prefix of the address's windows, to which the script adds
/// the window's number, which only Valkey's clock gives. The adapter talks to one Valkey, never a
/// cluster, where a script may only touch the keys it is given. ARGV[1] the guess's digest, in
/// hex; ARGV[2] the attempts a code allows; ARGV[3] the wrong guesses a window allows; ARGV[4]
/// the window's length, in milliseconds.
const ATTEMPT: &str = r"
local stored = redis.call('HMGET', KEYS[1], 'code', 'consent')
if not stored[1] then return {'none'} end
local time = redis.call('TIME')
local now = tonumber(time[1]) * 1000 + math.floor(tonumber(time[2]) / 1000)
local length = tonumber(ARGV[4])
local window = math.floor(now / length)
local wrong = KEYS[2] .. ':' .. string.format('%d', window)
local left_of_window = (window + 1) * length - now
local wrong_so_far = tonumber(redis.call('GET', wrong)) or 0
if wrong_so_far >= tonumber(ARGV[3]) then return {'locked', left_of_window} end
local attempts = redis.call('HINCRBY', KEYS[1], 'attempts', 1)
if stored[1] == ARGV[1] then
  redis.call('DEL', KEYS[1])
  return {'signed', stored[2]}
end
if redis.call('INCR', wrong) == 1 then redis.call('PEXPIRE', wrong, left_of_window) end
local left = tonumber(ARGV[2]) - attempts
if left <= 0 then
  redis.call('DEL', KEYS[1])
  left = 0
end
return {'wrong', left}
";

/// The email codes' challenges in Valkey. Cloning shares the connection.
#[derive(Clone)]
pub struct ValkeyCodeChallenges {
    commands: Commands,
    store: Script,
    attempt: Script,
}

impl ValkeyCodeChallenges {
    pub(crate) fn new(commands: Commands) -> Self {
        Self {
            commands,
            store: Script::new(STORE),
            attempt: Script::new(ATTEMPT),
        }
    }

    async fn store_code(
        &self,
        address: &AddressDigest,
        code: &CodeDigest,
        consent: &ConsentVersion,
        lifetime: Duration,
    ) -> Result<(), ValkeyError> {
        let _: i64 = self
            .commands
            .invoke(
                self.store
                    .key(challenge_of(address))
                    .arg(hex_of(code.as_bytes()))
                    .arg(consent.as_str())
                    .arg(ms_of(lifetime)),
            )
            .await?;
        Ok(())
    }

    async fn weigh(
        &self,
        address: &AddressDigest,
        code: &CodeDigest,
        guesses: Guesses,
    ) -> Result<Attempt, ValkeyError> {
        let answer: Value = self
            .commands
            .invoke(
                self.attempt
                    .key(challenge_of(address))
                    .key(format!("{WRONG_PREFIX}{}", hex_of(address.as_bytes())))
                    .arg(hex_of(code.as_bytes()))
                    .arg(guesses.per_code)
                    .arg(guesses.wrong_per_window)
                    .arg(ms_of(guesses.window)),
            )
            .await?;
        attempt_of(answer)
    }
}

#[async_trait]
impl CodeChallenges for ValkeyCodeChallenges {
    async fn store(
        &self,
        address: AddressDigest,
        code: CodeDigest,
        consent: ConsentVersion,
        lifetime: Duration,
    ) -> Result<(), IdentityError> {
        self.store_code(&address, &code, &consent, lifetime)
            .await
            .map_err(unavailable)
    }

    /// An attempt can land and still answer [`IdentityError::SignInUnavailable`], when Valkey ran
    /// it but its answer came after the second: a right code is then spent, and the person asks
    /// for another, as after any outage.
    async fn attempt(
        &self,
        address: AddressDigest,
        code: CodeDigest,
        guesses: Guesses,
    ) -> Result<Attempt, IdentityError> {
        self.weigh(&address, &code, guesses)
            .await
            .map_err(unavailable)
    }
}

/// Sign-in cannot go on while Valkey does not answer as it should (BAR-14 spec §3.10).
pub(crate) fn unavailable(error: ValkeyError) -> IdentityError {
    IdentityError::SignInUnavailable(Box::new(error))
}

fn challenge_of(address: &AddressDigest) -> String {
    format!("{CHALLENGE_PREFIX}{}", hex_of(address.as_bytes()))
}

/// `duration` in whole milliseconds, at least one, since Valkey refuses an expiry of zero and Lua
/// cannot divide by it, and at most [`MOST_MS`].
pub(crate) fn ms_of(duration: Duration) -> i64 {
    let ms = duration.whole_milliseconds().clamp(1, i128::from(MOST_MS));
    i64::try_from(ms).unwrap_or(MOST_MS)
}

/// What the attempt script answered, read.
fn attempt_of(answer: Value) -> Result<Attempt, ValkeyError> {
    let Value::Array(parts) = answer else {
        return Err(ValkeyError::unreadable(
            "the attempt answered something other than a list",
        ));
    };
    let mut parts = parts.into_iter();
    let kind = parts
        .next()
        .ok_or_else(|| ValkeyError::unreadable("the attempt answered an empty list"))?;
    let attempt = attempt_named(&String::from_redis_value(kind)?, parts.next())?;
    if parts.next().is_some() {
        return Err(ValkeyError::unreadable(
            "the attempt answered a list of another length",
        ));
    }
    Ok(attempt)
}

/// The attempt of the kind the script named, with the value that follows it, if any.
fn attempt_named(kind: &str, value: Option<Value>) -> Result<Attempt, ValkeyError> {
    match (kind, value) {
        ("none", None) => Ok(Attempt::NoChallenge),
        ("signed", Some(consent)) => consent_of(consent).map(Attempt::Signed),
        ("wrong", Some(left)) => Ok(Attempt::Wrong {
            attempts_left: u32::from_redis_value(left)?,
        }),
        ("locked", Some(left)) => Ok(Attempt::Locked {
            retry_after: std::time::Duration::from_millis(u64::from_redis_value(left)?),
        }),
        _ => Err(ValkeyError::unreadable(
            "the attempt answered an unknown kind",
        )),
    }
}

/// The consent version a challenge was stored with.
fn consent_of(value: Value) -> Result<ConsentVersion, ValkeyError> {
    ConsentVersion::parse(&String::from_redis_value(value)?)
        .map_err(|_| ValkeyError::unreadable("a challenge's consent is not a consent version"))
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    fn bulk(text: &str) -> Value {
        Value::BulkString(text.as_bytes().to_vec())
    }

    fn answer(parts: Vec<Value>) -> Value {
        Value::Array(parts)
    }

    #[test]
    fn each_kind_of_answer_is_read_as_its_attempt() {
        assert_eq!(
            attempt_of(answer(vec![bulk("none")])).unwrap(),
            Attempt::NoChallenge
        );
        assert_eq!(
            attempt_of(answer(vec![bulk("signed"), bulk("draft-1")])).unwrap(),
            Attempt::Signed(ConsentVersion::parse("draft-1").unwrap())
        );
        assert_eq!(
            attempt_of(answer(vec![bulk("wrong"), Value::Int(3)])).unwrap(),
            Attempt::Wrong { attempts_left: 3 }
        );
        assert_eq!(
            attempt_of(answer(vec![bulk("wrong"), Value::Int(0)])).unwrap(),
            Attempt::Wrong { attempts_left: 0 }
        );
        assert_eq!(
            attempt_of(answer(vec![bulk("locked"), Value::Int(1500)])).unwrap(),
            Attempt::Locked {
                retry_after: std::time::Duration::from_millis(1500)
            }
        );
    }

    #[test]
    fn an_answer_the_script_did_not_give_is_unreadable() {
        for bad in [
            bulk("none"),
            answer(vec![]),
            answer(vec![Value::Int(1)]),
            answer(vec![bulk("none"), Value::Nil]),
            answer(vec![bulk("signed")]),
            answer(vec![bulk("signed"), Value::Nil]),
            answer(vec![bulk("signed"), bulk("")]),
            answer(vec![bulk("wrong"), Value::Int(-1)]),
            answer(vec![bulk("wrong"), bulk("three")]),
            answer(vec![bulk("wrong"), Value::Int(3), Value::Int(3)]),
            answer(vec![bulk("locked"), Value::Int(-1)]),
            answer(vec![bulk("later"), Value::Int(1)]),
        ] {
            let error = attempt_of(bad.clone()).unwrap_err();
            assert!(
                matches!(error, ValkeyError::Unreadable(_)),
                "{bad:?} gave {error:?}"
            );
        }
    }

    #[test]
    fn a_duration_is_handed_in_whole_milliseconds_from_one_to_the_most_lua_holds() {
        assert_eq!(ms_of(Duration::minutes(10)), 600_000);
        assert_eq!(ms_of(Duration::milliseconds(1500)), 1500);
        assert_eq!(ms_of(Duration::microseconds(1999)), 1);
        assert_eq!(ms_of(Duration::ZERO), 1);
        assert_eq!(ms_of(Duration::seconds(-5)), 1);
        assert_eq!(ms_of(Duration::MAX), MOST_MS);
    }

    #[test]
    fn an_address_s_keys_are_named_by_its_digest_in_hex() {
        let address = AddressDigest::from_bytes([0xab; 32]);

        assert_eq!(
            challenge_of(&address),
            format!("barras:auth:code:{}", "ab".repeat(32))
        );
    }

    #[test]
    fn a_failure_of_valkey_is_sign_in_unavailable_with_it_as_its_source() {
        let error = unavailable(ValkeyError::NoAnswerInTime);

        assert_eq!(error.code(), "SIGN_IN_UNAVAILABLE");
        let source = std::error::Error::source(&error).unwrap();
        assert_eq!(source.to_string(), ValkeyError::NoAnswerInTime.to_string());
    }
}
