//! The configuration of `barras-ingest`, read from the environment once, at start (spec §8.1).

use std::net::SocketAddr;
use std::num::NonZeroU32;

use barras_adapter_postgres::DatabaseUrl;
use barras_adapter_providers::{RevenueCatProject, SmtpUrl, SourceUrl, StreamUrl};
use barras_adapter_redis::ValkeyUrl;
use barras_billing::domain::reading::TestPurchases;
use barras_bootstrap::{
    AppEnv, ConfigError, Environment, FromEnvValue, LogLevel, Secret, ServiceSecret,
};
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
const INGEST_VALKEY_URL: &str = "INGEST_VALKEY_URL";
const INGEST_SOURCES: &str = "INGEST_SOURCES";
const INGEST_BITSTAMP_STREAM_URL: &str = "INGEST_BITSTAMP_STREAM_URL";
const INGEST_BITSTAMP_REST_URL: &str = "INGEST_BITSTAMP_REST_URL";
const INGEST_EL_ESPECTADOR_URL: &str = "INGEST_EL_ESPECTADOR_URL";
const INGEST_OECD_URL: &str = "INGEST_OECD_URL";
const INGEST_BANK_RATES_URL: &str = "INGEST_BANK_RATES_URL";
const INGEST_REVENUECAT_PROJECT: &str = "INGEST_REVENUECAT_PROJECT";
const INGEST_REVENUECAT_SECRET_KEY: &str = "INGEST_REVENUECAT_SECRET_KEY";
const INGEST_REVENUECAT_TEST_PURCHASES: &str = "INGEST_REVENUECAT_TEST_PURCHASES";
pub(crate) const INGEST_EXPO_PUSH_URL: &str = "INGEST_EXPO_PUSH_URL";
pub(crate) const INGEST_EXPO_ACCESS_TOKEN: &str = "INGEST_EXPO_ACCESS_TOKEN";

/// What production's test purchases, refused for counting, are expected to be.
const NOT_IN_PRODUCTION: &str =
    "ignored in production, where a purchase that costs nothing gives nothing";

/// Every setting of the binary. Each one but `billing` and `push` is required: a default in code would be a second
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
    /// The Valkey the ticks and the latest quotes go to (BAR-34 plan S14).
    pub valkey_url: Secret<ValkeyUrlValue>,
    /// The sources whose feeds and jobs run (BAR-34 plan R10).
    pub sources: SourcesValue,
    /// Bitstamp's websocket, which the feed `bitstamp_market` reads the trades from.
    pub bitstamp_stream_url: StreamUrlValue,
    /// Bitstamp's REST API, which that feed and the job `market_bars` read.
    pub bitstamp_rest_url: ApiUrlValue,
    /// El Espectador's economy feed, which the job `news_el_espectador` reads (BAR-37 plan, task 5).
    pub el_espectador_url: ApiUrlValue,
    /// The base of the OECD's SDMX API, which the job `indicators_oecd` reads (BAR-39 plan, task 4).
    pub oecd_url: ApiUrlValue,
    /// The dataset of the banks' rates on datos.gov.co, which the job `bank_rates` reads.
    pub bank_rates_url: ApiUrlValue,
    /// RevenueCat, which `renew_subscriptions` and `remove_billing_customers` ask; with none,
    /// neither runs (BAR-54 plan R12).
    pub billing: Option<BillingConfig>,
    /// Whether the stores' test purchases give Pro, as `barras-api` has it.
    pub test_purchases: TestPurchasesValue,
    /// Expo's push service, which `check_price_alerts` sends through and `read_push_receipts` asks;
    /// with none, neither runs (BAR-57 plan R12).
    pub push: Option<PushConfig>,
}

impl IngestConfig {
    /// The variables that go together, both or none: without them the jobs that ask RevenueCat do
    /// not run.
    pub const BILLING: [&str; 2] = [INGEST_REVENUECAT_PROJECT, INGEST_REVENUECAT_SECRET_KEY];

    /// The variables of Expo's push service, both or none too: without them nothing is sent.
    pub const PUSH: [&str; 2] = [INGEST_EXPO_PUSH_URL, INGEST_EXPO_ACCESS_TOKEN];

