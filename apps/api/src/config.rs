//! The configuration of `barras-api`, read from the environment once, at start (spec §8.1):
//! the whole of it to serve, and to run a database command only the variables that command
//! uses (BAR-4 spec §4.2).

use std::net::SocketAddr;
use std::num::NonZeroU32;

use barras_adapter_crypto::{AccessTokenKeys, HmacKey, RelyingParty, RelyingPartyError};
use barras_adapter_http::ProxyHops;
use barras_adapter_postgres::DatabaseUrl;
use barras_adapter_providers::{RevenueCatProject, SmtpUrl, SourceUrl};
use barras_adapter_redis::ValkeyUrl;
use barras_billing::domain::reading::TestPurchases;
use barras_bootstrap::{
    AppEnv, ConfigError, Environment, FromEnvValue, LogLevel, Secret, ServiceSecret,
};
use barras_identity::domain::email_address::EmailAddress;

const APP_ENV: &str = "APP_ENV";
const LOG_LEVEL: &str = "LOG_LEVEL";
const API_BIND_ADDR: &str = "API_BIND_ADDR";
const API_INTERNAL_BIND_ADDR: &str = "API_INTERNAL_BIND_ADDR";
const API_DATABASE_URL: &str = "API_DATABASE_URL";
const API_DATABASE_READ_URL: &str = "API_DATABASE_READ_URL";
const API_DATABASE_POOL_SIZE: &str = "API_DATABASE_POOL_SIZE";
const API_VALKEY_URL: &str = "API_VALKEY_URL";
const API_PROXY_HOPS: &str = "API_PROXY_HOPS";
const API_ACCESS_TOKEN_KEYS: &str = "API_ACCESS_TOKEN_KEYS";
const API_HMAC_KEY: &str = "API_HMAC_KEY";
const API_RETENTION_KEY: &str = "API_RETENTION_KEY";
const API_DRAFT_KEY: &str = "API_DRAFT_KEY";
const API_SMTP_URL: &str = "API_SMTP_URL";
const API_EMAIL_FROM: &str = "API_EMAIL_FROM";
const API_APPLE_AUDIENCES: &str = "API_APPLE_AUDIENCES";
const API_GOOGLE_AUDIENCES: &str = "API_GOOGLE_AUDIENCES";
const API_APPLE_KEYS_URL: &str = "API_APPLE_KEYS_URL";
const API_GOOGLE_KEYS_URL: &str = "API_GOOGLE_KEYS_URL";
const API_PASSKEY_RP_ID: &str = "API_PASSKEY_RP_ID";
const API_PASSKEY_ORIGINS: &str = "API_PASSKEY_ORIGINS";
const API_ANDROID_APPS: &str = "API_ANDROID_APPS";
const API_APPLE_APP_IDS: &str = "API_APPLE_APP_IDS";
const API_REVENUECAT_PROJECT: &str = "API_REVENUECAT_PROJECT";
const API_REVENUECAT_SECRET_KEY: &str = "API_REVENUECAT_SECRET_KEY";
const API_REVENUECAT_WEBHOOK_SECRET: &str = "API_REVENUECAT_WEBHOOK_SECRET";
const API_REVENUECAT_TEST_PURCHASES: &str = "API_REVENUECAT_TEST_PURCHASES";

/// The SHA-256 of the public key of `.env.example`'s `API_ACCESS_TOKEN_KEYS`: that key is public,
/// so outside `local` it is refused (BAR-14 spec §3.4). A test keeps the two in step.
const EXAMPLE_ACCESS_TOKEN_KEY: [u8; 32] = [
    0xcd, 0xd3, 0x2e, 0x56, 0xd3, 0x44, 0xac, 0xb1, 0x1f, 0xc8, 0xb6, 0x5f, 0x89, 0xdf, 0xf8, 0x7c,
    0xe0, 0x06, 0xfe, 0x9c, 0xf0, 0x97, 0xd0, 0x51, 0xd6, 0xed, 0xb5, 0xce, 0xf1, 0x90, 0xde, 0x69,
];

/// The SHA-256 of `.env.example`'s `API_HMAC_KEY`, refused outside `local` as its key is.
const EXAMPLE_HMAC_KEY: [u8; 32] = [
    0x3a, 0xbc, 0xdd, 0x4b, 0xf0, 0x89, 0xcd, 0x0d, 0x64, 0x9c, 0x76, 0xb8, 0x16, 0xbd, 0xf0, 0x27,
    0x54, 0x37, 0xdf, 0xd1, 0x4d, 0x0e, 0xbb, 0xaf, 0x12, 0xdd, 0xcf, 0x78, 0xfa, 0x79, 0x45, 0xfa,
];

/// The SHA-256 of `.env.example`'s `API_RETENTION_KEY`, refused outside `local` as its key is.
const EXAMPLE_RETENTION_KEY: [u8; 32] = [
    0xad, 0xf4, 0x33, 0xab, 0xfb, 0xc2, 0xfe, 0x5d, 0xf1, 0x60, 0x42, 0xbc, 0x43, 0x82, 0xce, 0x9c,
    0x2c, 0xc1, 0x92, 0x79, 0xb5, 0xc8, 0x9e, 0x5e, 0x2a, 0x83, 0x05, 0xa2, 0xfe, 0x89, 0x20, 0x22,
];

/// The SHA-256 of `.env.example`'s `API_DRAFT_KEY`, refused outside `local` as its key is.
const EXAMPLE_DRAFT_KEY: [u8; 32] = [
    0x1d, 0x53, 0x99, 0x00, 0x73, 0xab, 0xea, 0x29, 0x38, 0x4f, 0x67, 0x15, 0x54, 0xcd, 0xcc, 0xe5,
    0x53, 0x4f, 0xe2, 0x5a, 0x9d, 0x07, 0xd2, 0x86, 0xa8, 0xa0, 0x92, 0xa0, 0x2b, 0xba, 0xa3, 0xe4,
];

/// What a key refused for being `.env.example`'s is expected to be.
const NOT_THE_EXAMPLE: &str =
    "a key of its own, since .env.example's is public and serves APP_ENV=local alone";

/// What a retention key refused for being the HMAC key is expected to be.
const NOT_THE_HMAC_KEY: &str = "a key of its own, apart from API_HMAC_KEY's";

/// What a draft key refused for being one of the other two is expected to be.
const NOT_ANOTHER_KEY: &str = "a key of its own, apart from API_HMAC_KEY's and API_RETENTION_KEY's";

/// What production's test purchases, refused for counting, are expected to be.
const NOT_IN_PRODUCTION: &str =
    "ignored in production, where a purchase that costs nothing gives nothing";

/// Every setting of the binary. Each one but `billing` is required: a default in code would be a second
/// place where the configuration lives. Its `Debug` shows no URL, since each may hold a
/// password.
#[derive(Debug)]
pub struct ApiConfig {
    /// Decides the format of the logs.
    pub env: AppEnv,
    pub log_level: LogLevel,
    /// The public API, under `/api/v1`.
    pub bind_addr: SocketAddr,
    /// The detail of the health probes, and the metrics.
    pub internal_bind_addr: SocketAddr,
    /// The primary database: the writes, and the reads that follow a write.
    pub database_url: Secret<DatabaseUrlValue>,
    /// The read database: a replica when there is one, the primary's URL when there is not, and
    /// then one pool serves both.
    pub database_read_url: Secret<DatabaseUrlValue>,
    /// The most connections each pool opens.
    pub database_pool_size: NonZeroU32,
    /// Valkey, which the realtime gateway runs on (BAR-5 spec §5): a deployed one may ask for a
    /// password.
    pub valkey_url: Secret<ValkeyUrlValue>,
    /// The proxies in front of the public port, by whose `X-Forwarded-For` the limit on upgrades
    /// counts the client rather than the load balancer (BAR-12 spec §3.5): 0 locally.
    pub proxy_hops: ProxyHopsValue,
    /// The keys of the access tokens: the first signs, every one verifies (BAR-14 spec §3.4).
    pub access_token_keys: Secret<AccessTokenKeysValue>,
    /// The key of the email codes' and the addresses' HMACs.
    pub hmac_key: Secret<HmacKeyValue>,
    /// The key of the digests kept of a deleted account's address, apart from `hmac_key`
    /// (BAR-112 plan S9).
    pub retention_key: Secret<HmacKeyValue>,
    /// The key of the fingerprints by which a receipt read before is known, apart from the other two
    /// (BAR-49 plan R3).
    pub draft_key: Secret<HmacKeyValue>,
    /// The mail server the emails go through: a deployed one asks for a password.
    pub smtp_url: Secret<SmtpUrlValue>,
    /// The address the emails are sent from.
    pub email_from: EmailFromValue,
    /// The app's identifiers that Apple's ID tokens name as their audience (BAR-14 spec §5).
    pub apple_audiences: AudiencesValue,
    /// The client ids that Google's ID tokens name as their audience.
    pub google_audiences: AudiencesValue,
    /// Where Apple publishes the keys that sign its ID tokens (BAR-16 plan R3).
    pub apple_keys_url: SourceUrlValue,
    /// Where Google publishes the keys that sign its ID tokens.
    pub google_keys_url: SourceUrlValue,
    /// The relying party of the passkeys: its id, the origins the apps send, and an Android origin
    /// for each of `android_apps` (BAR-95 plan R7).
    pub relying_party: RelyingParty,
    /// The Android apps that may use the passkeys, which `assetlinks.json` names.
    pub android_apps: AndroidAppsValue,
    /// The iOS apps that may use the passkeys, which `apple-app-site-association` names.
    pub apple_app_ids: AppleAppIdsValue,
    /// RevenueCat, which sells Pro; none switches billing off (BAR-54 plan R12).
    pub billing: Option<BillingConfig>,
    /// Whether the stores' test purchases give Pro: never in production (BAR-53 spec §3.7).
    pub test_purchases: TestPurchasesValue,
}

impl ApiConfig {
    /// The variables that go together, all of them or none: without them billing is off.
    pub const BILLING: [&str; 3] = [
        API_REVENUECAT_PROJECT,
        API_REVENUECAT_SECRET_KEY,
        API_REVENUECAT_WEBHOOK_SECRET,
    ];

    /// The variables an environment may leave out: those of billing, and whether test purchases
    /// count, which they do not unless it says so.
    pub const OPTIONAL: [&str; 4] = [
        API_REVENUECAT_PROJECT,
        API_REVENUECAT_SECRET_KEY,
        API_REVENUECAT_WEBHOOK_SECRET,
        API_REVENUECAT_TEST_PURCHASES,
    ];

