//! The configuration of `barras-api`, read from the environment once, at start (spec §8.1):
//! the whole of it to serve, and to run a database command only the variables that command
//! uses (BAR-4 spec §4.2).

use std::net::SocketAddr;
use std::num::NonZeroU32;

use barras_adapter_http::ProxyHops;
use barras_adapter_postgres::DatabaseUrl;
use barras_adapter_redis::ValkeyUrl;
use barras_bootstrap::{AppEnv, ConfigError, Environment, FromEnvValue, LogLevel, Secret};

const APP_ENV: &str = "APP_ENV";
const LOG_LEVEL: &str = "LOG_LEVEL";
const API_BIND_ADDR: &str = "API_BIND_ADDR";
const API_INTERNAL_BIND_ADDR: &str = "API_INTERNAL_BIND_ADDR";
const API_DATABASE_URL: &str = "API_DATABASE_URL";
const API_DATABASE_READ_URL: &str = "API_DATABASE_READ_URL";
const API_DATABASE_POOL_SIZE: &str = "API_DATABASE_POOL_SIZE";
const API_VALKEY_URL: &str = "API_VALKEY_URL";
const API_PROXY_HOPS: &str = "API_PROXY_HOPS";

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
    ];

    /// The configuration `env` holds, or every variable that is missing or not valid, at once.
    pub fn from_env(mut env: Environment) -> Result<Self, ConfigError> {
        let app_env = env.required(APP_ENV);
        let log_level = env.required(LOG_LEVEL);
        let bind_addr = env.required(API_BIND_ADDR);
        let internal_bind_addr = env.required(API_INTERNAL_BIND_ADDR);
        let database_url = env.required(API_DATABASE_URL);
        let database_read_url = env.required(API_DATABASE_READ_URL);
        let database_pool_size = env.required(API_DATABASE_POOL_SIZE);
        let valkey_url = env.required(API_VALKEY_URL);
        let proxy_hops = env.required(API_PROXY_HOPS);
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
            })
        })();
        env.finish(config)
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

    fn valkey_url(host: &str) -> String {
        format!("redis://barras:{PASSWORD}@{host}")
    }

    /// A whole configuration, every value valid, with `changed` over it.
    fn environment(changed: &[(&'static str, &str)]) -> Environment {
        Environment::from_pairs(pairs(changed))
    }

    /// The variables of a whole configuration, every value valid, with `changed` after them.
    fn pairs(changed: &[(&'static str, &str)]) -> Vec<(&'static str, String)> {
        let primary = database_url("127.0.0.1:5433");
        let replica = database_url("replica.example:5432");
        let valkey = valkey_url("valkey.example:6379");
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
        ];
        valid
            .iter()
            .chain(changed)
            .map(|&(name, value)| (name, value.to_owned()))
            .collect()
    }

    #[test]
    fn the_nine_variables_are_read_into_their_types() {
        let config = ApiConfig::from_env(environment(&[])).unwrap();

        assert_eq!(config.env, AppEnv::Staging);
        assert_eq!(config.log_level, LogLevel::Warn);
        assert_eq!(config.bind_addr, address("127.0.0.1:8080"));
        assert_eq!(config.internal_bind_addr, address("[::1]:9080"));
        assert_eq!(config.database_pool_size.get(), 12);
        assert_eq!(config.proxy_hops.get(), ProxyHops::new(1).unwrap());
    }

    #[test]
    fn the_configuration_shows_no_url() {
        let config = ApiConfig::from_env(environment(&[])).unwrap();

        let shown = format!("{config:?}");

        assert!(shown.contains("database_url: [redacted]"), "{shown}");
        assert!(shown.contains("database_read_url: [redacted]"), "{shown}");
        assert!(shown.contains("valkey_url: [redacted]"), "{shown}");
        assert!(!shown.contains(PASSWORD), "{shown}");
        assert!(!shown.contains("127.0.0.1:5433"), "{shown}");
        assert!(!shown.contains("valkey.example"), "{shown}");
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
            ]
        );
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