    /// The variables an environment may leave out: those of billing, whether test purchases count,
    /// which they do not unless it says so, and those of the push service.
    pub const OPTIONAL: [&str; 5] = [
        INGEST_REVENUECAT_PROJECT,
        INGEST_REVENUECAT_SECRET_KEY,
        INGEST_REVENUECAT_TEST_PURCHASES,
        INGEST_EXPO_PUSH_URL,
        INGEST_EXPO_ACCESS_TOKEN,
    ];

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
        INGEST_VALKEY_URL,
        INGEST_SOURCES,
        INGEST_BITSTAMP_STREAM_URL,
        INGEST_BITSTAMP_REST_URL,
        INGEST_EL_ESPECTADOR_URL,
        INGEST_OECD_URL,
        INGEST_BANK_RATES_URL,
        INGEST_REVENUECAT_PROJECT,
        INGEST_REVENUECAT_SECRET_KEY,
        INGEST_REVENUECAT_TEST_PURCHASES,
        INGEST_EXPO_PUSH_URL,
        INGEST_EXPO_ACCESS_TOKEN,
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
        let valkey_url = env.required(INGEST_VALKEY_URL);
        let sources = env.required(INGEST_SOURCES);
        let bitstamp_stream_url = env.required(INGEST_BITSTAMP_STREAM_URL);
        let bitstamp_rest_url = env.required(INGEST_BITSTAMP_REST_URL);
        let el_espectador_url = env.required(INGEST_EL_ESPECTADOR_URL);
        let oecd_url = env.required(INGEST_OECD_URL);
        let bank_rates_url = env.required(INGEST_BANK_RATES_URL);
        let billing = billing(&mut env);
        let test_purchases = test_purchases(&mut env, app_env);
        let push = push(&mut env);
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
                valkey_url: valkey_url?,
                sources: sources?,
                bitstamp_stream_url: bitstamp_stream_url?,
                bitstamp_rest_url: bitstamp_rest_url?,
                el_espectador_url: el_espectador_url?,
                oecd_url: oecd_url?,
                bank_rates_url: bank_rates_url?,
                billing: billing?,
                test_purchases: test_purchases?,
                push: push?,
            })
        })();
        env.finish(config)
    }
}

/// RevenueCat's settings, or none when neither is set; `None` when only one is, the other named as
/// missing.
fn billing(env: &mut Environment) -> Option<Option<BillingConfig>> {
    if !env.any_is_set(&IngestConfig::BILLING) {
        return Some(None);
    }
    let project = env.required(INGEST_REVENUECAT_PROJECT);
    let secret_key = env.required(INGEST_REVENUECAT_SECRET_KEY);
    Some(Some(BillingConfig {
        project: project?,
        secret_key: secret_key?,
    }))
}

/// The push service's settings, or none when neither is set; `None` when only one is, the other
/// named as missing.
fn push(env: &mut Environment) -> Option<Option<PushConfig>> {
    if !env.any_is_set(&IngestConfig::PUSH) {
        return Some(None);
    }
    let url = env.required(INGEST_EXPO_PUSH_URL);
    let access_token = env.required(INGEST_EXPO_ACCESS_TOKEN);
    Some(Some(PushConfig {
        url: url?,
        access_token: access_token?,
    }))
}

/// Whether test purchases count: not unless the environment says so, and never in production. While
/// `APP_ENV` is missing or not valid, that variable is named already.
fn test_purchases(env: &mut Environment, app_env: Option<AppEnv>) -> Option<TestPurchasesValue> {
    if !env.any_is_set(&[INGEST_REVENUECAT_TEST_PURCHASES]) {
        return Some(TestPurchasesValue(TestPurchases::Drop));
    }
    let value: TestPurchasesValue = env.required(INGEST_REVENUECAT_TEST_PURCHASES)?;
    if app_env == Some(AppEnv::Production) && value.get() == TestPurchases::Count {
        env.refuse(INGEST_REVENUECAT_TEST_PURCHASES, NOT_IN_PRODUCTION);
        return None;
    }
    Some(value)
}