    /// Every variable the configuration reads, in the order it reads them.
    pub const VARIABLES: &[&str] = &[
        APP_ENV,
        LOG_LEVEL,
        API_BIND_ADDR,
        API_INTERNAL_BIND_ADDR,
        API_DATABASE_URL,
        API_DATABASE_READ_URL,
        API_DATABASE_POOL_SIZE,
        API_VALKEY_URL,
        API_PROXY_HOPS,
        API_ACCESS_TOKEN_KEYS,
        API_HMAC_KEY,
        API_RETENTION_KEY,
        API_DRAFT_KEY,
        API_SMTP_URL,
        API_EMAIL_FROM,
        API_APPLE_AUDIENCES,
        API_GOOGLE_AUDIENCES,
        API_APPLE_KEYS_URL,
        API_GOOGLE_KEYS_URL,
        API_PASSKEY_RP_ID,
        API_PASSKEY_ORIGINS,
        API_ANDROID_APPS,
        API_APPLE_APP_IDS,
        API_REVENUECAT_PROJECT,
        API_REVENUECAT_SECRET_KEY,
        API_REVENUECAT_WEBHOOK_SECRET,
        API_REVENUECAT_TEST_PURCHASES,
    ];

    /// The configuration `env` holds, or every variable that is missing or not valid, at once.
    /// Outside `local`, `.env.example`'s keys are not valid either.
    pub fn from_env(mut env: Environment) -> Result<Self, ConfigError> {
        let app_env: Option<AppEnv> = env.required(APP_ENV);
        let log_level = env.required(LOG_LEVEL);
        let bind_addr = env.required(API_BIND_ADDR);
        let internal_bind_addr = env.required(API_INTERNAL_BIND_ADDR);
        let database_url = env.required(API_DATABASE_URL);
        let database_read_url = env.required(API_DATABASE_READ_URL);
        let database_pool_size = env.required(API_DATABASE_POOL_SIZE);
        let valkey_url = env.required(API_VALKEY_URL);
        let proxy_hops = env.required(API_PROXY_HOPS);
        let access_token_keys = env.required(API_ACCESS_TOKEN_KEYS);
        let access_token_keys = refuse_the_example(
            &mut env,
            app_env,
            API_ACCESS_TOKEN_KEYS,
            access_token_keys,
            |keys: &Secret<AccessTokenKeysValue>| {
                keys.expose()
                    .0
                    .fingerprints()
                    .any(|fingerprint| fingerprint == EXAMPLE_ACCESS_TOKEN_KEY)
            },
        );
        let hmac_key = env.required(API_HMAC_KEY);
        let hmac_key = refuse_the_example(
            &mut env,
            app_env,
            API_HMAC_KEY,
            hmac_key,
            |key: &Secret<HmacKeyValue>| key.expose().0.fingerprint() == EXAMPLE_HMAC_KEY,
        );
        let retention_key = env.required(API_RETENTION_KEY);
        let retention_key = refuse_the_example(
            &mut env,
            app_env,
            API_RETENTION_KEY,
            retention_key,
            |key: &Secret<HmacKeyValue>| key.expose().0.fingerprint() == EXAMPLE_RETENTION_KEY,
        );
        let retention_key = refuse_a_shared_key(
            &mut env,
            API_RETENTION_KEY,
            retention_key,
            &[hmac_key.as_ref()],
            NOT_THE_HMAC_KEY,
        );
        let draft_key = env.required(API_DRAFT_KEY);
        let draft_key = refuse_the_example(
            &mut env,
            app_env,
            API_DRAFT_KEY,
            draft_key,
            |key: &Secret<HmacKeyValue>| key.expose().0.fingerprint() == EXAMPLE_DRAFT_KEY,
        );
        let draft_key = refuse_a_shared_key(
            &mut env,
            API_DRAFT_KEY,
            draft_key,
            &[hmac_key.as_ref(), retention_key.as_ref()],
            NOT_ANOTHER_KEY,
        );
        let smtp_url = env.required(API_SMTP_URL);
        let email_from = env.required(API_EMAIL_FROM);
        let apple_audiences = env.required(API_APPLE_AUDIENCES);
        let google_audiences = env.required(API_GOOGLE_AUDIENCES);
        let apple_keys_url = env.required(API_APPLE_KEYS_URL);
        let google_keys_url = env.required(API_GOOGLE_KEYS_URL);
        let relying_party_id = env.required(API_PASSKEY_RP_ID);
        let passkey_origins = env.required(API_PASSKEY_ORIGINS);
        let android_apps = env.required(API_ANDROID_APPS);
        // Built before the next read, so that a refusal follows the names it refuses.
        let relying_party = relying_party(
            &mut env,
            relying_party_id,
            passkey_origins,
            android_apps.as_ref(),
        );
        let apple_app_ids = env.required(API_APPLE_APP_IDS);
        let billing = billing(&mut env);
        let test_purchases = test_purchases(&mut env, app_env);
        let config = (|| {
            Some(Self {
                env: app_env?,
                log_level: log_level?,
                bind_addr: bind_addr?,
                internal_bind_addr: internal_bind_addr?,
                database_url: database_url?,
                database_read_url: database_read_url?,
                database_pool_size: database_pool_size?,
                valkey_url: valkey_url?,
                proxy_hops: proxy_hops?,
                access_token_keys: access_token_keys?,
                hmac_key: hmac_key?,
                retention_key: retention_key?,
                draft_key: draft_key?,
                smtp_url: smtp_url?,
                email_from: email_from?,
                apple_audiences: apple_audiences?,
                google_audiences: google_audiences?,
                apple_keys_url: apple_keys_url?,
                google_keys_url: google_keys_url?,
                relying_party: relying_party?,
                android_apps: android_apps?,
                apple_app_ids: apple_app_ids?,
                billing: billing?,
                test_purchases: test_purchases?,
            })
        })();
        env.finish(config)
    }
}

/// RevenueCat's settings, or none when none of the three is set, which leaves billing off; `None`
/// when only some are, each one left out named as missing: half of them would take money and give
/// nothing.
fn billing(env: &mut Environment) -> Option<Option<BillingConfig>> {
    if !env.any_is_set(&ApiConfig::BILLING) {
        return Some(None);
    }
    let project = env.required(API_REVENUECAT_PROJECT);
    let secret_key = env.required(API_REVENUECAT_SECRET_KEY);
    let webhook_secret = env.required(API_REVENUECAT_WEBHOOK_SECRET);
    Some(Some(BillingConfig {
        project: project?,
        secret_key: secret_key?,
        webhook_secret: webhook_secret?,
    }))
}

/// Whether test purchases count: not unless the environment says so, and never in production. While
/// `APP_ENV` is missing or not valid, that variable is named already.
fn test_purchases(env: &mut Environment, app_env: Option<AppEnv>) -> Option<TestPurchasesValue> {
    if !env.any_is_set(&[API_REVENUECAT_TEST_PURCHASES]) {
        return Some(TestPurchasesValue(TestPurchases::Drop));
    }
    let value: TestPurchasesValue = env.required(API_REVENUECAT_TEST_PURCHASES)?;
    if app_env == Some(AppEnv::Production) && value.get() == TestPurchases::Count {
        env.refuse(API_REVENUECAT_TEST_PURCHASES, NOT_IN_PRODUCTION);
        return None;
    }
    Some(value)
}

/// `value`, unless it is `.env.example`'s where the binary does not run `local`: that one is
/// public, so it is refused by its variable's name. While `APP_ENV` is missing or not valid,
/// where the binary runs is unknown, and that variable is named already.
fn refuse_the_example<T>(
    env: &mut Environment,
    app_env: Option<AppEnv>,
    name: &'static str,
    value: Option<T>,
    is_example: impl Fn(&T) -> bool,
) -> Option<T> {
    let value = value?;
    let deployed = app_env.is_some_and(|app_env| app_env != AppEnv::Local);
    if deployed && is_example(&value) {
        env.refuse(name, NOT_THE_EXAMPLE);
        return None;
    }
    Some(value)
}

/// `key`, unless it is one of `others`, in every `APP_ENV`. A retention digest is the HMAC of the
/// same message as a sign-in's digest, so under one key the two would be equal (BAR-112 plan S9);
/// and a draft's fingerprints have a key of their own by BAR-49 plan R3. While any is
/// missing or not valid, it is named already.
fn refuse_a_shared_key(
    env: &mut Environment,
    name: &'static str,
    key: Option<Secret<HmacKeyValue>>,
    others: &[Option<&Secret<HmacKeyValue>>],
    expected: &'static str,
) -> Option<Secret<HmacKeyValue>> {
    let key = key?;
    let fingerprint = key.expose().0.fingerprint();
    let is_shared = |other: &&Secret<HmacKeyValue>| other.expose().0.fingerprint() == fingerprint;
    if others.iter().flatten().any(is_shared) {
        env.refuse(name, expected);
        return None;
    }
    Some(key)
}

/// The relying party the passkeys' library builds from its id, its origins and the Android apps'
/// fingerprints. When the library refuses it, the variable it names is recorded as not valid
/// (BAR-95 plan R7). While one of the three is missing or not valid, it is named already.
fn relying_party(
    env: &mut Environment,
    id: Option<RelyingPartyIdValue>,
    origins: Option<PasskeyOriginsValue>,
    android_apps: Option<&AndroidAppsValue>,
) -> Option<RelyingParty> {
    let (id, origins, android_apps) = (id?, origins?, android_apps?);
    let fingerprints: Vec<[u8; 32]> = android_apps.0.iter().map(|app| app.fingerprint).collect();
    match RelyingParty::new(&id.0, &origins.0, &fingerprints) {
        Ok(relying_party) => Some(relying_party),
        Err(error) => {
            let (name, expected) = refused_under(error);
            env.refuse(name, expected);
            None
        }
    }
}

/// The variable a refusal of the library names: an origin outside the relying party is the
/// origins', any other refusal the relying party's own.
fn refused_under(error: RelyingPartyError) -> (&'static str, &'static str) {
    match error {
        RelyingPartyError::Origin => (API_PASSKEY_ORIGINS, PasskeyOriginsValue::EXPECTED),
        RelyingPartyError::Id => (API_PASSKEY_RP_ID, RelyingPartyIdValue::EXPECTED),
    }
}

/// What `barras-api migrate` reads: the primary database alone, so that a deploy step needs no
/// other setting.
#[derive(Debug)]
pub struct MigrateConfig {
    pub database_url: Secret<DatabaseUrlValue>,
}

impl MigrateConfig {
    /// Every variable the configuration reads.
    pub const VARIABLES: &[&str] = &[API_DATABASE_URL];

    /// The configuration `env` holds, or the problem with its one variable.
    pub fn from_env(mut env: Environment) -> Result<Self, ConfigError> {
        let database_url = env.required(API_DATABASE_URL);
        let config = database_url.map(|database_url| Self { database_url });
        env.finish(config)
    }
}

