//! `AccountStore` on `barras.users`, `barras.user_identities` and `barras.user_consents`, on the
//! primary pool: a sign-in writes, and an account read after it must see what it wrote.

use async_trait::async_trait;
use barras_identity::domain::account::Account;
use barras_identity::domain::consent::{AcceptedConsent, ConsentVersion};
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::domain::errors::IdentityError;
use barras_identity::domain::linking::{self, Linking};
use barras_identity::domain::provider_identity::ProviderIdentity;
use barras_identity::domain::session::NewSession;
use barras_identity::ports::{AccountStore, SignedUpOrIn};
use barras_kernel::{PersonName, PhoneNumber, Role, UserId};
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use super::session_repository::start_session;
use super::{DATA_PROCESSING, StoreError, database};
use crate::Pools;

/// The role of an account a sign-up creates.
const NEW_USER_ROLE: Role = Role::Trader;

/// A query on what `$user` accepted, its `$1`, beside `latest`, the consent every person must accept
/// today: the one of the kind `$2` published last. The account and the list of its consents both
/// say which one is current, and they say it from here, so that they never disagree. It is a macro
/// because sqlx checks a query only when its text is made of literals.
macro_rules! query_beside_latest_consent {
    ($row:ident, $select:literal, $filter:literal, $user:expr) => {
        sqlx::query_as!(
            $row,
            $select
                + r#"
           CROSS JOIN (
               SELECT id FROM barras.consent_versions
               WHERE kind = $2
               ORDER BY published_at DESC
               LIMIT 1
           ) latest
           "#
                + $filter,
            $user,
            DATA_PROCESSING,
        )
    };
}

/// The accounts, each with the consents it accepted and the identities it signs in with.
#[derive(Debug, Clone)]
pub struct AccountRepository {
    pool: PgPool,
}

impl AccountRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }
}

#[async_trait]
impl AccountStore for AccountRepository {
    async fn sign_up_or_in(
        &self,
        email: &EmailAddress,
        consent: &ConsentVersion,
        session: NewSession,
        now: OffsetDateTime,
    ) -> Result<SignedUpOrIn, IdentityError> {
        let mut transaction = self.pool.begin().await.map_err(database)?;
        let consent = published(&mut transaction, consent).await?;
        let (user, new_user) = email_user(&mut transaction, email, now).await?;
        open_session(transaction, user, new_user, consent, session, now).await
    }

    async fn sign_in_with_provider(
        &self,
        identity: &ProviderIdentity,
        consent: &ConsentVersion,
        session: NewSession,
        now: OffsetDateTime,
    ) -> Result<SignedUpOrIn, IdentityError> {
        let mut transaction = self.pool.begin().await.map_err(database)?;
        let consent = published(&mut transaction, consent).await?;
        let (user, new_user) = provider_user(&mut transaction, identity, now).await?;
        open_session(transaction, user, new_user, consent, session, now).await
    }

    async fn me(&self, user: UserId) -> Result<Account, IdentityError> {
        let mut connection = self.pool.acquire().await.map_err(database)?;
        if let Some(account) = find_account(&mut connection, user.as_uuid()).await? {
            return Ok(account);
        }
        // Only a read that found no account pays for this one. A person whose row is gone is sent
        // to sign in again; a row without a consent is damaged, so it stays an outage (BAR-28 plan R4).
        let exists = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM barras.users WHERE id = $1) AS "exists!""#,
            user.as_uuid(),
        )
        .fetch_one(&mut *connection)
        .await
        .map_err(database)?;
        if exists {
            Err(StoreError::NoAccount.into())
        } else {
            Err(IdentityError::SessionEnded)
        }
    }

    async fn set_details(
        &self,
        user: UserId,
        name: &PersonName,
        phone: Option<&PhoneNumber>,
    ) -> Result<(), IdentityError> {
        // One statement, so that the name and the phone number are never seen half set; `None`
        // writes null, which clears the phone number kept.
        let updated = sqlx::query!(
            "UPDATE barras.users SET name = $2, phone = $3 WHERE id = $1",
            user.as_uuid(),
            name.as_str(),
            phone.map(PhoneNumber::as_str),
        )
        .execute(&self.pool)
        .await
        .map_err(database)?;
        if updated.rows_affected() == 0 {
            return Err(StoreError::NoAccount.into());
        }
        Ok(())
    }

    async fn accept(
        &self,
        user: UserId,
        consent: &ConsentVersion,
        now: OffsetDateTime,
    ) -> Result<Account, IdentityError> {
        let mut transaction = self.pool.begin().await.map_err(database)?;
        let consent = published(&mut transaction, consent).await?;
        record_acceptance(&mut transaction, user.as_uuid(), consent, now).await?;
        let account = read_account(&mut transaction, user.as_uuid()).await?;
        transaction.commit().await.map_err(database)?;
        Ok(account)
    }

    async fn consents(&self, user: UserId) -> Result<Vec<AcceptedConsent>, IdentityError> {
        let rows = query_beside_latest_consent!(
            AcceptedConsentRow,
            r#"SELECT cv.name AS version, cv.text, uc.accepted_at,
                  (cv.id = latest.id) AS "current!"
           FROM barras.user_consents uc
           JOIN barras.consent_versions cv ON cv.id = uc.consent_version_id"#,
            r#"WHERE uc.user_id = $1 AND cv.kind = $2
           ORDER BY uc.accepted_at DESC, cv.name"#,
            user.as_uuid()
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        rows.into_iter().map(AcceptedConsent::try_from).collect()
    }
}