/// What the jobs need of RevenueCat, whole.
#[derive(Debug)]
pub struct BillingConfig {
    pub project: RevenueCatProjectValue,
    /// Reads what a customer bought, and deletes customers.
    pub secret_key: Secret<ServiceSecret>,
}

/// What the jobs need of Expo's push service, whole.
#[derive(Debug)]
pub struct PushConfig {
    /// Where the notifications are sent, and their receipts asked for.
    pub url: SourceUrlValue,
    /// The access token of Expo's robot user.
    pub access_token: Secret<String>,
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

/// The Valkey URL, read from a variable as the Valkey adapter's rule accepts it, under the same
/// rule as `barras-api`'s: no app depends on another, so each has its own. It keeps the adapter's
/// URL, never the text it was read from, and has no `Debug`: both may hold the password.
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
        ValkeyUrl::parse(raw).ok().map(Self)
    }
}

/// The URL of a source that takes no query from the environment: the base of a REST API, whose
/// provider writes the path and the query of each request (BAR-34 plan S15), a dataset, whose
/// provider writes the query, or El Espectador's feed, asked for as it stands. One that carries a query is a mistake (BAR-32 spec §5).
#[derive(Debug)]
pub struct ApiUrlValue(SourceUrl);

impl ApiUrlValue {
    /// The URL, for the adapter.
    pub fn get(&self) -> &SourceUrl {
        &self.0
    }
}

impl FromEnvValue for ApiUrlValue {
    const EXPECTED: &'static str = "an https:// URL, or an http:// one on a loopback host, \
                                    without a query string";

    fn from_env_value(raw: &str) -> Option<Self> {
        let url = SourceUrl::parse(raw).ok()?;
        url.url().query().is_none().then_some(Self(url))
    }
}

/// The URL of a source's stream, read from a variable as the providers adapter's rule accepts it
/// (ADR-0048), and without a query, as an [`ApiUrlValue`] is.
#[derive(Debug)]
pub struct StreamUrlValue(StreamUrl);

impl StreamUrlValue {
    /// The URL, for the adapter.
    pub fn get(&self) -> &StreamUrl {
        &self.0
    }
}

impl FromEnvValue for StreamUrlValue {
    const EXPECTED: &'static str = "a wss:// URL, or a ws:// one on a loopback host, without a \
                                    query string";

    fn from_env_value(raw: &str) -> Option<Self> {
        let url = StreamUrl::parse(raw).ok()?;
        url.url().query().is_none().then_some(Self(url))
    }
}

/// A source that `INGEST_SOURCES` switches on, with its feeds and its jobs (BAR-34 plan R10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarketDataSource {
    Bitstamp,
    ElEspectador,
    Oecd,
}

impl MarketDataSource {
    fn from_name(name: &str) -> Option<Self> {
        match name {
            "bitstamp" => Some(Self::Bitstamp),
            "el_espectador" => Some(Self::ElEspectador),
            "oecd" => Some(Self::Oecd),
            _ => None,
        }
    }
}

/// The sources switched on, none twice. `none` is written out, since an empty variable counts as
/// missing.
#[derive(Debug, PartialEq, Eq)]
pub struct SourcesValue(Vec<MarketDataSource>);

impl SourcesValue {
    /// Whether the source is switched on.
    pub fn includes(&self, source: MarketDataSource) -> bool {
        self.0.contains(&source)
    }
}

impl FromEnvValue for SourcesValue {
    const EXPECTED: &'static str = "none, or one or more of bitstamp, el_espectador and oecd, \
                                    separated by commas, none twice";

    fn from_env_value(raw: &str) -> Option<Self> {
        if raw == "none" {
            return Some(Self(Vec::new()));
        }
        let mut sources = Vec::new();
        for name in raw.split(',') {
            let source = MarketDataSource::from_name(name)?;
            if sources.contains(&source) {
                return None;
            }
            sources.push(source);
        }
        Some(Self(sources))
    }
}

#[cfg(test)]
mod tests {
    use barras_bootstrap::ProblemKind;

    use super::*;

    /// What the tests keep secret; no output may show it.
    const PASSWORD: &str = "hunter2-secret";
    const REVENUECAT_KEY: &str = "sk_hunter3_of_a_test";
    const EXPO_TOKEN: &str = "hunter4-robot-token";

