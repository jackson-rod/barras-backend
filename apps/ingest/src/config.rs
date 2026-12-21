//! The configuration of `barras-ingest`, read from the environment once, at start (spec §8.1).

use std::net::SocketAddr;
use std::num::NonZeroU32;

use barras_adapter_postgres::DatabaseUrl;
use barras_adapter_providers::{SmtpUrl, SourceUrl};
use barras_bootstrap::{AppEnv, ConfigError, Environment, FromEnvValue, LogLevel, Secret};
use barras_identity::domain::email_address::EmailAddress;

pub(crate) const APP_ENV: &str = "APP_ENV";
const LOG_LEVEL: &str = "LOG_LEVEL";
const INGEST_INTERNAL_BIND_ADDR: &str = "INGEST_INTERNAL_BIND_ADDR";
pub(crate) const INGEST_DATABASE_URL: &str = "INGEST_DATABASE_URL";
const INGEST_DATABASE_POOL_SIZE: &str = "INGEST_DATABASE_POOL_SIZE";
const INGEST_TRM_URL: &str = "INGEST_TRM_URL";
const INGEST_FX_PAIRS_URL: &str = "INGEST_FX_PAIRS_URL";
const INGEST_SMTP_URL: &str = "INGEST_SMTP_URL";
const INGEST_EMAIL_FROM: &str = "INGEST_EMAIL_FROM";

/// Every setting of the binary. Each one is required: a default in code would be a second
/// place where the configuration lives. Its `Debug` shows no URL, since it holds a password.
#[derive(Debug)]
pub struct IngestConfig {
    /// Decides the format of the logs.
    pub env: AppEnv,
    pub log_level: LogLevel,
    /// The detail of the health probes, and the metrics.
    pub internal_bind_addr: SocketAddr,
    /// The database the jobs keep their locks and their runs in (BAR-6 spec §4.5).
    pub database_url: Secret<DatabaseUrlValue>,
    /// The most connections its pool opens, for the runs' records and the readiness probe: the
    /// lock of a job that runs keeps a connection of its own, out of the pool.
    pub database_pool_size: NonZeroU32,
    /// The dataset of the TRM on datos.gov.co, which `fx_trm` reads (BAR-21 plan R8).
    pub trm_url: SourceUrlValue,
    /// The latest rates of the dollar on open.er-api.com, which `fx_pairs` reads.
    pub fx_pairs_url: SourceUrlValue,
    /// The mail server of the deletion's emails, which `purge_accounts` sends (BAR-112 plan S13).
    pub smtp_url: Secret<SmtpUrlValue>,
    /// The address those emails are sent from.
    pub email_from: EmailFromValue,
}

impl IngestConfig {
    /// Every variable the configuration reads, in the order it reads them.
    pub const VARIABLES: &[&str] = &[
        APP_ENV,
        LOG_LEVEL,
        INGEST_INTERNAL_BIND_ADDR,
        INGEST_DATABASE_URL,
        INGEST_DATABASE_POOL_SIZE,
        INGEST_TRM_URL,
        INGEST_FX_PAIRS_URL,
        INGEST_SMTP_URL,
        INGEST_EMAIL_FROM,
    ];

    /// The configuration `env` holds, or every variable that is missing or not valid, at once.
    pub fn from_env(mut env: Environment) -> Result<Self, ConfigError> {
        let app_env = env.required(APP_ENV);
        let log_level = env.required(LOG_LEVEL);
        let internal_bind_addr = env.required(INGEST_INTERNAL_BIND_ADDR);
        let database_url = env.required(INGEST_DATABASE_URL);
        let database_pool_size = env.required(INGEST_DATABASE_POOL_SIZE);
        let trm_url = env.required(INGEST_TRM_URL);
        let fx_pairs_url = env.required(INGEST_FX_PAIRS_URL);
        let smtp_url = env.required(INGEST_SMTP_URL);
        let email_from = env.required(INGEST_EMAIL_FROM);
        let config = (|| {
            Some(Self {
                env: app_env?,
                log_level: log_level?,
                internal_bind_addr: internal_bind_addr?,
                database_url: database_url?,
                database_pool_size: database_pool_size?,
                trm_url: trm_url?,
                fx_pairs_url: fx_pairs_url?,
                smtp_url: smtp_url?,
                email_from: email_from?,
            })
        })();
        env.finish(config)
    }
}

/// A database URL read from a variable, as the postgres adapter's rule accepts it, under the
/// same rule as `barras-api`'s: it names its user, password, host, port and database, so that no
/// part of it comes from anywhere else. The rule is the adapter's and the trait the start-up
/// crate's, so a type of the binary joins the two; no app depends on another, so each has its
/// own.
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

/// The URL a provider's source is read from, read from a variable as the providers adapter's rule
/// accepts it (ADR-0035), under the same rule as `barras-api`'s: no app depends on another, so each
/// has its own. It is no secret, and shows its host alone all the same.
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

