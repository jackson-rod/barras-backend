//! The nonces handed out for a sign-in with Apple or Google, each kept by its digest until it is
//! spent or its lifetime ends (BAR-16 plan R1, R2).

use async_trait::async_trait;
use barras_identity::domain::digests::NonceDigest;
use barras_identity::domain::errors::IdentityError;
use barras_identity::ports::NonceStore;
use redis::Value;
use time::Duration;

use super::code_challenges::{ms_of, unavailable};
use crate::ValkeyError;
use crate::client::Commands;

/// The prefix of each nonce's key, `barras:auth:nonce:{nonce digest}`.
const NONCE_PREFIX: &str = "barras:auth:nonce:";

/// The nonces in Valkey, one key each. Every step is one command, which Valkey runs whole, so
/// no script is needed: two sign-ins racing on one nonce cannot both spend it (BAR-16 plan R2).
/// Cloning shares the connection.
#[derive(Clone)]
pub struct ValkeyNonces {
    commands: Commands,
}

impl ValkeyNonces {
    pub(crate) fn new(commands: Commands) -> Self {
        Self { commands }
    }

    /// Keeps `nonce` for `lifetime` unless it is held already: `true` when it was kept.
    async fn keep(&self, nonce: &NonceDigest, lifetime: Duration) -> Result<bool, ValkeyError> {
        let mut command = redis::cmd("SET");
        command
            .arg(nonce_key(nonce))
            .arg(1)
            .arg("NX")
            .arg("PX")
            .arg(ms_of(lifetime));
        kept(self.commands.query(&command).await?)
    }

    /// Deletes `nonce`: `true` when it was held, since Valkey counts no expired key.
    async fn spend(&self, nonce: &NonceDigest) -> Result<bool, ValkeyError> {
        let mut command = redis::cmd("DEL");
        command.arg(nonce_key(nonce));
        let removed: i64 = self.commands.query(&command).await?;
        Ok(removed == 1)
    }
}

#[async_trait]
impl NonceStore for ValkeyNonces {
    /// A nonce held already is refused, not kept again: two draws of 32 random bytes that meet
    /// within a nonce's lifetime mean the random source has failed, and the nonce answered again
    /// would be promised past the expiry its key keeps.
    async fn store(&self, nonce: &NonceDigest, lifetime: Duration) -> Result<(), IdentityError> {
        if self.keep(nonce, lifetime).await.map_err(unavailable)? {
            Ok(())
        } else {
            Err(IdentityError::SignInUnavailable(
                "a nonce drawn is held already".into(),
            ))
        }
    }

    /// A consume can land and still answer [`IdentityError::SignInUnavailable`], when Valkey ran
    /// it but its answer came after the second: the nonce is then spent, and the person asks for
    /// another, as after any outage.
    async fn consume(&self, nonce: &NonceDigest) -> Result<bool, IdentityError> {
        self.spend(nonce).await.map_err(unavailable)
    }
}

fn nonce_key(nonce: &NonceDigest) -> String {
    format!("{NONCE_PREFIX}{}", nonce.to_hex())
}

/// What `SET … NX` answered, read: `OK` when it kept the value, nil when the key was there. The
/// ceremonies' store reads it too.
pub(crate) fn kept(answer: Value) -> Result<bool, ValkeyError> {
    match answer {
        Value::Okay => Ok(true),
        Value::Nil => Ok(false),
        _ => Err(ValkeyError::unreadable(
            "a store that keeps no key twice answered neither OK nor nil",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nonce_s_key_is_named_by_its_digest_in_hex() {
        let nonce = NonceDigest::from_bytes([0xab; 32]);

        assert_eq!(
            nonce_key(&nonce),
            format!("barras:auth:nonce:{}", "ab".repeat(32))
        );
    }

    #[test]
    fn a_store_answered_ok_kept_the_nonce_and_one_answered_nil_did_not() {
        assert!(kept(Value::Okay).unwrap());
        assert!(!kept(Value::Nil).unwrap());
    }

    #[test]
    fn a_store_answered_anything_else_is_unreadable() {
        for bad in [
            Value::Int(1),
            Value::SimpleString("OK".to_owned()),
            Value::BulkString(b"OK".to_vec()),
        ] {
            let error = kept(bad.clone()).unwrap_err();
            assert!(
                matches!(error, ValkeyError::Unreadable(_)),
                "{bad:?} gave {error:?}"
            );
        }
    }
}