    const EL_ESPECTADOR: &str =
        "https://www.elespectador.com/arc/outboundfeeds/discover/category/economia/";
    const OECD: &str = "https://sdmx.oecd.org/public/rest/data";
    const BANK_RATES: &str = "https://www.datos.gov.co/resource/axk9-g2nh.json";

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
        let valkey_url = format!("rediss://barras:{PASSWORD}@valkey.example:6379");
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
            ("INGEST_VALKEY_URL", valkey_url.as_str()),
            ("INGEST_SOURCES", "bitstamp"),
            ("INGEST_BITSTAMP_STREAM_URL", "wss://ws.bitstamp.net"),
            ("INGEST_BITSTAMP_REST_URL", "https://www.bitstamp.net"),
            ("INGEST_EL_ESPECTADOR_URL", EL_ESPECTADOR),
            ("INGEST_OECD_URL", OECD),
            ("INGEST_BANK_RATES_URL", BANK_RATES),
            ("INGEST_REVENUECAT_PROJECT", "proj1ab2c3d4"),
            ("INGEST_REVENUECAT_SECRET_KEY", REVENUECAT_KEY),
            ("INGEST_REVENUECAT_TEST_PURCHASES", "ignored"),
        ];
        let pairs: Vec<(&str, String)> = valid
            .iter()
            .chain(changed)
            .map(|&(name, value)| (name, value.to_owned()))
            .collect();
        Environment::from_pairs(pairs)
    }

    #[test]
    fn the_nineteen_variables_are_read_into_their_types() {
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
        assert_eq!(
            config.sources,
            SourcesValue(vec![MarketDataSource::Bitstamp])
        );
        assert_eq!(
            config.bitstamp_stream_url.get().url().as_str(),
            "wss://ws.bitstamp.net/"
        );
        assert_eq!(
            config.bitstamp_rest_url.get().url().as_str(),
            "https://www.bitstamp.net/"
        );
        assert_eq!(config.el_espectador_url.get().url().as_str(), EL_ESPECTADOR);
        assert_eq!(config.oecd_url.get().url().as_str(), OECD);
        assert_eq!(config.bank_rates_url.get().url().as_str(), BANK_RATES);
        assert_eq!(config.test_purchases.get(), TestPurchases::Drop);
        let billing = config.billing.unwrap();
        assert_eq!(
            Some(billing.project.get()),
            RevenueCatProject::parse("proj1ab2c3d4").as_ref()
        );
        assert_eq!(billing.secret_key.expose().as_str(), REVENUECAT_KEY);
    }

    #[test]
    fn revenuecat_s_project_and_key_go_together_and_an_empty_one_counts_as_missing() {
        let neither = environment(&IngestConfig::BILLING.map(|name| (name, "")));
        assert!(IngestConfig::from_env(neither).unwrap().billing.is_none());

        for name in IngestConfig::BILLING {
            let error = IngestConfig::from_env(environment(&[(name, "")])).unwrap_err();

            assert_eq!(summary(&error), [(name, ProblemKind::Missing)]);
        }
        let not_one = [("INGEST_REVENUECAT_PROJECT", "a/b")];
        let error = IngestConfig::from_env(environment(&not_one)).unwrap_err();
        let named = [("INGEST_REVENUECAT_PROJECT", ProblemKind::Invalid)];
        assert_eq!(summary(&error), named);
    }

    #[test]
    fn expo_s_url_and_token_go_together_and_an_empty_one_counts_as_missing() {
        let both = [
            (
                "INGEST_EXPO_PUSH_URL",
                "https://exp.host/--/api/v2/push/send",
            ),
            ("INGEST_EXPO_ACCESS_TOKEN", EXPO_TOKEN),
        ];
        let read = |changed: &[_]| IngestConfig::from_env(environment(changed));

        let config = read(&both).unwrap();
        assert!(!format!("{config:?}").contains(EXPO_TOKEN), "{config:?}");
        let push = config.push.unwrap();
        assert_eq!(push.url.get().url().as_str(), both[0].1);
        assert_eq!(push.access_token.expose(), EXPO_TOKEN);

        assert!(read(&[]).unwrap().push.is_none());
        assert!(
            read(&both.map(|(name, _)| (name, "")))
                .unwrap()
                .push
                .is_none()
        );
        for (set, missing) in [(0, 1), (1, 0)] {
            let error = read(&[both[set], (both[missing].0, "")]).unwrap_err();
            assert_eq!(summary(&error), [(both[missing].0, ProblemKind::Missing)]);
        }
    }

    #[test]
    fn a_secret_of_revenuecat_with_white_space_around_it_or_too_short_is_refused_by_its_name() {
        for name in ["INGEST_REVENUECAT_SECRET_KEY"] {
            for value in [
                " sk_hunter5_of_a_test",
                "sk_hunter5_of_a_test\n",
                "sk_hunter5_shor",
            ] {
                let error = IngestConfig::from_env(environment(&[(name, value)])).unwrap_err();

                assert_eq!(summary(&error), [(name, ProblemKind::Invalid)]);
                assert!(!error.to_string().contains("hunter"), "{error}");
            }
            let shortest = environment(&[(name, "sk_hunter5_short")]);
            assert!(IngestConfig::from_env(shortest).is_ok());
        }
    }

    #[test]
    fn test_purchases_are_ignored_unless_the_configuration_says_otherwise() {
        let name = "INGEST_REVENUECAT_TEST_PURCHASES";
        for app_env in ["local", "staging", "production"] {
            let env = environment(&[("APP_ENV", app_env), (name, "")]);

            let config = IngestConfig::from_env(env).unwrap();

            assert_eq!(config.test_purchases.get(), TestPurchases::Drop);
        }
    }

    #[test]
    fn test_purchases_count_anywhere_but_in_production() {
        let name = "INGEST_REVENUECAT_TEST_PURCHASES";
        let read = |app_env, value| {
            IngestConfig::from_env(environment(&[("APP_ENV", app_env), (name, value)]))
        };

        let staging = read("staging", "counted").unwrap();
        assert_eq!(staging.test_purchases.get(), TestPurchases::Count);
        for (app_env, value) in [("production", "counted"), ("staging", "true")] {
            let error = read(app_env, value).unwrap_err();
            assert_eq!(summary(&error), [(name, ProblemKind::Invalid)]);
        }
    }

    #[test]
    fn the_configuration_shows_no_url() {
        let config = IngestConfig::from_env(environment(&[])).unwrap();

        let shown = format!("{config:?}");

        assert!(shown.contains("database_url: [redacted]"), "{shown}");
        assert!(shown.contains("smtp_url: [redacted]"), "{shown}");
        assert!(shown.contains("valkey_url: [redacted]"), "{shown}");
        assert!(!shown.contains(PASSWORD), "{shown}");
        assert!(!shown.contains(REVENUECAT_KEY), "{shown}");
        assert!(!shown.contains("db.example"), "{shown}");
        assert!(!shown.contains("smtp.example"), "{shown}");
        assert!(!shown.contains("valkey.example"), "{shown}");
    }

    #[test]
    fn an_empty_environment_names_every_variable_in_the_order_read() {
        let env = Environment::from_pairs(std::iter::empty::<(&str, &str)>());

        let error = IngestConfig::from_env(env).unwrap_err();

        let every_variable: Vec<_> = IngestConfig::VARIABLES
            .iter()
            .filter(|name| !IngestConfig::OPTIONAL.contains(name))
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
                "INGEST_VALKEY_URL",
                "INGEST_SOURCES",
                "INGEST_BITSTAMP_STREAM_URL",
                "INGEST_BITSTAMP_REST_URL",
                "INGEST_EL_ESPECTADOR_URL",
                "INGEST_OECD_URL",
                "INGEST_BANK_RATES_URL",
                "INGEST_REVENUECAT_PROJECT",
                "INGEST_REVENUECAT_SECRET_KEY",
                "INGEST_REVENUECAT_TEST_PURCHASES",
                "INGEST_EXPO_PUSH_URL",
                "INGEST_EXPO_ACCESS_TOKEN",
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

    #[test]
    fn a_valkey_url_the_adapter_refuses_is_named_with_what_is_expected_and_never_shown() {
        for refused in [
            format!("valkey://:{PASSWORD}@valkey.example:6379"),
            format!("redis://:{PASSWORD}@valkey.example"),
            format!("rediss://:{PASSWORD}@valkey.example:6379?protocol=resp3"),
            format!("rediss://:{PASSWORD}@valkey.example:6379#insecure"),
        ] {
            let error = IngestConfig::from_env(environment(&[("INGEST_VALKEY_URL", &refused)]))
                .unwrap_err();

            assert_eq!(
                error.to_string(),
                "INGEST_VALKEY_URL is not valid: expected a redis:// or rediss:// URL that names \
                 its host and port, without a query string or a fragment",
                "{refused}"
            );
            assert!(!format!("{error:?}").contains("hunter2"), "{refused}");
        }
    }

    #[test]
    fn the_sources_are_none_or_names_of_the_set_each_once() {
        use MarketDataSource::{Bitstamp, ElEspectador, Oecd};
        for (value, read) in [
            ("none", Some(vec![])),
            ("bitstamp", Some(vec![Bitstamp])),
            (
                "oecd,bitstamp,el_espectador",
                Some(vec![Oecd, Bitstamp, ElEspectador]),
            ),
            ("bitstamp,bitstamp", None),
            ("none,bitstamp", None),
            ("bitstamp,", None),
            ("bitstamp, oecd", None),
            ("Bitstamp", None),
            ("binance", None),
        ] {
            assert_eq!(
                SourcesValue::from_env_value(value),
                read.map(SourcesValue),
                "{value}"
            );
        }
        let on = SourcesValue(vec![Oecd]);
        assert!(on.includes(Oecd));
        assert!(!on.includes(Bitstamp));
    }

    #[test]
    fn the_urls_of_the_sources_without_a_query_follow_the_providers_rule() {
        for (name, refused, expected) in [
            (
                "INGEST_BITSTAMP_REST_URL",
                [
                    "http://www.bitstamp.net",
                    "wss://www.bitstamp.net",
                    "https://www.bitstamp.net?step=60",
                    "https://www.bitstamp.net?",
                ],
                ApiUrlValue::EXPECTED,
            ),
            (
                "INGEST_BITSTAMP_STREAM_URL",
                [
                    "ws://ws.bitstamp.net",
                    "https://ws.bitstamp.net",
                    "wss://ws.bitstamp.net?token=1",
                    "ws.bitstamp.net",
                ],
                StreamUrlValue::EXPECTED,
            ),
            (
                "INGEST_EL_ESPECTADOR_URL",
                [
                    "http://www.elespectador.com/feed/",
                    "www.elespectador.com/feed/",
                    "https://www.elespectador.com/feed/?outputType=xml",
                    "https://www.elespectador.com/feed/?",
                ],
                ApiUrlValue::EXPECTED,
            ),
            (
                "INGEST_OECD_URL",
                [
                    "http://sdmx.oecd.org/public/rest/data",
                    "sdmx.oecd.org/public/rest/data",
                    "https://sdmx.oecd.org/public/rest/data?format=jsondata",
                    "https://sdmx.oecd.org/public/rest/data?",
                ],
                ApiUrlValue::EXPECTED,
            ),
            (
                "INGEST_BANK_RATES_URL",
                [
                    "http://www.datos.gov.co/resource/axk9-g2nh.json",
                    "www.datos.gov.co/resource/axk9-g2nh.json",
                    "https://www.datos.gov.co/resource/axk9-g2nh.json?$limit=1",
                    "https://www.datos.gov.co/resource/axk9-g2nh.json?",
                ],
                ApiUrlValue::EXPECTED,
            ),
        ] {
            for refused in refused {
                let error = IngestConfig::from_env(environment(&[(name, refused)])).unwrap_err();

                assert_eq!(
                    error.to_string(),
                    format!("{name} is not valid: expected {expected}"),
                    "{refused}"
                );
            }
        }
        // As a recorded source's and a recorded stream's.
        assert!(ApiUrlValue::from_env_value("http://127.0.0.1:9").is_some());
        assert!(StreamUrlValue::from_env_value("ws://127.0.0.1:9").is_some());
    }
}
