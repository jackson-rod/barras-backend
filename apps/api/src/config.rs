//! The configuration of `barras-api`, read from the environment once, at start (spec §8.1):
//! the whole of it to serve, and to run a database command only the variables that command
//! uses (BAR-4 spec §4.2).

use std::net::SocketAddr;
use std::num::NonZeroU32;

use barras_adapter_crypto::{AccessTokenKeys, HmacKey};
use barras_adapter_http::ProxyHops;
use barras_adapter_postgres::DatabaseUrl;
use barras_adapter_providers::{KeySetUrl, SmtpUrl};
use barras_adapter_redis::ValkeyUrl;
use barras_bootstrap::{AppEnv, ConfigError, Environment, FromEnvValue, LogLevel, Secret};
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
const API_SMTP_URL: &str = "API_SMTP_URL";
const API_EMAIL_FROM: &str = "API_EMAIL_FROM";
const API_APPLE_AUDIENCES: &str = "API_APPLE_AUDIENCES";
const API_GOOGLE_AUDIENCES: &str = "API_GOOGLE_AUDIENCES";
const API_APPLE_KEYS_URL: &str = "API_APPLE_KEYS_URL";
const API_GOOGLE_KEYS_URL: &str = "API_GOOGLE_KEYS_URL";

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

/// What a key refused for being `.env.example`'s is expected to be.
const NOT_THE_EXAMPLE: &str =
    "a key of its own, since .env.example's is public and serves APP_ENV=local alone";

/// Every setting of the binary. Each one is required: a default in code would be a second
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
    /// The mail server the email codes go through: a deployed one asks for a password.
    pub smtp_url: Secret<SmtpUrlValue>,
    /// The address the email codes are sent from.
    pub email_from: EmailFromValue,
    /// The app's identifiers that Apple's ID tokens name as their audience (BAR-14 spec §5).
    pub apple_audiences: AudiencesValue,
    /// The client ids that Google's ID tokens name as their audience.
    pub google_audiences: AudiencesValue,
    /// Where Apple publishes the keys that sign its ID tokens (BAR-16 plan R3).
    pub apple_keys_url: KeySetUrlValue,
    /// Where Google publishes the keys that sign its ID tokens.
    pub google_keys_url: KeySetUrlValue,
}

impl ApiConfig {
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
        API_SMTP_URL,
        API_EMAIL_FROM,
        API_APPLE_AUDIENCES,
        API_GOOGLE_AUDIENCES,
        API_APPLE_KEYS_URL,
        API_GOOGLE_KEYS_URL,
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
        let smtp_url = env.required(API_SMTP_URL);
        let email_from = env.required(API_EMAIL_FROM);
        let apple_audiences = env.required(API_APPLE_AUDIENCES);
        let google_audiences = env.required(API_GOOGLE_AUDIENCES);
        let apple_keys_url = env.required(API_APPLE_KEYS_URL);
        let google_keys_url = env.required(API_GOOGLE_KEYS_URL);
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
                smtp_url: smtp_url?,
                email_from: email_from?,
                apple_audiences: apple_audiences?,
                google_audiences: google_audiences?,
                apple_keys_url: apple_keys_url?,
                google_keys_url: google_keys_url?,
            })
        })();
        env.finish(config)
    }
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
                                    and sslrootcert=<absolute path> together";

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

/// Where a provider publishes the keys of its ID tokens, read from a variable as the providers
/// adapter's rule accepts it (ADR-0035). It is no secret, and shows its host alone all the same.
#[derive(Debug)]
pub struct KeySetUrlValue(KeySetUrl);

impl KeySetUrlValue {
    /// The URL, for the adapter.
    pub fn get(&self) -> &KeySetUrl {
        &self.0
    }
}

impl FromEnvValue for KeySetUrlValue {
    const EXPECTED: &'static str = "an https:// URL, or an http:// one on a loopback host";