/// The mail server's URL, read from a variable as the providers adapter's rule accepts it
/// (ADR-0040), under the same rule as `barras-api`'s: no app depends on another, so each has its
/// own. It keeps the adapter's URL, never the text it was read from, and has no `Debug`: both may
/// hold the password.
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

/// The address the deletion's emails are sent from, read as identity reads any address.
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

#[cfg(test)]
mod tests {
    use barras_bootstrap::ProblemKind;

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

    /// A whole configuration, every value valid, with `changed` over it.
    fn environment(changed: &[(&'static str, &str)]) -> Environment {
        let database = database_url("db.example:5432");
        let smtp_url = format!("smtps://barras:{PASSWORD}@smtp.example");
        let valid = [
            ("APP_ENV", "production"),
            ("LOG_LEVEL", "debug"),
            ("INGEST_INTERNAL_BIND_ADDR", "[::1]:9081"),
            ("INGEST_DATABASE_URL", database.as_str()),
            ("INGEST_DATABASE_POOL_SIZE", "6"),
            (
                "INGEST_TRM_URL",
                "https://www.datos.gov.co/resource/32sa-8pi3.json",
            ),
            (
                "INGEST_FX_PAIRS_URL",
                "https://open.er-api.com/v6/latest/USD",
            ),
            ("INGEST_SMTP_URL", smtp_url.as_str()),
            ("INGEST_EMAIL_FROM", "No-Reply@Barras.example"),
        ];
        let pairs: Vec<(&str, String)> = valid
            .iter()
            .chain(changed)
            .map(|&(name, value)| (name, value.to_owned()))
            .collect();
        Environment::from_pairs(pairs)
    }

    #[test]
    fn the_nine_variables_are_read_into_their_types() {
        let config = IngestConfig::from_env(environment(&[])).unwrap();

        assert_eq!(config.env, AppEnv::Production);
        assert_eq!(config.log_level, LogLevel::Debug);
        assert_eq!(config.internal_bind_addr, address("[::1]:9081"));
        assert_eq!(config.database_pool_size.get(), 6);
        assert_eq!(
            config.trm_url.get().url().as_str(),
            "https://www.datos.gov.co/resource/32sa-8pi3.json"
        );
        assert_eq!(
            config.fx_pairs_url.get().url().as_str(),
            "https://open.er-api.com/v6/latest/USD"
        );
        // Read as the rule of an address reads one, in lower case, as `barras-api` reads its own.
        assert_eq!(config.email_from.get().as_str(), "no-reply@barras.example");
    }

    #[test]
    fn the_configuration_shows_no_url() {
        let config = IngestConfig::from_env(environment(&[])).unwrap();

        let shown = format!("{config:?}");

        assert!(shown.contains("database_url: [redacted]"), "{shown}");
        assert!(shown.contains("smtp_url: [redacted]"), "{shown}");
        assert!(!shown.contains(PASSWORD), "{shown}");
        assert!(!shown.contains("db.example"), "{shown}");
        assert!(!shown.contains("smtp.example"), "{shown}");
    }

    #[test]
    fn an_empty_environment_names_every_variable_in_the_order_read() {
        let env = Environment::from_pairs(std::iter::empty::<(&str, &str)>());

        let error = IngestConfig::from_env(env).unwrap_err();

        let every_variable: Vec<_> = IngestConfig::VARIABLES
            .iter()
            .map(|&name| (name, ProblemKind::Missing))
            .collect();
        assert_eq!(summary(&error), every_variable);
        assert_eq!(
            IngestConfig::VARIABLES,
            [
                "APP_ENV",
                "LOG_LEVEL",
                "INGEST_INTERNAL_BIND_ADDR",
                "INGEST_DATABASE_URL",
                "INGEST_DATABASE_POOL_SIZE",
                "INGEST_TRM_URL",
                "INGEST_FX_PAIRS_URL",
                "INGEST_SMTP_URL",
                "INGEST_EMAIL_FROM",
            ]
        );
    }

    #[test]
    fn the_variables_of_barras_api_are_neither_needed_nor_read() {
        let env = environment(&[
            // Each one not valid: a binary that read one by mistake would refuse to start.
            ("API_INTERNAL_BIND_ADDR", PASSWORD),
            ("API_DATABASE_URL", PASSWORD),
            ("API_DATABASE_POOL_SIZE", "0"),
            ("API_SMTP_URL", PASSWORD),
            ("API_EMAIL_FROM", PASSWORD),
        ]);

        let config = IngestConfig::from_env(env).unwrap();

        assert_eq!(config.internal_bind_addr, address("[::1]:9081"));
        assert_eq!(config.database_pool_size.get(), 6);
    }

    #[test]
    fn every_value_that_is_not_valid_is_named_and_none_is_repeated() {
        let no_port = database_url("db.example");
        let env = environment(&[
            ("APP_ENV", PASSWORD),
            ("INGEST_INTERNAL_BIND_ADDR", PASSWORD),
            ("INGEST_DATABASE_URL", &no_port),
            ("INGEST_DATABASE_POOL_SIZE", "0"),
        ]);

        let error = IngestConfig::from_env(env).unwrap_err();

        assert_eq!(
            summary(&error),
            [
                ("APP_ENV", ProblemKind::Invalid),
                ("INGEST_INTERNAL_BIND_ADDR", ProblemKind::Invalid),
                ("INGEST_DATABASE_URL", ProblemKind::Invalid),
                ("INGEST_DATABASE_POOL_SIZE", ProblemKind::Invalid),
            ]
        );
        for shown in [error.to_string(), format!("{error:?}")] {
            assert!(!shown.contains("hunter2"), "{shown}");
        }
    }

    #[test]
    fn a_database_url_the_adapter_refuses_is_named_with_what_is_expected_and_never_shown() {
        // The adapter's rule refuses each one for a reason of its own; the line is the same.
        for refused in [
            database_url("db.example"),
            format!("postgres://barras@db.example:5432/barras?password={PASSWORD}"),
            database_url("db.example:5432").replace("postgres://", "mysql://"),
            format!("{}?sslmode=require", database_url("db.example:5432")),
            format!("not a URL {PASSWORD}"),
        ] {
            let error = IngestConfig::from_env(environment(&[("INGEST_DATABASE_URL", &refused)]))
                .unwrap_err();

            assert_eq!(
                error.to_string(),
                "INGEST_DATABASE_URL is not valid: expected a postgres:// URL that names its \
                 user, password, host, port and database, without an IPv6 address in brackets \
                 or several hosts, and without a query string but sslmode=verify-full and \
                 sslrootcert=<absolute path> together, and with PGHOSTADDR unset",
                "{refused}"
            );
            assert!(!format!("{error:?}").contains("hunter2"), "{refused}");
        }
    }

    #[test]
    fn a_database_url_is_any_url_the_adapter_accepts() {
        for accepted in [
            database_url("127.0.0.1:5433"),
            database_url("localhost:5432").replace("postgres://", "postgresql://"),
            database_url("%2Fvar%2Frun%2Fpostgresql:5432"),
            format!(
                "{}?sslmode=verify-full&sslrootcert=/etc/barras/root.pem",
                database_url("db.example:5432")
            ),
        ] {
            assert!(
                DatabaseUrlValue::from_env_value(&accepted).is_some(),
                "{accepted}"
            );
        }
    }

    #[test]
    fn a_pool_size_is_a_whole_number_from_one() {
        for (size, read) in [("1", Some(1)), ("10", Some(10)), ("0", None), ("-1", None)] {
            let config =
                IngestConfig::from_env(environment(&[("INGEST_DATABASE_POOL_SIZE", size)]));

            let size_read = config.ok().map(|config| config.database_pool_size.get());

            assert_eq!(size_read, read, "{size}");
        }
    }

    #[test]
    fn a_source_url_that_breaks_the_providers_rule_is_named() {
        for name in ["INGEST_TRM_URL", "INGEST_FX_PAIRS_URL"] {
            for refused in [
                "http://open.er-api.com/v6/latest/USD",
                "ftp://127.0.0.1/v6/latest/USD",
                "open.er-api.com/v6/latest/USD",
            ] {
                let error = IngestConfig::from_env(environment(&[(name, refused)])).unwrap_err();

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
    fn an_smtp_url_the_adapter_refuses_is_named_with_what_is_expected_and_never_shown() {
        for refused in [
            format!("https://barras:{PASSWORD}@smtp.example"),
            format!("smtps://barras:{PASSWORD}@smtp.example/inbox"),
            format!("smtps://barras:{PASSWORD}@smtp.example?tls=off"),
            format!("smtps://barras@smtp.example?{PASSWORD}"),
            format!("not a URL {PASSWORD}"),
        ] {
            let error =
                IngestConfig::from_env(environment(&[("INGEST_SMTP_URL", &refused)])).unwrap_err();

            assert_eq!(
                error.to_string(),
                "INGEST_SMTP_URL is not valid: expected an smtp:// or smtps:// URL that names its \
                 host, with both a user and a password or neither, and without a path, a query \
                 string or a fragment",
                "{refused}"
            );
            assert!(!format!("{error:?}").contains("hunter2"), "{refused}");
        }
    }

    #[test]
    fn a_sender_that_is_not_an_address_is_named() {
        for refused in ["no-reply", "no reply@barras.example", "a@barras"] {
            let error =
                IngestConfig::from_env(environment(&[("INGEST_EMAIL_FROM", refused)])).unwrap_err();

            assert_eq!(
                error.to_string(),
                "INGEST_EMAIL_FROM is not valid: expected an email address of visible ASCII \
                 characters, with one @ and a dot in its domain",
                "{refused}"
            );
        }
    }

    #[test]
    fn a_source_url_on_a_loopback_host_may_be_http() {
        for accepted in [
            "http://127.0.0.1:9/v6/latest/USD",
            "http://localhost:9/v6/latest/USD",
        ] {
            assert!(
                SourceUrlValue::from_env_value(accepted).is_some(),
                "{accepted}"
            );
        }
    }
}