/// What `barras-api seed` and `barras-api reset` read: where the binary runs, since both change
/// only a local database, and the database.
#[derive(Debug)]
pub struct LocalDatabaseConfig {
    pub env: AppEnv,
    pub database_url: Secret<DatabaseUrlValue>,
}

impl LocalDatabaseConfig {
    /// Every variable the configuration reads, in the order it reads them.
    pub const VARIABLES: &[&str] = &[APP_ENV, API_DATABASE_URL];

    /// The configuration `env` holds, or every variable that is missing or not valid, at once.
    pub fn from_env(mut env: Environment) -> Result<Self, ConfigError> {
        let app_env = env.required(APP_ENV);
        let database_url = env.required(API_DATABASE_URL);
        let config = (|| {
            Some(Self {
                env: app_env?,
                database_url: database_url?,
            })
        })();
        env.finish(config)
    }
}

/// What `barras-api retained-consents` reads (BAR-112 plan S10): where the binary runs, since
/// `.env.example`'s retention key serves `local` alone, the database, and the key that digests
/// the address it is given.
#[derive(Debug)]
pub struct RetainedConsentsConfig {
    pub database_url: Secret<DatabaseUrlValue>,
    pub retention_key: Secret<HmacKeyValue>,
}

impl RetainedConsentsConfig {
    /// Every variable the configuration reads, in the order it reads them.
    pub const VARIABLES: &[&str] = &[APP_ENV, API_DATABASE_URL, API_RETENTION_KEY];

    /// The configuration `env` holds, or every variable that is missing or not valid, at once.
    pub fn from_env(mut env: Environment) -> Result<Self, ConfigError> {
        let app_env = env.required(APP_ENV);
        let database_url = env.required(API_DATABASE_URL);
        let retention_key = env.required(API_RETENTION_KEY);
        let retention_key = refuse_the_example(
            &mut env,
            app_env,
            API_RETENTION_KEY,
            retention_key,
            |key: &Secret<HmacKeyValue>| key.expose().0.fingerprint() == EXAMPLE_RETENTION_KEY,
        );
        let config = (|| {
            app_env?;
            Some(Self {
                database_url: database_url?,
                retention_key: retention_key?,
            })
        })();
        env.finish(config)
    }
}

/// A database URL read from a variable, as the postgres adapter's rule accepts it (spec §5): it
/// names its user, password, host, port and database, so that no part of it comes from anywhere
/// else. The rule is the adapter's and the trait the start-up crate's, so a type of the binary
/// joins the two.
///
/// It keeps the adapter's URL, never the text it was read from, and has no `Debug`: both hold the
/// password.
pub struct DatabaseUrlValue(DatabaseUrl);

impl DatabaseUrlValue {
    /// The URL, for the adapter.
    pub fn get(&self) -> &DatabaseUrl {
        &self.0
    }
}

impl FromEnvValue for DatabaseUrlValue {
    // What the rule refuses besides a missing part too, so that a URL refused for one of those
    // never seems to meet the line that names it.
    const EXPECTED: &'static str = "a postgres:// URL that names its user, password, host, port \
                                    and database, without an IPv6 address in brackets or several \
                                    hosts, and without a query string but sslmode=verify-full \
                                    and sslrootcert=<absolute path> together, and with \
                                    PGHOSTADDR unset";

    fn from_env_value(raw: &str) -> Option<Self> {
        // The trait answers only whether the text is a value, so the adapter's reason goes with
        // the text: the problem line names the variable and what a value must look like.
        DatabaseUrl::parse(raw).ok().map(Self)
    }
}

/// A Valkey URL read from a variable, as the Valkey adapter's rule accepts it (BAR-5 spec §5): it
/// names its host and its port, and carries no query string, through which the driver would take
/// settings the client sets itself, and no fragment, through which it would leave the server's
/// certificate unchecked. A `rediss://` one connects over TLS and verifies the server against the
/// system's roots (BAR-12 spec §3.7). The rule is the adapter's and the trait the start-up
/// crate's, so a type of the binary joins the two.
///
/// It keeps the adapter's URL, never the text it was read from, and has no `Debug`: both may hold
/// the password.
pub struct ValkeyUrlValue(ValkeyUrl);

impl ValkeyUrlValue {
    /// The URL, for the adapter.
    pub fn get(&self) -> &ValkeyUrl {
        &self.0
    }
}

impl FromEnvValue for ValkeyUrlValue {
    const EXPECTED: &'static str = "a redis:// or rediss:// URL that names its host and port, \
                                    without a query string or a fragment";

    fn from_env_value(raw: &str) -> Option<Self> {
        // As for a database URL: the adapter's reason stays out of the line, which names the
        // variable and what a value must look like.
        ValkeyUrl::parse(raw).ok().map(Self)
    }
}

/// The keys of the access tokens, read from a variable as the crypto adapter's rule accepts them
/// (BAR-14 spec §3.4). No `Debug`: it holds the private keys.
pub struct AccessTokenKeysValue(AccessTokenKeys);

impl AccessTokenKeysValue {
    /// The keys, for the signer that keeps them.
    pub fn into_inner(self) -> AccessTokenKeys {
        self.0
    }
}

impl FromEnvValue for AccessTokenKeysValue {
    const EXPECTED: &'static str = "<kid>:<standard base64 of the PKCS#8 DER of an Ed25519 \
                                    key>, one or more separated by commas, each kid of its own \
                                    and 1 to 64 characters of A-Z a-z 0-9 . _ -";

    fn from_env_value(raw: &str) -> Option<Self> {
        // As for a URL: the adapter's reason stays out of the line, which names the variable.
        AccessTokenKeys::parse(raw).ok().map(Self)
    }
}

/// The key of the HMACs, read from a variable as the crypto adapter's rule accepts it. No
/// `Debug`: it is a secret.
pub struct HmacKeyValue(HmacKey);

impl HmacKeyValue {
    /// The key, for the adapter that keeps it.
    pub fn into_inner(self) -> HmacKey {
        self.0
    }
}

impl FromEnvValue for HmacKeyValue {
    const EXPECTED: &'static str = "32 bytes in standard base64";

    fn from_env_value(raw: &str) -> Option<Self> {
        HmacKey::parse(raw).ok().map(Self)
    }
}

/// The mail server's URL, read from a variable as the providers adapter's rule accepts it
/// (ADR-0040). It keeps the adapter's URL, never the text it was read from, and has no `Debug`:
/// both may hold the password.
pub struct SmtpUrlValue(SmtpUrl);

impl SmtpUrlValue {
    /// The URL, for the adapter.
    pub fn get(&self) -> &SmtpUrl {
        &self.0
    }
}

impl FromEnvValue for SmtpUrlValue {
    const EXPECTED: &'static str = "an smtp:// or smtps:// URL that names its host, with both a \
                                    user and a password or neither, and without a path, a query \
                                    string or a fragment";

    fn from_env_value(raw: &str) -> Option<Self> {
        SmtpUrl::parse(raw).ok().map(Self)
    }
}

/// The address the email codes are sent from, read as identity reads any address.
#[derive(Debug)]
pub struct EmailFromValue(EmailAddress);

impl EmailFromValue {
    /// The address.
    pub fn get(&self) -> &EmailAddress {
        &self.0
    }
}

impl FromEnvValue for EmailFromValue {
    const EXPECTED: &'static str = "an email address of visible ASCII characters, with one @ and \
                                    a dot in its domain";

    fn from_env_value(raw: &str) -> Option<Self> {
        EmailAddress::parse(raw).ok().map(Self)
    }
}

/// The audiences one provider's ID tokens may name: one or more values separated by commas, each 1
/// to 255 characters of `A-Z a-z 0-9 . _ -`, which an app's bundle id and an OAuth client id are.
/// The characters are those of `.env.example`'s rule, so that a list travels through it whole.
#[derive(Debug)]
pub struct AudiencesValue(Vec<String>);

impl AudiencesValue {
    /// The audiences, in the order given.
    pub fn get(&self) -> &[String] {
        &self.0
    }
}

impl FromEnvValue for AudiencesValue {
    const EXPECTED: &'static str = "one or more values separated by commas, each 1 to 255 \
                                    characters of A-Z a-z 0-9 . _ -";

    fn from_env_value(raw: &str) -> Option<Self> {
        raw.split(',')
            .map(|audience| is_audience(audience).then(|| audience.to_owned()))
            .collect::<Option<_>>()
            .map(Self)
    }
}