    fn from_env_value(raw: &str) -> Option<Self> {
        KeySetUrl::parse(raw).ok().map(Self)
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
            ("API_SMTP_URL", smtp.as_str()),
            ("API_EMAIL_FROM", "No-Reply@Barras.example"),
            ("API_APPLE_AUDIENCES", "co.barras.app,co.barras.web"),
            ("API_GOOGLE_AUDIENCES", "123-ios.apps.googleusercontent.com"),
            ("API_APPLE_KEYS_URL", "https://appleid.apple.com/auth/keys"),
            (
                "API_GOOGLE_KEYS_URL",
                "https://www.googleapis.com/oauth2/v3/certs",
            ),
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
        assert!(shown.contains("smtp_url: [redacted]"), "{shown}");
        assert!(!shown.contains(PASSWORD), "{shown}");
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
                "API_SMTP_URL",
                "API_EMAIL_FROM",
                "API_APPLE_AUDIENCES",
                "API_GOOGLE_AUDIENCES",
                "API_APPLE_KEYS_URL",
                "API_GOOGLE_KEYS_URL",
            ]
        );
    }

    #[test]
    fn the_fingerprints_compiled_in_are_those_of_the_env_example_keys() {
        let keys = AccessTokenKeys::parse(&example("API_ACCESS_TOKEN_KEYS")).unwrap();
        let hmac_key = HmacKey::parse(&example("API_HMAC_KEY")).unwrap();

        assert_eq!(
            keys.fingerprints().collect::<Vec<_>>(),
            [EXAMPLE_ACCESS_TOKEN_KEY]
        );
        assert_eq!(hmac_key.fingerprint(), EXAMPLE_HMAC_KEY);
    }

    #[test]
    fn outside_local_the_env_example_keys_are_refused_each_by_its_name() {
        for app_env in ["staging", "production"] {
            let env = environment(&[
                ("APP_ENV", app_env),
                ("API_ACCESS_TOKEN_KEYS", &example("API_ACCESS_TOKEN_KEYS")),
                ("API_HMAC_KEY", &example("API_HMAC_KEY")),
            ]);

            let error = ApiConfig::from_env(env).unwrap_err();

            assert_eq!(
                error.to_string(),
                "API_ACCESS_TOKEN_KEYS is not valid: expected a key of its own, since \
                 .env.example's is public and serves APP_ENV=local alone\n\
                 API_HMAC_KEY is not valid: expected a key of its own, since .env.example's is \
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
        ]);

        assert!(ApiConfig::from_env(env).is_ok());
    }

    #[test]
    fn where_the_binary_runs_unknown_no_key_is_refused_for_being_the_example() {
        let env = environment(&[
            ("APP_ENV", "test"),
            ("API_ACCESS_TOKEN_KEYS", &example("API_ACCESS_TOKEN_KEYS")),
            ("API_HMAC_KEY", &example("API_HMAC_KEY")),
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
    fn an_hmac_key_that_is_not_32_bytes_in_standard_base64_is_named_and_never_shown() {
        for refused in [
            "c2hvcnQ=",
            "pA9Wc8hJ5B5uQu3o4rPjPcbGZ-CMkYqWNSKnVtwTffw=",
            PASSWORD,
        ] {
            let error = ApiConfig::from_env(environment(&[("API_HMAC_KEY", refused)])).unwrap_err();

            assert_eq!(
                error.to_string(),
                "API_HMAC_KEY is not valid: expected 32 bytes in standard base64",
                "{refused}"
            );
            assert!(!format!("{error:?}").contains("hunter2"), "{refused}");
        }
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
                KeySetUrlValue::from_env_value(accepted).is_some(),
                "{accepted}"
            );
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
                 sslrootcert=<absolute path> together",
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
    fn every_variable_a_command_reads_is_one_the_server_reads() {
        // So `.env.example`, which holds every variable the server reads, holds them too.
        for name in MigrateConfig::VARIABLES
            .iter()
            .chain(LocalDatabaseConfig::VARIABLES)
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
