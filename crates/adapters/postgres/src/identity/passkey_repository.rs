//! `PasskeyStore` on `barras.passkeys`, on the primary pool: a registration reads what it is about
//! to change, and a sign-in writes a session whose account it reads back.

use async_trait::async_trait;
use barras_identity::domain::device_name::DeviceName;
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::domain::errors::IdentityError;
use barras_identity::domain::passkey::{
    self, CredentialId, NewPasskey, PasskeyId, PasskeyRecord, RegisteredPasskey, Registration,
    RegistrationContext, StoredPasskey,
};
use barras_identity::domain::session::{Asker, NewSession, SessionLifetimes};
use barras_identity::ports::{PasskeyStore, SignedUpOrIn};
use barras_kernel::UserId;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use super::account_repository::read_account;
use super::session_repository::{live_asker, start_session};
use super::{StoreError, database};
use crate::Pools;

/// The constraint that keeps a credential id to one passkey, as the migration names it.
const CREDENTIAL_ID_KEY: &str = "passkeys_credential_id_key";

/// The passkeys, by their credential ids, each with the user it signs in.
#[derive(Debug, Clone)]
pub struct PasskeyRepository {
    pool: PgPool,
}

impl PasskeyRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }
}

#[async_trait]
impl PasskeyStore for PasskeyRepository {
    async fn registration_context(
        &self,
        user: UserId,
    ) -> Result<RegistrationContext, IdentityError> {
        let row = sqlx::query_as!(
            ContextRow,
            r#"SELECT email,
                      ARRAY(SELECT credential_id FROM barras.passkeys WHERE user_id = $1)
                          AS "credentials!"
               FROM barras.users WHERE id = $1"#,
            user.as_uuid(),
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(database)?;
        RegistrationContext::try_from(row.ok_or(StoreError::NoAccount)?)
    }

    async fn find(
        &self,
        credential: &CredentialId,
    ) -> Result<Option<StoredPasskey>, IdentityError> {
        let row = sqlx::query_as!(
            PasskeyRow,
            r#"SELECT id, user_id, record::text AS "record!"
               FROM barras.passkeys WHERE credential_id = $1"#,
            credential.as_bytes(),
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(database)?;
        row.map(StoredPasskey::try_from).transpose()
    }

    async fn register(
        &self,
        asker: Asker,
        passkey: &NewPasskey,
        device_name: Option<&DeviceName>,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<Registration, IdentityError> {
        let mut transaction = self.pool.begin().await.map_err(database)?;
        // The person's row, which this locks, serializes their registrations too: a second waits
        // here until the first ends, and its count, a later statement, then sees the passkey the
        // first added, so two at four cannot both add one (BAR-95 plan R2).
        let email = live_asker(&mut transaction, asker, now, lifetimes).await?;
        let email =
            EmailAddress::parse(&email).map_err(|_| StoreError::Unreadable { table: "users" })?;
        let held = sqlx::query_scalar!(
            r#"SELECT count(*) AS "held!" FROM barras.passkeys WHERE user_id = $1"#,
            asker.user.as_uuid(),
        )
        .fetch_one(&mut *transaction)
        .await
        .map_err(database)?;
        // A count past usize is past the limit too.
        passkey::check_limit(usize::try_from(held).unwrap_or(usize::MAX))?;
        let id = PasskeyId::generate();
        sqlx::query!(
            "INSERT INTO barras.passkeys \
             (id, user_id, credential_id, record, device_name, created_at) \
             VALUES ($1, $2, $3, $4::text::jsonb, $5, $6)",
            id.as_uuid(),
            asker.user.as_uuid(),
            passkey.credential_id.as_bytes(),
            passkey.record.as_str(),
            device_name.map(DeviceName::as_str),
            now,
        )
        .execute(&mut *transaction)
        .await
        .map_err(refused_insert)?;
        transaction.commit().await.map_err(database)?;
        Ok(Registration {
            passkey: RegisteredPasskey {
                id,
                created_at: now,
            },
            email,
        })
    }

    async fn sign_in(
        &self,
        passkey: &StoredPasskey,
        record: Option<&PasskeyRecord>,
        session: NewSession,
        now: OffsetDateTime,
    ) -> Result<SignedUpOrIn, IdentityError> {
        let user = passkey.user.as_uuid();
        let mut transaction = self.pool.begin().await.map_err(database)?;
        // The record changes only when the library changed it; its last use, at every sign-in.
        // Only while the row is still the user's and holds the record the sign-in verified
        // against: a sign-in that read it before another moved its counter would move it back,
        // and one whose passkey was removed would start a session nobody holds a key for.
        let replaced = sqlx::query!(
            "UPDATE barras.passkeys \
             SET record = coalesce($2::text::jsonb, record), last_used_at = $3 \
             WHERE id = $1 AND user_id = $4 AND record = $5::text::jsonb",
            passkey.id.as_uuid(),
            record.map(PasskeyRecord::as_str),
            now,
            user,
            passkey.record.as_str(),
        )
        .execute(&mut *transaction)
        .await
        .map_err(database)?;
        if replaced.rows_affected() != 1 {
            return Err(IdentityError::PasskeyInvalid);
        }
        // No consent is recorded: a passkey sign-in asks for none, and the account says whether
        // the one it accepted is current (BAR-95 plan R6).
        let session = start_session(&mut transaction, user, session, now).await?;
        let account = read_account(&mut transaction, user).await?;
        transaction.commit().await.map_err(database)?;
        Ok(SignedUpOrIn {
            account,
            new_user: false,
            session,
        })
    }
}

/// A credential id held already, by anyone, is the one refusal of an insert that is not an
/// outage: another registration may have taken it since the use case looked.
fn refused_insert(error: sqlx::Error) -> IdentityError {
    let constraint = error
        .as_database_error()
        .and_then(|refusal| refusal.constraint());
    if constraint == Some(CREDENTIAL_ID_KEY) {
        IdentityError::PasskeyAlreadyRegistered
    } else {
        database(error)
    }
}

/// A row of `barras.passkeys` as a sign-in reads it, its record as the text of its JSON.
struct PasskeyRow {
    id: Uuid,
    user_id: Uuid,
    record: String,
}

impl From<StoredPasskey> for PasskeyRow {
    fn from(passkey: StoredPasskey) -> Self {
        Self {
            id: passkey.id.as_uuid(),
            user_id: passkey.user.as_uuid(),
            record: passkey.record.as_str().to_owned(),
        }
    }
}

impl TryFrom<PasskeyRow> for StoredPasskey {
    type Error = IdentityError;

    fn try_from(row: PasskeyRow) -> Result<Self, Self::Error> {
        Ok(Self {
            id: PasskeyId::from_uuid(row.id),
            user: UserId::from_uuid(row.user_id),
            record: PasskeyRecord::new(row.record)
                .map_err(|_| StoreError::Unreadable { table: "passkeys" })?,
        })
    }
}

/// A user's address and the credential ids of their passkeys, as a registration reads them. It
/// has no `Debug`, which would print the address that `EmailAddress` hides.
struct ContextRow {
    email: String,
    credentials: Vec<Vec<u8>>,
}

impl From<RegistrationContext> for ContextRow {
    fn from(context: RegistrationContext) -> Self {
        Self {
            email: context.email.as_str().to_owned(),
            credentials: context
                .credentials
                .iter()
                .map(|credential| credential.as_bytes().to_vec())
                .collect(),
        }
    }
}

impl TryFrom<ContextRow> for RegistrationContext {
    type Error = IdentityError;

    fn try_from(row: ContextRow) -> Result<Self, Self::Error> {
        let credentials = row
            .credentials
            .into_iter()
            .map(CredentialId::new)
            .collect::<Result<_, _>>()
            .map_err(|_| StoreError::Unreadable { table: "passkeys" })?;
        Ok(Self {
            email: EmailAddress::parse(&row.email)
                .map_err(|_| StoreError::Unreadable { table: "users" })?,
            credentials,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    fn stored() -> StoredPasskey {
        StoredPasskey {
            id: PasskeyId::from_uuid(Uuid::from_u128(0x0190_0000_0000_7000_8000_0000_0000_0002)),
            user: UserId::from_uuid(Uuid::from_u128(0x0190_0000_0000_7000_8000_0000_0000_0001)),
            record: PasskeyRecord::new(r#"{"counter": 1}"#.to_owned()).unwrap(),
        }
    }

    fn context() -> RegistrationContext {
        RegistrationContext {
            email: EmailAddress::parse("ana@example.com").unwrap(),
            credentials: vec![
                CredentialId::new(vec![1; 16]).unwrap(),
                CredentialId::new(vec![2; 16]).unwrap(),
            ],
        }
    }

    /// The table the cause of `error` names, asserting it is an outage.
    fn unreadable(error: IdentityError) -> Option<String> {
        assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
        std::error::Error::source(&error).map(ToString::to_string)
    }

    #[test]
    fn a_passkey_round_trips_through_its_row() {
        let row = PasskeyRow::from(stored());
        assert_eq!(row.record, r#"{"counter": 1}"#);
        assert_eq!(StoredPasskey::try_from(row).unwrap(), stored());
    }

    #[test]
    fn a_passkey_row_without_a_record_is_unreadable() {
        let mut row = PasskeyRow::from(stored());
        row.record = String::new();
        assert_eq!(
            unreadable(StoredPasskey::try_from(row).unwrap_err()).as_deref(),
            Some("a row of barras.passkeys cannot be read")
        );
    }

    #[test]
    fn a_registration_context_round_trips_through_its_row() {
        let row = ContextRow::from(context());
        assert_eq!(row.email, "ana@example.com");
        assert_eq!(row.credentials, [vec![1; 16], vec![2; 16]]);
        assert_eq!(RegistrationContext::try_from(row).unwrap(), context());
    }

    #[test]
    fn a_context_row_with_a_value_its_type_refuses_is_unreadable() {
        let mut row = ContextRow::from(context());
        row.credentials.push(Vec::new());
        assert_eq!(
            unreadable(RegistrationContext::try_from(row).unwrap_err()).as_deref(),
            Some("a row of barras.passkeys cannot be read")
        );

        let mut row = ContextRow::from(context());
        row.email = "not an address".to_owned();
        assert_eq!(
            unreadable(RegistrationContext::try_from(row).unwrap_err()).as_deref(),
            Some("a row of barras.users cannot be read")
        );
    }
}