/// Records that `user` accepted `consent`, starts their `session` at `now`, and commits: how every
/// sign-in with a consent ends, once it knows its user.
async fn open_session(
    mut transaction: Transaction<'_, Postgres>,
    user: Uuid,
    new_user: bool,
    consent: Uuid,
    session: NewSession,
    now: OffsetDateTime,
) -> Result<SignedUpOrIn, IdentityError> {
    record_acceptance(&mut transaction, user, consent, now).await?;
    let session = start_session(&mut transaction, user, session, now).await?;
    let account = read_account(&mut transaction, user).await?;
    transaction.commit().await.map_err(database)?;
    Ok(SignedUpOrIn {
        account,
        new_user,
        session,
    })
}

/// The id of the user `email` names, made at `now` when there is none, with its email identity;
/// and whether this call made it.
async fn email_user(
    connection: &mut PgConnection,
    email: &EmailAddress,
    now: OffsetDateTime,
) -> Result<(Uuid, bool), IdentityError> {
    let (user, new_user) = address_user_or_new(connection, email, now).await?;
    sqlx::query!(
        "INSERT INTO barras.user_identities (provider, subject, user_id, email, created_at) \
         VALUES ('email', $1, $2, $1, $3) ON CONFLICT (provider, subject) DO NOTHING",
        email.as_str(),
        user,
        now,
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    Ok((user, new_user))
}

/// The id of the user of `identity`, found by its subject, linked by the address it vouches for,
/// or made at `now`, as `linking::decide` says; and whether this call made it.
async fn provider_user(
    connection: &mut PgConnection,
    identity: &ProviderIdentity,
    now: OffsetDateTime,
) -> Result<(Uuid, bool), IdentityError> {
    let by_subject = subject_user(connection, identity).await?;
    let email = identity.linkable_email();
    // The address is read only when it can count: a known subject signs its user in whatever
    // address the token names.
    let by_email = match (by_subject, &email) {
        (None, Some(email)) => address_user(connection, email).await?,
        _ => None,
    };
    match linking::decide(by_subject, email, by_email) {
        Linking::SignIn(user) => Ok((user.as_uuid(), false)),
        Linking::Link(user, email) => {
            let linked = link(connection, identity, user.as_uuid(), &email, now).await?;
            Ok((linked, false))
        }
        Linking::Create(email) => created_user(connection, identity, &email, now).await,
        Linking::Refuse => Err(IdentityError::EmailNotVerified),
    }
}

/// The user who holds `email`, made at `now` when there is none, with `identity` linked to it;
/// and whether this call made it. The user linked is another when a sign-in of the same subject
/// linked it first.
async fn created_user(
    connection: &mut PgConnection,
    identity: &ProviderIdentity,
    email: &EmailAddress,
    now: OffsetDateTime,
) -> Result<(Uuid, bool), IdentityError> {
    let (user, new_user) = address_user_or_new(connection, email, now).await?;
    let linked = link(connection, identity, user, email, now).await?;
    if linked == user {
        return Ok((user, new_user));
    }
    // Another sign-in linked the subject first, and its user wins. The user this one made holds
    // nothing else yet, and would hold the address alone.
    if new_user {
        sqlx::query!("DELETE FROM barras.users WHERE id = $1", user)
            .execute(&mut *connection)
            .await
            .map_err(database)?;
    }
    Ok((linked, false))
}

/// The user of `identity`'s provider and subject, if it has one, held until the sign-in ends.
async fn subject_user(
    connection: &mut PgConnection,
    identity: &ProviderIdentity,
) -> Result<Option<UserId>, IdentityError> {
    // The lock keeps the purge off a person a sign-in has found, and waits for one the purge
    // holds: then the person is gone, and the subject with them, so the sign-in finds no one
    // rather than starting a session for a deleted user (BAR-112 plan S8).
    let user = sqlx::query_scalar!(
        "SELECT u.id FROM barras.user_identities i JOIN barras.users u ON u.id = i.user_id \
         WHERE i.provider = $1 AND i.subject = $2 FOR KEY SHARE OF u",
        identity.provider.as_str(),
        identity.subject,
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    Ok(user.map(UserId::from_uuid))
}

/// Links `identity` to `user` at `now`, with the address it vouches for; and answers the user it
/// is linked to, which is another when a sign-in of the same subject linked it first.
async fn link(
    connection: &mut PgConnection,
    identity: &ProviderIdentity,
    user: Uuid,
    email: &EmailAddress,
    now: OffsetDateTime,
) -> Result<Uuid, IdentityError> {
    // A first sign-in of the same subject that committed while this one waited on its row
    // leaves nothing to insert; the select that follows is a new statement, so it sees it.
    let inserted = sqlx::query_scalar!(
        "INSERT INTO barras.user_identities (provider, subject, user_id, email, created_at) \
         VALUES ($1, $2, $3, $4, $5) ON CONFLICT (provider, subject) DO NOTHING RETURNING user_id",
        identity.provider.as_str(),
        identity.subject,
        user,
        email.as_str(),
        now,
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    match inserted {
        Some(user) => Ok(user),
        None => sqlx::query_scalar!(
            "SELECT user_id FROM barras.user_identities WHERE provider = $1 AND subject = $2",
            identity.provider.as_str(),
            identity.subject,
        )
        .fetch_one(&mut *connection)
        .await
        .map_err(database),
    }
}

/// The id of the user who holds `email`, if one does, held until the sign-in ends.
async fn address_user(
    connection: &mut PgConnection,
    email: &EmailAddress,
) -> Result<Option<UserId>, IdentityError> {
    // As the subject's: the purge passes a person held, and a person it held is gone once the
    // read may go on (BAR-112 plan S8).
    let user = sqlx::query_scalar!(
        "SELECT id FROM barras.users WHERE email = $1 FOR KEY SHARE",
        email.as_str()
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    Ok(user.map(UserId::from_uuid))
}

/// The id of the user who holds `email`, made at `now` when there is none; and whether this call
/// made it.
async fn address_user_or_new(
    connection: &mut PgConnection,
    email: &EmailAddress,
    now: OffsetDateTime,
) -> Result<(Uuid, bool), IdentityError> {
    // A first sign-in of the same address that committed while this one waited on its row
    // leaves nothing to insert; the select that follows is a new statement, so it sees it.
    let inserted = sqlx::query_scalar!(
        "INSERT INTO barras.users (id, email, role, created_at) VALUES ($1, $2, $3, $4) \
         ON CONFLICT (email) DO NOTHING RETURNING id",
        UserId::generate().as_uuid(),
        email.as_str(),
        NEW_USER_ROLE.code(),
        now,
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    if let Some(user) = inserted {
        return Ok((user, true));
    }
    if let Some(user) = address_user(connection, email).await? {
        return Ok((user.as_uuid(), false));
    }
    // The insert met a person the purge held, which waits for no lock, and the read waited
    // until the purge deleted them: the address is free, so the sign-in signs a new person up.
    // Once, with no loop: another sign-in that takes the address meanwhile, as one parked
    // behind the same purge does, fails this insert, as an outage (BAR-112 plan S8).
    let user = UserId::generate().as_uuid();
    sqlx::query!(
        "INSERT INTO barras.users (id, email, role, created_at) VALUES ($1, $2, $3, $4)",
        user,
        email.as_str(),
        NEW_USER_ROLE.code(),
        now,
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    Ok((user, true))
}

/// The id of the published consent of `version`.
async fn published(
    connection: &mut PgConnection,
    version: &ConsentVersion,
) -> Result<Uuid, IdentityError> {
    let id = sqlx::query_scalar!(
        "SELECT id FROM barras.consent_versions WHERE kind = $1 AND name = $2",
        DATA_PROCESSING,
        version.as_str(),
    )
    .fetch_optional(connection)
    .await
    .map_err(database)?;
    Ok(id.ok_or(StoreError::UnknownConsent)?)
}

/// Records that `user` accepted the consent `consent` at `now`. A version accepted already keeps
/// the time of its first acceptance, the record of when the person gave it.
async fn record_acceptance(
    connection: &mut PgConnection,
    user: Uuid,
    consent: Uuid,
    now: OffsetDateTime,
) -> Result<(), IdentityError> {
    sqlx::query!(
        "INSERT INTO barras.user_consents (user_id, consent_version_id, accepted_at) \
         VALUES ($1, $2, $3) ON CONFLICT (user_id, consent_version_id) DO NOTHING",
        user,
        consent,
        now,
    )
    .execute(connection)
    .await
    .map_err(database)?;
    Ok(())
}

/// The account of `user`, which every caller but `me` holds to exist: one it lacks is an outage.
pub(super) async fn read_account(
    connection: &mut PgConnection,
    user: Uuid,
) -> Result<Account, IdentityError> {
    find_account(connection, user)
        .await?
        .ok_or_else(|| StoreError::NoAccount.into())
}

/// The account of `user`, with the newest version it accepted and whether that version is the
/// one published last, read in one query so that the two never disagree, and when its pending
/// deletion is due, if one is. `None` when the user is gone, or has accepted no consent.
async fn find_account(
    connection: &mut PgConnection,
    user: Uuid,
) -> Result<Option<Account>, IdentityError> {
    let row = query_beside_latest_consent!(
        AccountRow,
        r#"SELECT u.id, u.email, u.role, u.created_at, u.name, u.phone,
                  accepted.name AS "consent_version!",
                  (accepted.id = latest.id) AS "consent_current!",
                  pending.due_at AS "deletion_due_at?"
           FROM barras.users u
           CROSS JOIN LATERAL (
               SELECT cv.id, cv.name
               FROM barras.user_consents uc
               JOIN barras.consent_versions cv ON cv.id = uc.consent_version_id
               WHERE uc.user_id = u.id AND cv.kind = $2
               ORDER BY cv.published_at DESC
               LIMIT 1
           ) accepted"#,
        // A person has one pending deletion at most, by its partial unique index.
        "LEFT JOIN barras.account_deletions pending \
         ON pending.user_id = u.id AND pending.completed_at IS NULL \
         WHERE u.id = $1",
        user
    )
    .fetch_optional(connection)
    .await
    .map_err(database)?;
    row.map(Account::try_from).transpose()
}

/// A row of `barras.users`, with the consent columns its read adds. It has no `Debug`, which
/// would print the address, the name and the phone number that their types hide.
struct AccountRow {
    id: Uuid,
    email: String,
    role: String,
    created_at: OffsetDateTime,
    name: Option<String>,
    phone: Option<String>,
    consent_version: String,
    consent_current: bool,
    deletion_due_at: Option<OffsetDateTime>,
}

impl From<Account> for AccountRow {
    fn from(account: Account) -> Self {
        Self {
            id: account.id.as_uuid(),
            email: account.email.as_str().to_owned(),
            role: account.role.code().to_owned(),
            created_at: account.created_at,
            name: account.name.map(|name| name.as_str().to_owned()),
            phone: account.phone.map(|phone| phone.as_str().to_owned()),
            consent_version: account.consent_version.as_str().to_owned(),
            consent_current: account.consent_current,
            deletion_due_at: account.deletion_due_at,
        }
    }
}

impl TryFrom<AccountRow> for Account {
    type Error = IdentityError;

    fn try_from(row: AccountRow) -> Result<Self, Self::Error> {
        let unreadable = || StoreError::Unreadable { table: "users" };
        Ok(Self {
            id: UserId::from_uuid(row.id),
            email: EmailAddress::parse(&row.email).map_err(|_| unreadable())?,
            role: Role::from_code(&row.role).ok_or_else(unreadable)?,
            consent_version: ConsentVersion::parse(&row.consent_version)
                .map_err(|_| unreadable())?,
            consent_current: row.consent_current,
            created_at: row.created_at,
            name: row
                .name
                .map(|name| PersonName::parse(&name))
                .transpose()
                .map_err(|_| unreadable())?,
            phone: row
                .phone
                .map(|phone| PhoneNumber::parse(&phone))
                .transpose()
                .map_err(|_| unreadable())?,
            deletion_due_at: row.deletion_due_at,
        })
    }
}

/// A row of `barras.user_consents`, with the name and the text of its version, and whether that
/// version is the one published last.
struct AcceptedConsentRow {
    version: String,
    text: String,
    accepted_at: OffsetDateTime,
    current: bool,
}

impl From<AcceptedConsent> for AcceptedConsentRow {
    fn from(consent: AcceptedConsent) -> Self {
        Self {
            version: consent.version.as_str().to_owned(),
            text: consent.text,
            accepted_at: consent.accepted_at,
            current: consent.current,
        }
    }
}

impl TryFrom<AcceptedConsentRow> for AcceptedConsent {
    type Error = IdentityError;

    fn try_from(row: AcceptedConsentRow) -> Result<Self, Self::Error> {
        let unreadable = |_| StoreError::Unreadable {
            table: "consent_versions",
        };
        Ok(Self {
            version: ConsentVersion::parse(&row.version).map_err(unreadable)?,
            text: row.text,
            accepted_at: row.accepted_at,
            current: row.current,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    fn account() -> Account {
        Account {
            id: UserId::from_uuid(Uuid::from_u128(0x0190_0000_0000_7000_8000_0000_0000_0001)),
            email: EmailAddress::parse("ana@example.com").unwrap(),
            role: Role::Trader,
            consent_version: ConsentVersion::parse("draft-1").unwrap(),
            consent_current: true,
            created_at: OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap(),
            name: Some(PersonName::parse("Ana María").unwrap()),
            phone: Some(PhoneNumber::parse("+573001234567").unwrap()),
            deletion_due_at: None,
        }
    }

    #[test]
    fn an_account_round_trips_through_its_row() {
        let row = AccountRow::from(account());
        assert_eq!(row.role, "trader");
        assert_eq!(row.email, "ana@example.com");
        assert_eq!(row.name.as_deref(), Some("Ana María"));
        assert_eq!(row.phone.as_deref(), Some("+573001234567"));
        assert_eq!(Account::try_from(row).unwrap(), account());
    }

    #[test]
    fn an_account_whose_deletion_is_pending_round_trips_through_its_row() {
        let due = OffsetDateTime::from_unix_timestamp(1_802_592_000).unwrap();
        let account = Account {
            deletion_due_at: Some(due),
            ..account()
        };
        let row = AccountRow::from(account.clone());
        assert_eq!(row.deletion_due_at, Some(due));
        assert_eq!(Account::try_from(row).unwrap(), account);
    }

    #[test]
    fn an_account_without_a_name_or_a_phone_number_round_trips_through_its_row() {
        let account = Account {
            name: None,
            phone: None,
            ..account()
        };
        let row = AccountRow::from(account.clone());
        assert_eq!((row.name.as_deref(), row.phone.as_deref()), (None, None));
        assert_eq!(Account::try_from(row).unwrap(), account);
    }

    #[test]
    fn a_row_with_a_value_its_type_refuses_is_unreadable() {
        let broken: [fn(&mut AccountRow); 6] = [
            |row| row.email = "not an address".to_owned(),
            |row| row.role = "owner".to_owned(),
            |row| row.consent_version = "Draft 1".to_owned(),
            |row| row.name = Some("a".repeat(51)),
            |row| row.name = Some("Ana\nMaría".to_owned()),
            |row| row.phone = Some("573001234567".to_owned()),
        ];
        for breaks in broken {
            let mut row = AccountRow::from(account());
            breaks(&mut row);
            let error = Account::try_from(row).unwrap_err();
            assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
            let cause = std::error::Error::source(&error).map(ToString::to_string);
            assert_eq!(
                cause.as_deref(),
                Some("a row of barras.users cannot be read")
            );
        }
    }

    fn accepted() -> AcceptedConsent {
        AcceptedConsent {
            version: ConsentVersion::parse("draft-1").unwrap(),
            text: "Autorizo a Barras.".to_owned(),
            accepted_at: OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap(),
            current: true,
        }
    }

    #[test]
    fn an_accepted_consent_round_trips_through_its_row() {
        let row = AcceptedConsentRow::from(accepted());
        assert_eq!(row.version, "draft-1");
        assert_eq!(row.text, "Autorizo a Barras.");
        assert_eq!(AcceptedConsent::try_from(row).unwrap(), accepted());
    }

    #[test]
    fn an_accepted_consent_whose_version_has_no_readable_name_is_unreadable() {
        let row = AcceptedConsentRow {
            version: "Draft 1".to_owned(),
            ..AcceptedConsentRow::from(accepted())
        };
        let error = AcceptedConsent::try_from(row).unwrap_err();
        assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
        let cause = std::error::Error::source(&error).map(ToString::to_string);
        assert_eq!(
            cause.as_deref(),
            Some("a row of barras.consent_versions cannot be read")
        );
    }
}