fn is_audience(text: &str) -> bool {
    (1..=255).contains(&text.len())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// The relying party's id, the domain every passkey is bound to: a lower-case DNS name, never an IP
/// address, which the library would take as a name (BAR-95 plan R7).
#[derive(Debug)]
pub struct RelyingPartyIdValue(String);

impl FromEnvValue for RelyingPartyIdValue {
    const EXPECTED: &'static str = "a lower-case DNS name of 1 to 253 characters, without a scheme \
                                    or a port: labels of 1 to 63 characters of a-z 0-9 -, neither \
                                    starting nor ending with -, the last starting with a letter, \
                                    so that it is no IP address";

    fn from_env_value(raw: &str) -> Option<Self> {
        is_dns_name(raw).then(|| Self(raw.to_owned()))
    }
}

/// Whether `text` is a name by the rule of [`RelyingPartyIdValue`]. A last label that starts with
/// a letter is no number, so no URL parser reads the name as an IPv4 address. An empty text is
/// one empty label, which [`is_dns_label`] refuses.
fn is_dns_name(text: &str) -> bool {
    text.len() <= 253
        && text.split('.').all(is_dns_label)
        && text
            .rsplit('.')
            .next()
            .is_some_and(|last| last.starts_with(|first: char| first.is_ascii_lowercase()))
}

fn is_dns_label(label: &str) -> bool {
    (1..=63).contains(&label.len())
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// The `https://` origins the apps send, in the order given. The Android apps' origins are not
/// among them: they come from [`AndroidAppsValue`] (BAR-95 plan R7).
#[derive(Debug)]
pub struct PasskeyOriginsValue(Vec<String>);

impl FromEnvValue for PasskeyOriginsValue {
    const EXPECTED: &'static str = "one or more https://<host> separated by commas, each host \
                                    API_PASSKEY_RP_ID or a name under it, by the same rule, \
                                    without a port, a path, a query string or a fragment";

    fn from_env_value(raw: &str) -> Option<Self> {
        raw.split(',')
            .map(|origin| {
                let host = origin.strip_prefix("https://")?;
                is_dns_name(host).then(|| origin.to_owned())
            })
            .collect::<Option<_>>()
            .map(Self)
    }
}

/// The iOS apps that may use the passkeys, each `<team id>.<bundle id>`, in the order given.
#[derive(Debug)]
pub struct AppleAppIdsValue(Vec<String>);

impl AppleAppIdsValue {
    /// The app ids, in the order given.
    pub fn get(&self) -> &[String] {
        &self.0
    }
}

impl FromEnvValue for AppleAppIdsValue {
    const EXPECTED: &'static str = "one or more <team id>.<bundle id> separated by commas, the \
                                    team id 10 characters of A-Z 0-9 and the bundle id 1 to 155 \
                                    characters of A-Z a-z 0-9 . -";

    fn from_env_value(raw: &str) -> Option<Self> {
        raw.split(',')
            .map(|app_id| is_apple_app_id(app_id).then(|| app_id.to_owned()))
            .collect::<Option<_>>()
            .map(Self)
    }
}

fn is_apple_app_id(text: &str) -> bool {
    text.split_once('.').is_some_and(|(team, bundle)| {
        team.len() == 10
            && team
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
            && (1..=155).contains(&bundle.len())
            && bundle
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
    })
}

/// The Android apps that may use the passkeys, in the order given. A package signed by two
/// certificates is listed twice.
#[derive(Debug)]
pub struct AndroidAppsValue(Vec<AndroidApp>);

impl AndroidAppsValue {
    /// The apps, in the order given.
    pub fn get(&self) -> &[AndroidApp] {
        &self.0
    }
}

impl FromEnvValue for AndroidAppsValue {
    const EXPECTED: &'static str = "one or more <package>@<fingerprint> separated by commas, the \
                                    package two or more segments joined by ., each a letter then \
                                    letters, digits or _, at most 255 characters, and the \
                                    fingerprint the SHA-256 of its signing certificate, 32 pairs \
                                    of hex digits joined by :";

    fn from_env_value(raw: &str) -> Option<Self> {
        raw.split(',')
            .map(AndroidApp::parse)
            .collect::<Option<_>>()
            .map(Self)
    }
}

/// An Android app: its package, and the SHA-256 of the certificate that signs it.
#[derive(Debug)]
pub struct AndroidApp {
    package: String,
    fingerprint: [u8; 32],
}

impl AndroidApp {
    /// `<package>@<fingerprint>`, or `None`.
    fn parse(text: &str) -> Option<Self> {
        let (package, fingerprint) = text.split_once('@')?;
        Some(Self {
            package: is_android_package(package).then(|| package.to_owned())?,
            fingerprint: parse_fingerprint(fingerprint)?,
        })
    }

    /// The package, as given.
    pub fn package(&self) -> &str {
        &self.package
    }

    /// The SHA-256 of the signing certificate.
    pub fn fingerprint(&self) -> [u8; 32] {
        self.fingerprint
    }
}

fn is_android_package(text: &str) -> bool {
    text.len() <= 255 && text.split('.').count() >= 2 && text.split('.').all(is_package_segment)
}

fn is_package_segment(segment: &str) -> bool {
    let mut bytes = segment.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// 32 pairs of hex digits joined by `:`, in either case, as the bytes they stand for.
fn parse_fingerprint(text: &str) -> Option<[u8; 32]> {
    let bytes: Vec<u8> = text.split(':').map(parse_hex_pair).collect::<Option<_>>()?;
    bytes.try_into().ok()
}

fn parse_hex_pair(pair: &str) -> Option<u8> {
    // Hex digits alone: from_str_radix takes a leading `+` too.
    if pair.len() != 2 || !pair.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u8::from_str_radix(pair, 16).ok()
}

/// The URL a provider's source is read from, as the keys of Apple's or Google's ID tokens, read from
/// a variable as the providers adapter's rule accepts it (ADR-0035). It is no secret, and shows its
/// host alone all the same.
#[derive(Debug)]
pub struct SourceUrlValue(SourceUrl);

impl SourceUrlValue {
    /// The URL, for the adapter.
    pub fn get(&self) -> &SourceUrl {
        &self.0
    }
}

impl FromEnvValue for SourceUrlValue {
    const EXPECTED: &'static str = "an https:// URL, or an http:// one on a loopback host";

    fn from_env_value(raw: &str) -> Option<Self> {
        SourceUrl::parse(raw).ok().map(Self)
    }
}

/// What `barras-api` needs of RevenueCat, whole.
#[derive(Debug)]
pub struct BillingConfig {
    pub project: RevenueCatProjectValue,
    /// Reads what a customer bought, and writes nothing.
    pub secret_key: Secret<ServiceSecret>,
    /// Signs RevenueCat's notices.
    pub webhook_secret: Secret<ServiceSecret>,
}

/// The project of RevenueCat, read from a variable as the providers adapter's rule accepts it. It is
/// no secret.
#[derive(Debug)]
pub struct RevenueCatProjectValue(RevenueCatProject);

impl RevenueCatProjectValue {
    pub fn get(&self) -> &RevenueCatProject {
        &self.0
    }
}

impl FromEnvValue for RevenueCatProjectValue {
    const EXPECTED: &'static str = "the project's id, 1 to 64 letters, digits, _ and -";

    fn from_env_value(raw: &str) -> Option<Self> {
        RevenueCatProject::parse(raw).map(Self)
    }
}

/// Whether test purchases count, read from a variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TestPurchasesValue(TestPurchases);

impl TestPurchasesValue {
    pub fn get(self) -> TestPurchases {
        self.0
    }
}

impl FromEnvValue for TestPurchasesValue {
    const EXPECTED: &'static str = "one of counted, ignored";

    fn from_env_value(raw: &str) -> Option<Self> {
        match raw {
            "counted" => Some(Self(TestPurchases::Count)),
            "ignored" => Some(Self(TestPurchases::Drop)),
            _ => None,
        }
    }
}

/// The number of proxies in front of the public port, read from a variable, as the HTTP adapter's
/// rule accepts it. The rule is the adapter's and the trait the start-up crate's, so a type of the
/// binary joins the two.
#[derive(Debug)]
pub struct ProxyHopsValue(ProxyHops);

impl ProxyHopsValue {
    /// The number, for the adapter.
    pub fn get(&self) -> ProxyHops {
        self.0
    }
}

impl FromEnvValue for ProxyHopsValue {
    const EXPECTED: &'static str = "a whole number from 0 to 8";

    fn from_env_value(raw: &str) -> Option<Self> {
        // Digits alone: Rust's parse takes a leading `+` too, which no whole number is written with.
        if !raw.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let hops = raw.parse().ok()?;
        ProxyHops::new(hops).map(Self)
    }
}

#[cfg(test)]
mod tests {
    use barras_adapter_crypto::testing::TestKeys;
    use barras_bootstrap::ProblemKind;
    use barras_testkit::{env_file, repository_file};

    use super::*;

    /// What the tests keep secret; no output may show it.
    const PASSWORD: &str = "hunter2-secret";
    const REVENUECAT_KEY: &str = "sk_hunter3_of_a_test";
    const WEBHOOK_SECRET: &str = "whsec_hunter4_of_a_test";

    /// A signing certificate's SHA-256 whose every byte is its index, in either case.
    const FINGERPRINT: &str = "00:01:02:03:04:05:06:07:08:09:0a:0b:0c:0d:0e:0f:\
                               10:11:12:13:14:15:16:17:18:19:1A:1B:1C:1D:1E:1F";

    /// The bytes of [`FINGERPRINT`].
    fn fingerprint() -> [u8; 32] {
        std::array::from_fn(|index| u8::try_from(index).unwrap())
    }

    /// A fingerprint of `pairs` pairs of `pair`, joined by `:`.
    fn fingerprint_of(pair: &str, pairs: usize) -> String {
        vec![pair; pairs].join(":")
    }

    fn summary(error: &ConfigError) -> Vec<(&'static str, ProblemKind)> {
        error
            .problems()
            .iter()
            .map(|problem| (problem.name(), problem.kind()))
            .collect()
    }

    fn address(text: &str) -> SocketAddr {
        text.parse().unwrap()
    }

    fn database_url(host: &str) -> String {
        format!("postgres://barras:{PASSWORD}@{host}/barras")
    }

    fn valkey_url(host: &str) -> String {
        format!("redis://barras:{PASSWORD}@{host}")
    }

    /// A whole configuration, every value valid, with `changed` over it.
    fn environment(changed: &[(&'static str, &str)]) -> Environment {
        Environment::from_pairs(pairs(changed))
    }

    /// The value `.env.example` gives `name`.
    fn example(name: &str) -> String {
        env_file(repository_file(".env.example"))
            .into_iter()
            .find_map(|(variable, value)| (variable == name).then_some(value))
            .unwrap()
    }

    /// The variables of a whole configuration, every value valid, with `changed` after them. Its
    /// keys are fresh ones, never `.env.example`'s, which `staging` refuses.
    fn pairs(changed: &[(&'static str, &str)]) -> Vec<(&'static str, String)> {
        let primary = database_url("127.0.0.1:5433");
        let replica = database_url("replica.example:5432");
        let valkey = valkey_url("valkey.example:6379");
        let keys = TestKeys::generate();
        let smtp = format!("smtps://barras:{PASSWORD}@smtp.example");
        let android_app = format!("co.barras.app@{FINGERPRINT}");
        let valid = [
            ("APP_ENV", "staging"),
            ("LOG_LEVEL", "warn"),
            ("API_BIND_ADDR", "127.0.0.1:8080"),
            ("API_INTERNAL_BIND_ADDR", "[::1]:9080"),
            ("API_DATABASE_URL", primary.as_str()),
            ("API_DATABASE_READ_URL", replica.as_str()),
            ("API_DATABASE_POOL_SIZE", "12"),
            ("API_VALKEY_URL", valkey.as_str()),
            ("API_PROXY_HOPS", "1"),
            ("API_ACCESS_TOKEN_KEYS", keys.access_token_keys.as_str()),
            ("API_HMAC_KEY", keys.hmac_key.as_str()),
            ("API_RETENTION_KEY", keys.retention_key.as_str()),
            ("API_DRAFT_KEY", keys.draft_key.as_str()),
            ("API_SMTP_URL", smtp.as_str()),
            ("API_EMAIL_FROM", "No-Reply@Barras.example"),
            ("API_APPLE_AUDIENCES", "co.barras.app,co.barras.web"),
            ("API_GOOGLE_AUDIENCES", "123-ios.apps.googleusercontent.com"),
            ("API_APPLE_KEYS_URL", "https://appleid.apple.com/auth/keys"),
            (
                "API_GOOGLE_KEYS_URL",
                "https://www.googleapis.com/oauth2/v3/certs",
            ),
            ("API_PASSKEY_RP_ID", "barras.example"),
            (
                "API_PASSKEY_ORIGINS",
                "https://barras.example,https://app.barras.example",
            ),
            ("API_ANDROID_APPS", android_app.as_str()),
            ("API_APPLE_APP_IDS", "ABCDE12345.co.barras.app"),
            ("API_REVENUECAT_PROJECT", "proj1ab2c3d4"),
            ("API_REVENUECAT_SECRET_KEY", REVENUECAT_KEY),
            ("API_REVENUECAT_WEBHOOK_SECRET", WEBHOOK_SECRET),
            ("API_REVENUECAT_TEST_PURCHASES", "ignored"),
        ];
        valid
            .iter()
            .chain(changed)
            .map(|&(name, value)| (name, value.to_owned()))
            .collect()
    }

    #[test]
    fn every_variable_is_read_into_its_type() {
        let config = ApiConfig::from_env(environment(&[])).unwrap();

        assert_eq!(config.env, AppEnv::Staging);
        assert_eq!(config.log_level, LogLevel::Warn);
        assert_eq!(config.bind_addr, address("127.0.0.1:8080"));
        assert_eq!(config.internal_bind_addr, address("[::1]:9080"));
        assert_eq!(config.database_pool_size.get(), 12);
        assert_eq!(config.proxy_hops.get(), ProxyHops::new(1).unwrap());
        assert_eq!(
            config.email_from.get(),
            &EmailAddress::parse("no-reply@barras.example").unwrap()
        );
        assert_eq!(
            config.apple_audiences.get(),
            ["co.barras.app", "co.barras.web"]
        );
        assert_eq!(
            config.google_audiences.get(),
            ["123-ios.apps.googleusercontent.com"]
        );
        assert_eq!(
            config.apple_keys_url.get().url().as_str(),
            "https://appleid.apple.com/auth/keys"
        );
        assert_eq!(
            config.google_keys_url.get().url().as_str(),
            "https://www.googleapis.com/oauth2/v3/certs"
        );
        assert_eq!(
            format!("{:?}", config.relying_party),
            r#"RelyingParty { id: "barras.example", .. }"#
        );
        assert_eq!(
            android_apps(&config.android_apps),
            [("co.barras.app", fingerprint())]
        );
        assert_eq!(config.apple_app_ids.get(), ["ABCDE12345.co.barras.app"]);
    }

    /// Each app's package and fingerprint, in their order.
    fn android_apps(apps: &AndroidAppsValue) -> Vec<(&str, [u8; 32])> {
        apps.get()
            .iter()
            .map(|app| (app.package(), app.fingerprint()))
            .collect()
    }

    #[test]
    fn the_configuration_shows_no_url_and_no_key() {
        let config = ApiConfig::from_env(environment(&[])).unwrap();

        let shown = format!("{config:?}");

        assert!(shown.contains("database_url: [redacted]"), "{shown}");
        assert!(shown.contains("database_read_url: [redacted]"), "{shown}");
        assert!(shown.contains("valkey_url: [redacted]"), "{shown}");
        assert!(shown.contains("access_token_keys: [redacted]"), "{shown}");
        assert!(shown.contains("hmac_key: [redacted]"), "{shown}");
        assert!(shown.contains("retention_key: [redacted]"), "{shown}");
        assert!(shown.contains("smtp_url: [redacted]"), "{shown}");
        for secret in [PASSWORD, REVENUECAT_KEY, WEBHOOK_SECRET] {
            assert!(!shown.contains(secret), "{shown}");
        }
        assert!(!shown.contains("smtp.example"), "{shown}");
        assert!(!shown.contains("127.0.0.1:5433"), "{shown}");
        assert!(!shown.contains("valkey.example"), "{shown}");
        assert!(!shown.contains("/auth/keys"), "{shown}");
    }

    #[test]
    fn an_empty_environment_names_every_variable_in_the_order_read() {
        let env = Environment::from_pairs(std::iter::empty::<(&str, &str)>());

        let error = ApiConfig::from_env(env).unwrap_err();

        let every_variable: Vec<_> = ApiConfig::VARIABLES
            .iter()
            .filter(|name| !ApiConfig::OPTIONAL.contains(name))
            .map(|&name| (name, ProblemKind::Missing))
            .collect();
        assert_eq!(summary(&error), every_variable);
        assert_eq!(
            ApiConfig::VARIABLES,
            [
                "APP_ENV",
                "LOG_LEVEL",
                "API_BIND_ADDR",
                "API_INTERNAL_BIND_ADDR",
                "API_DATABASE_URL",
                "API_DATABASE_READ_URL",
                "API_DATABASE_POOL_SIZE",
                "API_VALKEY_URL",
                "API_PROXY_HOPS",
                "API_ACCESS_TOKEN_KEYS",
                "API_HMAC_KEY",
                "API_RETENTION_KEY",
                "API_DRAFT_KEY",
                "API_SMTP_URL",
                "API_EMAIL_FROM",
                "API_APPLE_AUDIENCES",
                "API_GOOGLE_AUDIENCES",
                "API_APPLE_KEYS_URL",
                "API_GOOGLE_KEYS_URL",
                "API_PASSKEY_RP_ID",
                "API_PASSKEY_ORIGINS",
                "API_ANDROID_APPS",
                "API_APPLE_APP_IDS",
                "API_REVENUECAT_PROJECT",
                "API_REVENUECAT_SECRET_KEY",
                "API_REVENUECAT_WEBHOOK_SECRET",
                "API_REVENUECAT_TEST_PURCHASES",
            ]
        );
    }

    #[test]
    fn revenuecat_s_three_settings_switch_billing_on() {
        let config = ApiConfig::from_env(environment(&[])).unwrap();

        assert_eq!(config.test_purchases.get(), TestPurchases::Drop);
        let billing = config.billing.unwrap();
        assert_eq!(
            Some(billing.project.get()),
            RevenueCatProject::parse("proj1ab2c3d4").as_ref()
        );
        assert_eq!(billing.secret_key.expose().as_str(), REVENUECAT_KEY);
        assert_eq!(billing.webhook_secret.expose().as_str(), WEBHOOK_SECRET);
    }

    #[test]
    fn without_any_of_the_three_which_an_empty_one_counts_as_billing_is_off() {
        let config =
            ApiConfig::from_env(environment(&ApiConfig::BILLING.map(|name| (name, "")))).unwrap();

        assert!(config.billing.is_none());
    }

    #[test]
    fn one_of_the_three_left_out_is_named_as_missing() {
        for name in ApiConfig::BILLING {
            let error = ApiConfig::from_env(environment(&[(name, "")])).unwrap_err();

            assert_eq!(summary(&error), [(name, ProblemKind::Missing)]);
            assert!(!error.to_string().contains("hunter"), "{error}");
        }
    }

    #[test]
    fn a_project_that_is_no_segment_of_a_path_is_refused() {
        let changed = [("API_REVENUECAT_PROJECT", "proj/../other")];
        let error = ApiConfig::from_env(environment(&changed)).unwrap_err();

        let named = [("API_REVENUECAT_PROJECT", ProblemKind::Invalid)];
        assert_eq!(summary(&error), named);
    }

    #[test]
    fn a_secret_of_revenuecat_with_white_space_around_it_or_too_short_is_refused_by_its_name() {
        for name in ["API_REVENUECAT_SECRET_KEY", "API_REVENUECAT_WEBHOOK_SECRET"] {
            for value in [
                " sk_hunter5_of_a_test",
                "sk_hunter5_of_a_test\n",
                "sk_hunter5_shor",
            ] {
                let error = ApiConfig::from_env(environment(&[(name, value)])).unwrap_err();

                assert_eq!(summary(&error), [(name, ProblemKind::Invalid)]);
                assert!(!error.to_string().contains("hunter"), "{error}");
            }
            let shortest = environment(&[(name, "sk_hunter5_short")]);
            assert!(ApiConfig::from_env(shortest).is_ok());
        }
    }

    #[test]
    fn test_purchases_are_ignored_unless_the_configuration_says_otherwise() {
        let name = "API_REVENUECAT_TEST_PURCHASES";
        for app_env in ["local", "staging", "production"] {
            let env = environment(&[("APP_ENV", app_env), (name, "")]);

            let config = ApiConfig::from_env(env).unwrap();

            assert_eq!(config.test_purchases.get(), TestPurchases::Drop);
        }
    }

    #[test]
    fn test_purchases_count_anywhere_but_in_production() {
        let name = "API_REVENUECAT_TEST_PURCHASES";
        let read = |app_env, value| {
            ApiConfig::from_env(environment(&[("APP_ENV", app_env), (name, value)]))
        };

        let staging = read("staging", "counted").unwrap();
        assert_eq!(staging.test_purchases.get(), TestPurchases::Count);
        assert!(read("production", "ignored").is_ok());
        for (app_env, value) in [("production", "counted"), ("staging", "true")] {
            let error = read(app_env, value).unwrap_err();
            assert_eq!(summary(&error), [(name, ProblemKind::Invalid)]);
        }
    }

    #[test]
    fn the_fingerprints_compiled_in_are_those_of_the_env_example_keys() {
        let keys = AccessTokenKeys::parse(&example("API_ACCESS_TOKEN_KEYS")).unwrap();
        let hmac_key = HmacKey::parse(&example("API_HMAC_KEY")).unwrap();
        let retention_key = HmacKey::parse(&example("API_RETENTION_KEY")).unwrap();
        let draft_key = HmacKey::parse(&example("API_DRAFT_KEY")).unwrap();

        assert_eq!(
            keys.fingerprints().collect::<Vec<_>>(),
            [EXAMPLE_ACCESS_TOKEN_KEY]
        );
        assert_eq!(hmac_key.fingerprint(), EXAMPLE_HMAC_KEY);
        assert_eq!(retention_key.fingerprint(), EXAMPLE_RETENTION_KEY);
        assert_eq!(draft_key.fingerprint(), EXAMPLE_DRAFT_KEY);
    }

    #[test]
    fn outside_local_the_env_example_keys_are_refused_each_by_its_name() {
        for app_env in ["staging", "production"] {
            let env = environment(&[
                ("APP_ENV", app_env),
                ("API_ACCESS_TOKEN_KEYS", &example("API_ACCESS_TOKEN_KEYS")),
                ("API_HMAC_KEY", &example("API_HMAC_KEY")),
                ("API_RETENTION_KEY", &example("API_RETENTION_KEY")),
                ("API_DRAFT_KEY", &example("API_DRAFT_KEY")),
            ]);

            let error = ApiConfig::from_env(env).unwrap_err();

            assert_eq!(
                error.to_string(),
                "API_ACCESS_TOKEN_KEYS is not valid: expected a key of its own, since \
                 .env.example's is public and serves APP_ENV=local alone\n\
                 API_HMAC_KEY is not valid: expected a key of its own, since .env.example's is \
                 public and serves APP_ENV=local alone\n\
                 API_RETENTION_KEY is not valid: expected a key of its own, since \
                 .env.example's is public and serves APP_ENV=local alone\n\
                 API_DRAFT_KEY is not valid: expected a key of its own, since .env.example's is \
                 public and serves APP_ENV=local alone",
                "{app_env}"
            );
        }
    }

    #[test]
    fn the_env_example_key_is_refused_wherever_it_stands_in_the_list() {
        let keys = format!(
            "{},{}",
            TestKeys::generate()
                .access_token_keys
                .replacen("test:", "mine:", 1),
            example("API_ACCESS_TOKEN_KEYS")
        );

        let error =
            ApiConfig::from_env(environment(&[("API_ACCESS_TOKEN_KEYS", &keys)])).unwrap_err();

        assert_eq!(
            summary(&error),
            [("API_ACCESS_TOKEN_KEYS", ProblemKind::Invalid)]
        );
    }

    #[test]
    fn locally_the_env_example_keys_serve() {
        let env = environment(&[
            ("APP_ENV", "local"),
            ("API_ACCESS_TOKEN_KEYS", &example("API_ACCESS_TOKEN_KEYS")),
            ("API_HMAC_KEY", &example("API_HMAC_KEY")),
            ("API_RETENTION_KEY", &example("API_RETENTION_KEY")),
            ("API_DRAFT_KEY", &example("API_DRAFT_KEY")),
        ]);

        assert!(ApiConfig::from_env(env).is_ok());
    }

    #[test]
    fn where_the_binary_runs_unknown_no_key_is_refused_for_being_the_example() {
        let env = environment(&[
            ("APP_ENV", "test"),
            ("API_ACCESS_TOKEN_KEYS", &example("API_ACCESS_TOKEN_KEYS")),
            ("API_HMAC_KEY", &example("API_HMAC_KEY")),
            ("API_RETENTION_KEY", &example("API_RETENTION_KEY")),
            ("API_DRAFT_KEY", &example("API_DRAFT_KEY")),
        ]);

        let error = ApiConfig::from_env(env).unwrap_err();

        assert_eq!(summary(&error), [("APP_ENV", ProblemKind::Invalid)]);
    }

    #[test]
    fn a_key_list_the_adapter_refuses_is_named_with_what_is_expected_and_never_shown() {
        let key = TestKeys::generate().access_token_keys;
        let secret = key.split_once(':').unwrap().1.to_owned();
        for refused in [
            secret.clone(),
            format!("{key},{key}"),
            format!("{key},"),
            format!("bad kid:{secret}"),
            format!("test:{}", &secret[1..]),
            format!("test:{}", example("API_HMAC_KEY")),
        ] {
            let error = ApiConfig::from_env(environment(&[("API_ACCESS_TOKEN_KEYS", &refused)]))
                .unwrap_err();

            assert_eq!(
                error.to_string(),
                "API_ACCESS_TOKEN_KEYS is not valid: expected <kid>:<standard base64 of the \
                 PKCS#8 DER of an Ed25519 key>, one or more separated by commas, each kid of its \
                 own and 1 to 64 characters of A-Z a-z 0-9 . _ -",
                "{refused}"
            );
            let shown = format!("{error:?}");
            assert!(!shown.contains(&secret[..16]), "{shown}");
        }
    }

    #[test]
    fn an_hmac_retention_or_draft_key_that_is_not_32_bytes_in_standard_base64_is_named_and_never_shown()
     {
        for name in ["API_HMAC_KEY", "API_RETENTION_KEY", "API_DRAFT_KEY"] {
            for refused in [
                "c2hvcnQ=",
                "pA9Wc8hJ5B5uQu3o4rPjPcbGZ-CMkYqWNSKnVtwTffw=",
                PASSWORD,
            ] {
                let error = ApiConfig::from_env(environment(&[(name, refused)])).unwrap_err();

                assert_eq!(
                    error.to_string(),
                    format!("{name} is not valid: expected 32 bytes in standard base64"),
                    "{refused}"
                );
                assert!(!format!("{error:?}").contains("hunter2"), "{refused}");
            }
        }
    }

    /// Under one key a retention digest would be the sign-in's digest of the same address, so
    /// the two keys differ wherever the binary runs (BAR-112 plan S9).
    #[test]
    fn a_retention_key_that_is_the_hmac_key_is_refused_wherever_the_binary_runs() {
        let key = TestKeys::generate().hmac_key;
        let example_key = example("API_HMAC_KEY");
        for (app_env, same) in [
            ("local", key.as_str()),
            ("staging", key.as_str()),
            ("production", key.as_str()),
            ("local", example_key.as_str()),
        ] {
            let env = environment(&[
                ("APP_ENV", app_env),
                ("API_HMAC_KEY", same),
                ("API_RETENTION_KEY", same),
            ]);

            let error = ApiConfig::from_env(env).unwrap_err();

            assert_eq!(
                error.to_string(),
                "API_RETENTION_KEY is not valid: expected a key of its own, apart from \
                 API_HMAC_KEY's",
                "{app_env}"
            );
            assert!(!format!("{error:?}").contains(same), "{app_env}");
        }
    }

    /// One key for one use, so that one that leaks opens nothing else.
    #[test]
    fn a_draft_key_that_is_another_of_the_keys_is_refused_wherever_the_binary_runs() {
        let same = TestKeys::generate().draft_key;
        for app_env in ["local", "staging", "production"] {
            for other in ["API_HMAC_KEY", "API_RETENTION_KEY"] {
                let env = environment(&[
                    ("APP_ENV", app_env),
                    (other, &same),
                    ("API_DRAFT_KEY", &same),
                ]);

                let error = ApiConfig::from_env(env).unwrap_err();

                assert_eq!(
                    error.to_string(),
                    "API_DRAFT_KEY is not valid: expected a key of its own, apart from \
                     API_HMAC_KEY's and API_RETENTION_KEY's",
                    "{app_env}, {other}"
                );
                assert!(!format!("{error:?}").contains(&same), "{app_env}, {other}");
            }
        }
    }

    #[test]
    fn a_retention_key_beside_an_hmac_key_refused_is_judged_alone() {
        let key = TestKeys::generate().hmac_key;
        let env = environment(&[("API_HMAC_KEY", PASSWORD), ("API_RETENTION_KEY", &key)]);

        let error = ApiConfig::from_env(env).unwrap_err();

        assert_eq!(summary(&error), [("API_HMAC_KEY", ProblemKind::Invalid)]);
    }

    #[test]
    fn an_smtp_url_the_adapter_refuses_is_named_with_what_is_expected_and_never_shown() {
        for refused in [
            format!("https://barras:{PASSWORD}@smtp.example"),
            format!("smtps://barras:{PASSWORD}@smtp.example/inbox"),
            format!("smtps://barras:{PASSWORD}@smtp.example?tls=off"),
            format!("smtps://barras:{PASSWORD}@smtp.example#{PASSWORD}"),
            format!("smtps://barras@smtp.example?{PASSWORD}"),
            format!("smtps://:{PASSWORD}@smtp.example"),
            format!("not a URL {PASSWORD}"),
        ] {
            let error =
                ApiConfig::from_env(environment(&[("API_SMTP_URL", &refused)])).unwrap_err();

            assert_eq!(
                error.to_string(),
                "API_SMTP_URL is not valid: expected an smtp:// or smtps:// URL that names its \
                 host, with both a user and a password or neither, and without a path, a query \
                 string or a fragment",
                "{refused}"
            );
            assert!(!format!("{error:?}").contains("hunter2"), "{refused}");
        }
    }

    #[test]
    fn a_sender_that_is_not_an_address_is_named() {
        for refused in [
            "no-reply",
            "no reply@barras.example",
            "a@b@barras.example",
            "a@barras",
        ] {
            let error =
                ApiConfig::from_env(environment(&[("API_EMAIL_FROM", refused)])).unwrap_err();

            assert_eq!(
                error.to_string(),
                "API_EMAIL_FROM is not valid: expected an email address of visible ASCII \
                 characters, with one @ and a dot in its domain",
                "{refused}"
            );
        }
    }

    #[test]
    fn an_audience_list_that_breaks_its_rule_is_named() {
        let too_long = "a".repeat(256);
        for name in ["API_APPLE_AUDIENCES", "API_GOOGLE_AUDIENCES"] {
            for refused in [
                ",",
                "co.barras.app,",
                ",co.barras.app",
                "co.barras.app,,co.barras.web",
                "co.barras.app, co.barras.web",
                "co barras app",
                "co.barras.app;co.barras.web",
                "co.barras.app/web",
                "co.barras.café",
                too_long.as_str(),
            ] {
                let error = ApiConfig::from_env(environment(&[(name, refused)])).unwrap_err();

                assert_eq!(
                    error.to_string(),
                    format!(
                        "{name} is not valid: expected one or more values separated by commas, \
                         each 1 to 255 characters of A-Z a-z 0-9 . _ -"
                    ),
                    "{refused}"
                );
            }
        }
    }

    #[test]
    fn an_audience_list_is_its_values_in_their_order() {
        let longest = "a".repeat(255);
        for (accepted, values) in [
            ("co.barras.app", vec!["co.barras.app"]),
            (
                "123-ios.apps.googleusercontent.com,Web_Client-2.x",
                vec!["123-ios.apps.googleusercontent.com", "Web_Client-2.x"],
            ),
            ("b,a,b", vec!["b", "a", "b"]),
            (longest.as_str(), vec![longest.as_str()]),
        ] {
            let audiences = AudiencesValue::from_env_value(accepted).unwrap();

            assert_eq!(audiences.get(), values, "{accepted}");
        }
    }

    #[test]
    fn a_key_set_url_that_breaks_the_providers_rule_is_named() {
        for name in ["API_APPLE_KEYS_URL", "API_GOOGLE_KEYS_URL"] {
            for refused in [
                "http://appleid.apple.com/auth/keys",
                "ftp://127.0.0.1/keys",
                "appleid.apple.com/auth/keys",
            ] {
                let error = ApiConfig::from_env(environment(&[(name, refused)])).unwrap_err();

                assert_eq!(
                    error.to_string(),
                    format!(
                        "{name} is not valid: expected an https:// URL, or an http:// one on a \
                         loopback host"
                    ),
                    "{refused}"
                );
            }
        }
    }

    #[test]
    fn a_key_set_url_on_a_loopback_host_may_be_http() {
        for accepted in ["http://127.0.0.1:9/keys", "http://localhost:9/keys"] {
            assert!(
                SourceUrlValue::from_env_value(accepted).is_some(),
                "{accepted}"
            );
        }
    }

    const RP_ID_REFUSED: &str = "API_PASSKEY_RP_ID is not valid: expected a lower-case DNS name \
                                 of 1 to 253 characters, without a scheme or a port: labels of 1 \
                                 to 63 characters of a-z 0-9 -, neither starting nor ending with \
                                 -, the last starting with a letter, so that it is no IP address";

    const ORIGINS_REFUSED: &str = "API_PASSKEY_ORIGINS is not valid: expected one or more \
                                   https://<host> separated by commas, each host API_PASSKEY_RP_ID \
                                   or a name under it, by the same rule, without a port, a path, a \
                                   query string or a fragment";

    #[test]
    fn a_relying_party_that_breaks_its_rule_is_named() {
        let long_label = format!("{}.example", "a".repeat(64));
        let long_name = format!("{}examples", "a.".repeat(123));
        for refused in [
            "https://barras.example",
            "barras.example:443",
            "Barras.example",
            "-barras.example",
            "barras-.example",
            "barras.example-",
            "127.0.0.1",
            "barras.0x7f",
            "[::1]",
            "barras..example",
            ".barras.example",
            "barras.example.",
            "barras_app.example",
            "barras.café",
            long_label.as_str(),
            long_name.as_str(),
        ] {
            let error =
                ApiConfig::from_env(environment(&[("API_PASSKEY_RP_ID", refused)])).unwrap_err();

            assert_eq!(error.to_string(), RP_ID_REFUSED, "{refused}");
        }
    }

    #[test]
    fn a_relying_party_is_a_dns_name_localhost_among_them() {
        let longest_label = format!("{}.example", "a".repeat(63));
        let longest_name = format!("{}example", "a.".repeat(123));
        for accepted in [
            "localhost",
            "barras.example",
            "api.staging.barras.example",
            "a-1.2b.example",
            "xn--bcher-kva.example",
            longest_label.as_str(),
            longest_name.as_str(),
        ] {
            let origin = format!("https://{accepted}");
            let env = environment(&[
                ("API_PASSKEY_RP_ID", accepted),
                ("API_PASSKEY_ORIGINS", &origin),
            ]);

            let config = ApiConfig::from_env(env).unwrap();

            assert_eq!(
                format!("{:?}", config.relying_party),
                format!("RelyingParty {{ id: {accepted:?}, .. }}")
            );
        }
    }

    #[test]
    fn an_origin_list_that_breaks_its_rule_is_named() {
        for refused in [
            "http://barras.example",
            "https://barras.example:443",
            "https://barras.example/",
            "https://barras.example/sign-in",
            "https://barras.example?app=ios",
            "https://barras.example#app",
            "https://app@barras.example",
            "https://Barras.example",
            "https://127.0.0.1",
            "https://",
            "barras.example",
            ",",
            "https://barras.example,",
            "https://barras.example, https://app.barras.example",
        ] {
            let error =
                ApiConfig::from_env(environment(&[("API_PASSKEY_ORIGINS", refused)])).unwrap_err();

            assert_eq!(error.to_string(), ORIGINS_REFUSED, "{refused}");
        }
    }

    #[test]
    fn an_origin_outside_the_relying_party_is_named_under_the_origins() {
        for refused in [
            "https://other.example",
            "https://notbarras.example",
            "https://example",
            "https://barras.example.other",
            "https://barras.example,https://other.example",
        ] {
            let error =
                ApiConfig::from_env(environment(&[("API_PASSKEY_ORIGINS", refused)])).unwrap_err();

            assert_eq!(error.to_string(), ORIGINS_REFUSED, "{refused}");
        }
    }

    #[test]
    fn each_refusal_of_the_library_is_named_under_its_variable() {
        assert_eq!(
            refused_under(RelyingPartyError::Origin),
            (API_PASSKEY_ORIGINS, PasskeyOriginsValue::EXPECTED)
        );
        assert_eq!(
            refused_under(RelyingPartyError::Id),
            (API_PASSKEY_RP_ID, RelyingPartyIdValue::EXPECTED)
        );
    }

    #[test]
    fn an_apple_app_list_that_breaks_its_rule_is_named() {
        let long_bundle = format!("ABCDE12345.{}", "a".repeat(156));
        for refused in [
            "ABCDE1234.co.barras.app",
            "ABCDE123456.co.barras.app",
            "abcde12345.co.barras.app",
            "ABCDE12345",
            "ABCDE12345.",
            "ABCDE12345.co_barras.app",
            "ABCDE12345.co.barras.app,",
            "ABCDE12345.co.barras.app, ABCDE12345.co.barras.web",
            long_bundle.as_str(),
        ] {
            let error =
                ApiConfig::from_env(environment(&[("API_APPLE_APP_IDS", refused)])).unwrap_err();

            assert_eq!(
                error.to_string(),
                "API_APPLE_APP_IDS is not valid: expected one or more <team id>.<bundle id> \
                 separated by commas, the team id 10 characters of A-Z 0-9 and the bundle id 1 to \
                 155 characters of A-Z a-z 0-9 . -",
                "{refused}"
            );
        }
    }

    #[test]
    fn an_apple_app_list_is_its_ids_in_their_order() {
        let longest = format!("ABCDE12345.{}", "a".repeat(155));
        let placeholder = example("API_APPLE_APP_IDS");
        for (accepted, ids) in [
            (placeholder.as_str(), vec![placeholder.as_str()]),
            ("0000000000.placeholder", vec!["0000000000.placeholder"]),
            (
                "ABCDE12345.co.barras.app,0123456789.Co.Barras-Web",
                vec!["ABCDE12345.co.barras.app", "0123456789.Co.Barras-Web"],
            ),
            (longest.as_str(), vec![longest.as_str()]),
        ] {
            let env = environment(&[("API_APPLE_APP_IDS", accepted)]);

            let config = ApiConfig::from_env(env).unwrap();

            assert_eq!(config.apple_app_ids.get(), ids, "{accepted}");
        }
    }

    #[test]
    fn an_android_app_list_that_breaks_its_rule_is_named() {
        let long_package = format!("co.{}@{FINGERPRINT}", "a".repeat(253));
        let refused_fingerprints = [
            fingerprint_of("00", 31),
            fingerprint_of("00", 33),
            format!("{}:GG", fingerprint_of("00", 31)),
            format!("{}:+A", fingerprint_of("00", 31)),
            format!("{}:0", fingerprint_of("00", 31)),
            format!("{}:", fingerprint_of("00", 32)),
            "00".repeat(32),
        ];
        let refused_apps = refused_fingerprints
            .iter()
            .map(|refused| format!("co.barras.app@{refused}"))
            .chain([
                format!("barras@{FINGERPRINT}"),
                format!("co.1barras@{FINGERPRINT}"),
                format!("co._barras@{FINGERPRINT}"),
                format!("co..barras@{FINGERPRINT}"),
                format!("co.barras-app@{FINGERPRINT}"),
                format!("co.barrás@{FINGERPRINT}"),
                "co.barras.app".to_owned(),
                format!("co.barras.app@{FINGERPRINT},"),
                long_package,
            ]);
        for refused in refused_apps {
            let error =
                ApiConfig::from_env(environment(&[("API_ANDROID_APPS", &refused)])).unwrap_err();

            assert_eq!(
                error.to_string(),
                "API_ANDROID_APPS is not valid: expected one or more <package>@<fingerprint> \
                 separated by commas, the package two or more segments joined by ., each a letter \
                 then letters, digits or _, at most 255 characters, and the fingerprint the \
                 SHA-256 of its signing certificate, 32 pairs of hex digits joined by :",
                "{refused}"
            );
        }
    }

    #[test]
    fn an_android_app_list_is_its_apps_in_their_order() {
        let zeros = fingerprint_of("00", 32);
        let ones = fingerprint_of("Ff", 32);
        let longest = format!("co.{}", "a".repeat(252));
        for (accepted, apps) in [
            (
                example("API_ANDROID_APPS"),
                vec![("co.barras.app", [0; 32])],
            ),
            (
                format!("placeholder.app@{zeros}"),
                vec![("placeholder.app", [0; 32])],
            ),
            (
                format!("co.barras.app@{FINGERPRINT},co.barras.app@{ones},Co.B_2.x9@{zeros}"),
                vec![
                    ("co.barras.app", fingerprint()),
                    ("co.barras.app", [0xff; 32]),
                    ("Co.B_2.x9", [0; 32]),
                ],
            ),
            (
                format!("{longest}@{zeros}"),
                vec![(longest.as_str(), [0; 32])],
            ),
        ] {
            let env = environment(&[("API_ANDROID_APPS", &accepted)]);

            let config = ApiConfig::from_env(env).unwrap();

            assert_eq!(android_apps(&config.android_apps), apps, "{accepted}");
        }
    }

    #[test]
    fn every_value_that_is_not_valid_is_named_and_none_is_repeated() {
        let no_port = database_url("127.0.0.1");
        let env = environment(&[
            ("APP_ENV", "local"),
            ("LOG_LEVEL", PASSWORD),
            ("API_INTERNAL_BIND_ADDR", PASSWORD),
            ("API_DATABASE_READ_URL", &no_port),
            ("API_DATABASE_POOL_SIZE", "0"),
        ]);

        let error = ApiConfig::from_env(env).unwrap_err();

        assert_eq!(
            summary(&error),
            [
                ("LOG_LEVEL", ProblemKind::Invalid),
                ("API_INTERNAL_BIND_ADDR", ProblemKind::Invalid),
                ("API_DATABASE_READ_URL", ProblemKind::Invalid),
                ("API_DATABASE_POOL_SIZE", ProblemKind::Invalid),
            ]
        );
        for shown in [error.to_string(), format!("{error:?}")] {
            assert!(!shown.contains("hunter2"), "{shown}");
        }
    }

    #[test]
    fn a_database_url_the_adapter_refuses_is_named_with_what_is_expected_and_never_shown() {
        // The adapter's rule refuses each one for a reason of its own; the line is the same, and
        // names each shape refused that a URL naming all five parts can still have.
        for refused in [
            database_url("127.0.0.1"),
            format!("postgres://barras@127.0.0.1:5433/barras?password={PASSWORD}"),
            format!("{}?sslmode=disable", database_url("127.0.0.1:5433")),
            format!(
                "{}?sslmode=verify-full&sslrootcert=root.pem",
                database_url("127.0.0.1:5433")
            ),
            database_url("127.0.0.1:5433").replace("postgres://", "mysql://"),
            database_url("[::1]:5433"),
            database_url("127.0.0.1,10.0.0.1:5433"),
            format!("not a URL {PASSWORD}"),
        ] {
            let error =
                ApiConfig::from_env(environment(&[("API_DATABASE_URL", &refused)])).unwrap_err();

            assert_eq!(
                error.to_string(),
                "API_DATABASE_URL is not valid: expected a postgres:// URL that names its user, \
                 password, host, port and database, without an IPv6 address in brackets or \
                 several hosts, and without a query string but sslmode=verify-full and \
                 sslrootcert=<absolute path> together, and with PGHOSTADDR unset",
                "{refused}"
            );
            assert!(!format!("{error:?}").contains("hunter2"), "{refused}");
        }
    }

    #[test]
    fn a_valkey_url_the_adapter_refuses_is_named_with_what_is_expected_and_never_shown() {
        // The adapter's rule refuses each one for a reason of its own; the line is the same.
        for refused in [
            format!(
                "{}#insecure",
                valkey_url("127.0.0.1:6380").replace("redis://", "rediss://")
            ),
            format!(
                "{}#",
                valkey_url("127.0.0.1:6380").replace("redis://", "rediss://")
            ),
            format!("rediss://127.0.0.1:6380#{PASSWORD}"),
            valkey_url("127.0.0.1"),
            format!("{}?protocol=resp2", valkey_url("127.0.0.1:6380")),
            format!("{}/?", valkey_url("127.0.0.1:6380")),
            format!("redis://127.0.0.1:6380?password={PASSWORD}"),
            valkey_url("127.0.0.1:6380").replace("redis://", "valkey://"),
            valkey_url("127.0.0.1:6380").replace("redis://", "valkeys://"),
            format!("not a URL {PASSWORD}"),
        ] {
            let error =
                ApiConfig::from_env(environment(&[("API_VALKEY_URL", &refused)])).unwrap_err();

            assert_eq!(
                error.to_string(),
                "API_VALKEY_URL is not valid: expected a redis:// or rediss:// URL that names its \
                 host and port, without a query string or a fragment",
                "{refused}"
            );
            assert!(!format!("{error:?}").contains("hunter2"), "{refused}");
        }
    }

    #[test]
    fn a_count_of_proxies_from_0_to_8_is_read() {
        for hops in 0..=8u8 {
            let config =
                ApiConfig::from_env(environment(&[("API_PROXY_HOPS", &hops.to_string())])).unwrap();

            assert_eq!(config.proxy_hops.get(), ProxyHops::new(hops).unwrap());
        }
    }

    #[test]
    fn a_count_of_proxies_that_is_not_a_whole_number_from_0_to_8_is_named_and_never_shown() {
        for refused in [
            "9", "10", "256", "-1", "+1", " 1", "1 ", "1.0", "1e0", "0x1", "one", PASSWORD,
        ] {
            let error =
                ApiConfig::from_env(environment(&[("API_PROXY_HOPS", refused)])).unwrap_err();

            assert_eq!(
                error.to_string(),
                "API_PROXY_HOPS is not valid: expected a whole number from 0 to 8",
                "{refused}"
            );
            assert!(!format!("{error:?}").contains("hunter2"), "{refused}");
        }
    }

    #[test]
    fn a_count_of_proxies_left_out_or_empty_is_missing() {
        let empty = environment(&[("API_PROXY_HOPS", "")]);
        let left_out = Environment::from_pairs(
            pairs(&[])
                .into_iter()
                .filter(|&(name, _)| name != "API_PROXY_HOPS"),
        );

        for env in [empty, left_out] {
            let error = ApiConfig::from_env(env).unwrap_err();

            assert_eq!(
                error.to_string(),
                "API_PROXY_HOPS is missing: expected a whole number from 0 to 8"
            );
        }
    }

    #[test]
    fn a_valkey_url_is_any_url_the_adapter_accepts() {
        for accepted in [
            "redis://127.0.0.1:6380".to_owned(),
            valkey_url("valkey.example:6379"),
            format!("{}/2", valkey_url("valkey.example:6379")),
            "redis://[::1]:6380".to_owned(),
            "rediss://valkey.example:6380".to_owned(),
            valkey_url("valkey.example:6380").replace("redis://", "rediss://"),
        ] {
            assert!(
                ValkeyUrlValue::from_env_value(&accepted).is_some(),
                "{accepted}"
            );
        }
    }

    #[test]
    fn an_empty_valkey_url_is_missing() {
        let error = ApiConfig::from_env(environment(&[("API_VALKEY_URL", "")])).unwrap_err();

        assert_eq!(summary(&error), [("API_VALKEY_URL", ProblemKind::Missing)]);
    }

    #[test]
    fn a_database_url_is_any_url_the_adapter_accepts() {
        for accepted in [
            database_url("127.0.0.1:5433"),
            database_url("localhost:5432").replace("postgres://", "postgresql://"),
            database_url("db.example.com:5432"),
            database_url("%2Fvar%2Frun%2Fpostgresql:5432"),
            format!(
                "{}?sslmode=verify-full&sslrootcert=/etc/barras/root.pem",
                database_url("db.example.com:5432")
            ),
        ] {
            assert!(
                DatabaseUrlValue::from_env_value(&accepted).is_some(),
                "{accepted}"
            );
        }
    }

    #[test]
    fn migrate_reads_the_database_url_alone() {
        // Every other variable of the configuration is set, and none is valid.
        let url = database_url("127.0.0.1:5433");
        let mut pairs: Vec<(&str, &str)> = ApiConfig::VARIABLES
            .iter()
            .map(|&name| (name, "not-valid"))
            .collect();
        pairs.push(("API_DATABASE_URL", &url));

        let config = MigrateConfig::from_env(Environment::from_pairs(pairs));

        assert!(config.is_ok(), "{:?}", config.err());
        assert_eq!(MigrateConfig::VARIABLES, ["API_DATABASE_URL"]);
    }

    #[test]
    fn migrate_names_its_variable_when_it_is_missing_or_not_valid() {
        let missing = Environment::from_pairs(std::iter::empty::<(&str, &str)>());
        let not_valid = Environment::from_pairs([("API_DATABASE_URL", database_url("127.0.0.1"))]);

        let missing = MigrateConfig::from_env(missing).unwrap_err();
        let not_valid = MigrateConfig::from_env(not_valid).unwrap_err();

        assert_eq!(
            summary(&missing),
            [("API_DATABASE_URL", ProblemKind::Missing)]
        );
        assert_eq!(
            summary(&not_valid),
            [("API_DATABASE_URL", ProblemKind::Invalid)]
        );
        assert!(!format!("{not_valid} {not_valid:?}").contains("hunter2"));
    }

    #[test]
    fn seed_and_reset_read_where_the_binary_runs_and_the_database_url_alone() {
        let url = database_url("127.0.0.1:5433");
        let mut pairs: Vec<(&str, &str)> = ApiConfig::VARIABLES
            .iter()
            .map(|&name| (name, "not-valid"))
            .collect();
        pairs.extend([("APP_ENV", "staging"), ("API_DATABASE_URL", &url)]);

        let config = LocalDatabaseConfig::from_env(Environment::from_pairs(pairs)).unwrap();

        assert_eq!(config.env, AppEnv::Staging);
        assert_eq!(
            LocalDatabaseConfig::VARIABLES,
            ["APP_ENV", "API_DATABASE_URL"]
        );
        assert_eq!(
            format!("{config:?}"),
            "LocalDatabaseConfig { env: Staging, database_url: [redacted] }"
        );
    }

    #[test]
    fn seed_and_reset_name_both_their_variables_at_once() {
        let env = Environment::from_pairs(std::iter::empty::<(&str, &str)>());

        let error = LocalDatabaseConfig::from_env(env).unwrap_err();

        assert_eq!(
            summary(&error),
            [
                ("APP_ENV", ProblemKind::Missing),
                ("API_DATABASE_URL", ProblemKind::Missing),
            ]
        );
    }

    #[test]
    fn retained_consents_reads_where_the_binary_runs_the_database_url_and_the_retention_key_alone()
    {
        let url = database_url("127.0.0.1:5433");
        let key = TestKeys::generate().retention_key;
        let mut pairs: Vec<(&str, &str)> = ApiConfig::VARIABLES
            .iter()
            .map(|&name| (name, "not-valid"))
            .collect();
        pairs.extend([
            ("APP_ENV", "production"),
            ("API_DATABASE_URL", &url),
            ("API_RETENTION_KEY", &key),
        ]);

        let config = RetainedConsentsConfig::from_env(Environment::from_pairs(pairs)).unwrap();

        assert_eq!(
            RetainedConsentsConfig::VARIABLES,
            ["APP_ENV", "API_DATABASE_URL", "API_RETENTION_KEY"]
        );
        assert_eq!(
            format!("{config:?}"),
            "RetainedConsentsConfig { database_url: [redacted], retention_key: [redacted] }"
        );
    }

    #[test]
    fn retained_consents_names_its_three_variables_at_once() {
        let missing = Environment::from_pairs(std::iter::empty::<(&str, &str)>());
        let not_valid = Environment::from_pairs([
            ("APP_ENV", "dev"),
            ("API_DATABASE_URL", "postgres://barras@127.0.0.1/barras"),
            ("API_RETENTION_KEY", PASSWORD),
        ]);

        let missing = RetainedConsentsConfig::from_env(missing).unwrap_err();
        let not_valid = RetainedConsentsConfig::from_env(not_valid).unwrap_err();

        assert_eq!(
            summary(&missing),
            [
                ("APP_ENV", ProblemKind::Missing),
                ("API_DATABASE_URL", ProblemKind::Missing),
                ("API_RETENTION_KEY", ProblemKind::Missing),
            ]
        );
        assert_eq!(
            summary(&not_valid),
            [
                ("APP_ENV", ProblemKind::Invalid),
                ("API_DATABASE_URL", ProblemKind::Invalid),
                ("API_RETENTION_KEY", ProblemKind::Invalid),
            ]
        );
        assert!(!format!("{not_valid} {not_valid:?}").contains(PASSWORD));
    }

    #[test]
    fn retained_consents_takes_the_example_retention_key_in_local_alone() {
        let url = database_url("127.0.0.1:5433");
        let example_key = example("API_RETENTION_KEY");
        let config = |app_env| {
            RetainedConsentsConfig::from_env(Environment::from_pairs([
                ("APP_ENV", app_env),
                ("API_DATABASE_URL", url.as_str()),
                ("API_RETENTION_KEY", example_key.as_str()),
            ]))
        };

        assert!(config("local").is_ok());
        for app_env in ["staging", "production"] {
            let error = config(app_env).unwrap_err();

            assert_eq!(
                error.to_string(),
                format!("API_RETENTION_KEY is not valid: expected {NOT_THE_EXAMPLE}"),
                "{app_env}"
            );
        }
    }

    #[test]
    fn every_variable_a_command_reads_is_one_the_server_reads() {
        // So `.env.example`, which holds every variable the server reads, holds them too.
        for name in MigrateConfig::VARIABLES
            .iter()
            .chain(LocalDatabaseConfig::VARIABLES)
            .chain(RetainedConsentsConfig::VARIABLES)
        {
            assert!(ApiConfig::VARIABLES.contains(name), "{name}");
        }
    }

    #[test]
    fn a_pool_size_is_a_whole_number_from_one() {
        for (size, read) in [("1", Some(1)), ("10", Some(10)), ("0", None), ("-1", None)] {
            let config = ApiConfig::from_env(environment(&[("API_DATABASE_POOL_SIZE", size)]));

            let size_read = config.ok().map(|config| config.database_pool_size.get());

            assert_eq!(size_read, read, "{size}");
        }
    }
}
