//! `barras-api`: the public API under `/api/v1`, the realtime gateway beside it and its internal
//! port, in one process, and the commands that migrate, seed and rebuild its database. This is
//! the composition root; `main.rs` only hands it the command line, so the tests reach the same
//! code as the binary.

// Taken for its features, not code; named so that cargo never reports it as an unused dependency.
use workspace_hack as _;

mod billing;
mod budgets;
mod capital;
pub mod cli;
mod config;
mod database_commands;
mod declared_profile;
mod deletion_trail;
mod exchange_rates;
mod expense_categories;
mod goal_conversion;
mod goal_places;
mod goals;
mod identity;
mod indicators;
mod instrument_catalog;
mod key_sets;
mod latest_headlines;
mod mail_queue;
mod market_prices;
mod markets;
mod news;
mod person_settings;
mod person_zone;
mod plan_events;
mod plans;
mod realtime;
mod retained_consents;
mod security_events;
mod settings;
mod spending;

use std::error::Error;
use std::fmt;
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use barras_adapter_crypto::{AccessTokens, IdTokens, WebhookSignatures};
use barras_adapter_http::{
    AssociationFiles, BuildError, Criticality, HealthProbe, HttpApp, HttpAppBuilder, Listener,
    Metrics, MetricsError, ProxyHops, ServeError, ServiceInfo, billing_routes, bind,
    budgets_routes, capital_routes, goals_routes, identity_routes, indicators_routes,
    markets_routes, news_routes, serve_api, settings_routes, tracker_routes,
};
use barras_adapter_postgres::Pools;
use barras_adapter_providers::{
    ClientSettings, KeySetSource, ProviderMetrics, RevenueCat, SmtpMailer, SmtpSettings, SourceUrl,
    UserAgent,
};
use barras_adapter_realtime::{ConnectLimiter, EventFeed, Gateway};
use barras_adapter_redis::{Valkey, ValkeyError};
use barras_billing::domain::reading::TestPurchases;
use barras_bootstrap::{LoggingError, ShutdownSignal, init_logging, install_panic_hook};
use barras_kernel::{AccessTokenVerifier, RefuseEveryToken, SystemClock};
use tokio::sync::oneshot;

use crate::key_sets::{KeySetRefresher, KeySets, Nudges};
use crate::mail_queue::MailWorker;
use crate::realtime::Realtime;

pub use billing::BillingPorts;
pub use budgets::BudgetsPorts;
pub use capital::CapitalPorts;
pub use config::{
    ApiConfig, BillingConfig, DatabaseUrlValue, LocalDatabaseConfig, MigrateConfig, ProxyHopsValue,
    RetainedConsentsConfig, ValkeyUrlValue,
};
pub use goals::GoalsPorts;
pub use identity::{IdentityCrypto, IdentityPorts};
pub use indicators::IndicatorsPorts;
pub use markets::MarketsPorts;
pub use news::NewsPorts;
pub use security_events::LoggedSecurityEvents;
pub use settings::SettingsPorts;

/// The binary as it names itself in its metrics, on its internal port and to Postgres.
const SERVICE: ServiceInfo = ServiceInfo {
    name: "barras-api",
    version: env!("CARGO_PKG_VERSION"),
};

/// How long the websockets have to close once the shutdown came: the 10 seconds the HTTP servers
/// give their requests in flight, alongside (ADR-0029). A session waits 2 seconds at most for its
/// client's answer, so this bounds only one that would never end.
const CLOSE_LIMIT: Duration = Duration::from_secs(10);

/// What the wiring takes from outside the app: the registry its metrics go to, a probe for each
/// dependency it reports on, who access tokens belong to, identity's, settings', capital's,
/// budgets', goals', billing's, markets', news' and indicators' ports, the Valkey the realtime gateway runs on,
/// the proxies in front of it, the passkeys' association files, and, for the load smoke alone, a
/// limit on connections of its own.
pub struct Dependencies {
    pub metrics: Metrics,
    pub probes: Vec<HealthProbe>,
    /// Who an access token belongs to, for the signed-in routes and the realtime gateway: in the
    /// binary, the keys that sign identity's tokens (BAR-14 spec §3.4). A test hands in a verifier
    /// of its own.
    pub verifier: Arc<dyn AccessTokenVerifier>,
    /// The ports of identity's use cases, whose clock also judges an access token's expiry.
    pub identity: IdentityPorts,
    /// The ports of the onboarding's and the settings' use cases, the name bridged to identity's
    /// accounts (BAR-19 plan S13).
    pub settings: SettingsPorts,
    /// The ports of the accounts' use cases, on the pools and identity's clock (BAR-23 plan S9).
    pub capital: CapitalPorts,
    /// The ports of the budgets' use cases: their store on the pools, bridged to capital's use cases
    /// and to settings' (BAR-45 plan R2, R6, R8).
    pub budgets: BudgetsPorts,
    /// The ports of the goals' use cases: their store on the pools, bridged to capital's use cases
    /// and to settings' (BAR-50 spec §3.8).
    pub goals: GoalsPorts,
    /// The ports of billing's use cases: the stores of the subscriptions and of the notices, on the
    /// primary pool; off until RevenueCat's configuration is read (BAR-54 plan R12).
    pub billing: BillingPorts,
    /// The ports of the catalog's use cases: its store, on the read pool (BAR-33 plan S5).
    pub markets: MarketsPorts,
    /// The ports of the headlines' use case: their store, on the read pool (BAR-37 plan, task 6).
    pub news: NewsPorts,
    /// The ports of the official figures' and the bank rates' use cases: their stores, on the read
    /// pool (BAR-39 plan, task 5).
    pub indicators: IndicatorsPorts,
    /// The Valkey the realtime gateway runs on, or `None` when nothing is served, as for the
    /// OpenAPI document: the gateway then closes every socket with 1013.
    pub valkey: Option<Valkey>,
    /// The limit on the websockets one address opens, in place of the one the wiring builds:
    /// Valkey's, 30 a minute, or without Valkey none that can answer, so that the gateway counts
    /// on the node alone, 30 a minute too (BAR-5 spec §6.1). `None` in the binary. The load
    /// smoke, whose every socket comes from `127.0.0.1`, hands in one that lets them all in.
    pub connect_limiter: Option<Arc<dyn ConnectLimiter>>,
    /// The proxies in front of the public port, whose `X-Forwarded-For` gives the client's
    /// address, by which the limit on upgrades counts (BAR-12 spec §3.5).
    pub proxy_hops: ProxyHops,
    /// The association files of the passkeys, which name the apps that may use them: in the
    /// binary, those of `API_APPLE_APP_IDS` and `API_ANDROID_APPS` (BAR-95 plan R8).
    pub association_files: AssociationFiles,
}

impl Dependencies {
    /// What the wiring needs when nothing is served, as for the OpenAPI document: metrics of its
    /// own, no probe, a verifier that refuses every token, identity's, settings', capital's,
    /// budgets', goals', billing's, markets', news' and indicators' ports answering unavailable, no Valkey, so
    /// no runtime either, the limit on connections the wiring builds, no proxy, and association files
    /// that name no app.
    pub fn offline() -> Result<Self, RunError> {
        let metrics = Metrics::new(SERVICE).map_err(RunError::Metrics)?;
        let identity = IdentityPorts::offline(security_events(&metrics)?);
        Ok(Self {
            metrics,
            probes: Vec::new(),
            verifier: Arc::new(RefuseEveryToken),
            identity,
            settings: SettingsPorts::offline(),
            capital: CapitalPorts::offline(),
            budgets: BudgetsPorts::offline(),
            goals: GoalsPorts::offline(),
            billing: BillingPorts::offline(),
            markets: MarketsPorts::offline(),
            news: NewsPorts::offline(),
            indicators: IndicatorsPorts::offline(),
            valkey: None,
            connect_limiter: None,
            proxy_hops: ProxyHops::NONE,
            association_files: AssociationFiles::none(),
        })
    }
}

/// The application, as [`build_app`] wires it: the HTTP app, which serves the realtime gateway's
/// route among its own, and the gateway, whose work [`serve`] runs beside the HTTP servers.
pub struct App {
    http: HttpApp,
    gateway: Gateway,
    /// The node's subscription, which the gateway reads while the app serves; none without
    /// Valkey.
    feed: Option<Box<dyn EventFeed>>,
}

impl App {
    /// The public API, its OpenAPI document and its internal port.
    pub fn http(&self) -> &HttpApp {
        &self.http
    }
}

/// The one function that wires the application: the routes of the public API, identity's,
/// settings', capital's, budgets', goals', billing's, markets', news' and indicators' among them, the realtime
/// gateway and the association files beside them on its ports, the probes of its dependencies, and
/// the internal app, which shares the probes and the metrics, the gateway's among them.
pub fn build_app(dependencies: Dependencies) -> Result<App, RunError> {
    let Dependencies {
        metrics,
        probes,
        verifier,
        identity,
        settings,
        capital,
        budgets,
        goals,
        billing,
        markets,
        news,
        indicators,
        valkey,
        connect_limiter,
        proxy_hops,
        association_files,
    } = dependencies;
    let clock = identity.clock();
    let Realtime { mut ports, feed } = match &valkey {
        Some(valkey) => Realtime::on(valkey, Arc::clone(&verifier)).map_err(RunError::Gateway)?,
        None => Realtime::without_valkey(Arc::clone(&verifier)),
    };
    if let Some(limiter) = connect_limiter {
        ports.limiter = limiter;
    }
    // In the HTTP adapter's registry, so that the internal port serves the gateway's metrics too.
    let gateway = Gateway::new(ports, metrics.registry())
        .map_err(|error| RunError::Gateway(Box::new(error)))?;
    let http = probes
        .into_iter()
        .fold(
            HttpApp::builder(metrics).proxy_hops(proxy_hops),
            HttpAppBuilder::probe,
        )
        .authentication(verifier, clock)
        .routes(identity_routes(identity.use_cases()))
        .routes(settings_routes(settings.use_cases()))
        .routes(capital_routes(capital.use_cases()))
        .routes(budgets_routes(budgets.use_cases()))
        .routes(goals_routes(goals.use_cases()))
        .routes(billing_routes(billing.use_cases()))
        .subscription_notices(billing.notices())
        .routes(markets_routes(markets.use_cases()))
        .routes(tracker_routes(markets.tracker_use_cases()))
        .routes(news_routes(news.use_cases()))
        .routes(indicators_routes(indicators.use_cases()))
        .realtime(
            gateway.route(),
            barras_adapter_realtime::schemas(),
            realtime::description(),
        )
        .association_files(association_files)
        .build()
        .map_err(RunError::App)?;
    Ok(App {
        http,
        gateway,
        feed,
    })
}

/// The trace of identity's security events, whose count goes to the registry of `metrics`, so that
/// the internal port serves it.
fn security_events(metrics: &Metrics) -> Result<Arc<LoggedSecurityEvents>, RunError> {
    LoggedSecurityEvents::register(metrics.registry())
        .map(Arc::new)
        .map_err(|error| RunError::Identity(Box::new(error)))
}

/// The OpenAPI document of the app, as `openapi.json` holds it. It reads no configuration and
/// opens no socket.
pub fn openapi_json() -> Result<String, RunError> {
    let app = build_app(Dependencies::offline()?)?;
    app.http.openapi_json().map_err(RunError::Document)
}

/// Starts the logs, then serves the public API, the realtime gateway and the internal port, and
/// keeps Apple's and Google's key sets loaded, until SIGTERM or Ctrl-C. Then it stops fetching the
/// key sets at once, and returns once the requests in flight are answered, the websockets closed,
/// the email worker stopped and the database pools closed.
pub async fn run(config: ApiConfig) -> Result<(), RunError> {
    init_logging(config.env, config.log_level).map_err(RunError::Logs)?;
    install_panic_hook();
    let metrics = Metrics::new(SERVICE).map_err(RunError::Metrics)?;
    // Inside the runtime, which its connections keep a task on, and without connecting: a Valkey
    // that is down at start leaves the service degraded and the gateway closing every new socket
    // with 1013 until it is up, not the binary stopped (BAR-5 spec §4.5).
    let valkey = Valkey::new(config.valkey_url.expose().get()).map_err(RunError::Valkey)?;
    // Inside the runtime, since each pool starts a task on it, and without connecting: a database
    // that is down at start leaves the service unready, not stopped (spec §6.1).
    let pools = Pools::new(
        SERVICE.name,
        config.database_url.expose().get(),
        config.database_read_url.expose().get(),
        config.database_pool_size,
    );
    let mut probes = database_probes(&pools);
    probes.push(valkey_probe(&valkey));
    // One set of keys signs identity's tokens and verifies them, on every route and socket.
    let tokens = Arc::new(AccessTokens::new(
        config.access_token_keys.into_exposed().into_inner(),
    ));
    // Empty until the refresher loads each provider's set, which it starts once the binary
    // listens: until then a provider's ID token answers that sign-in is unavailable (R7).
    let nudges = Arc::new(Nudges::default());
    let id_tokens = Arc::new(IdTokens::new(
        config.apple_audiences.get(),
        config.google_audiences.get(),
        Arc::clone(&nudges) as _,
    ));
    let (mailer, waiting) = mail_queue::queue();
    let crypto = IdentityCrypto {
        tokens: Arc::clone(&tokens),
        id_tokens: Arc::clone(&id_tokens),
        hmac_key: config.hmac_key.into_exposed().into_inner(),
        retention_key: config.retention_key.into_exposed().into_inner(),
        relying_party: config.relying_party,
    };
    let clock = Arc::new(SystemClock);
    let billing = BillingPorts::wire(&pools, Arc::clone(&clock) as _);
    let identity = IdentityPorts::wire(
        &pools,
        &valkey,
        crypto,
        Arc::new(mailer),
        security_events(&metrics)?,
        &billing,
        clock,
    )
    .map_err(|error| RunError::Identity(Box::new(error)))?;
    // On the same pools and clock as identity, whose accounts keep the name the onboarding saves.
    let settings = SettingsPorts::wire(&pools, identity.set_account_details(), identity.clock());
    let news = NewsPorts::wire(&pools, identity.clock());
    let indicators = IndicatorsPorts::wire(&pools, identity.clock());
    let markets = MarketsPorts::wire(&pools, identity.clock(), &news);
    let draft_key = config.draft_key.into_exposed().into_inner();
    let capital = CapitalPorts::wire(&pools, &valkey, identity.clock(), &markets, draft_key)
        .map_err(|error| RunError::Capital(Box::new(error)))?;
    let budgets = BudgetsPorts::wire(&pools, identity.clock(), &capital, &settings);
    let goals = GoalsPorts::wire(&pools, identity.clock(), &capital, &settings);
    let provider_metrics = ProviderMetrics::register(metrics.registry())
        .map_err(|error| RunError::Mail(Box::new(error)))?;
    let user_agent = UserAgent::new(SERVICE.name, SERVICE.version)
        .map_err(|error| RunError::KeySets(Box::new(error)))?;
    let billing = match config.billing {
        Some(revenuecat) => switch_billing_on(
            billing,
            revenuecat,
            config.test_purchases.get(),
            &valkey,
            &user_agent,
            &provider_metrics,
        )
        .map_err(RunError::Billing)?,
        None => {
            tracing::info!("billing is off: RevenueCat is not configured");
            billing
        }
    };
    let smtp = SmtpMailer::new(
        config.smtp_url.expose().get(),
        config.email_from.get().as_str(),
        SmtpSettings::default(),
        &provider_metrics,
    )
    .map_err(|error| RunError::Mail(Box::new(error)))?;
    let key_sets = KeySets {
        id_tokens,
        nudges,
        apple: Arc::new(
            KeySetSource::apple(
                config.apple_keys_url.get().url(),
                &user_agent,
                ClientSettings::default(),
                &provider_metrics,
            )
            .map_err(|error| RunError::KeySets(Box::new(error)))?,
        ),
        google: Arc::new(
            KeySetSource::google(
                config.google_keys_url.get().url(),
                &user_agent,
                ClientSettings::default(),
                &provider_metrics,
            )
            .map_err(|error| RunError::KeySets(Box::new(error)))?,
        ),
    };
    let dependencies = Dependencies {
        metrics,
        probes,
        verifier: tokens,
        identity,
        settings,
        capital,
        budgets,
        goals,
        billing,
        markets,
        news,
        indicators,
        valkey: Some(valkey),
        connect_limiter: None,
        proxy_hops: config.proxy_hops.get(),
        // Written once, at start, from the apps that may use the passkeys (BAR-95 plan R8).
        association_files: AssociationFiles::new(
            config.apple_app_ids.get().iter().map(String::as_str),
            config
                .android_apps
                .get()
                .iter()
                .map(|app| (app.package(), app.fingerprint())),
        ),
    };
    // Once nothing else can fail at start, so that a failure leaves no task behind.
    let worker = MailWorker::spawn(waiting, Arc::new(smtp));
    let served = listen(
        dependencies,
        key_sets,
        config.bind_addr,
        config.internal_bind_addr,
    )
    .await;
    // After the drain, so that no request queues an email the worker no longer takes; what is
    // still queued is lost: a code, which its person asks for again (BAR-14 spec §3.3), or the
    // notice of a new passkey (BAR-97 spec §3.5).
    worker.stop().await;
    // Whatever ended the serving, so that Postgres sees each connection end rather than the
    // process vanish from under it.
    pools.close().await;
    served?;
    tracing::info!("stopped");
    Ok(())
}

/// Wires the app that `dependencies` give, binds the two addresses and serves it there until
/// SIGTERM or Ctrl-C, as [`serve`] does, the key sets refreshed from the time it listens to the
/// signal.
async fn listen(
    dependencies: Dependencies,
    key_sets: KeySets,
    bind_addr: SocketAddr,
    internal_bind_addr: SocketAddr,
) -> Result<(), RunError> {
    let app = build_app(dependencies)?;
    // Before anything is bound, so that failing to listen for the signals stops the binary at
    // start rather than once it serves.
    let mut signal = ShutdownSignal::install().map_err(RunError::Signal)?;
    let public = bind("public", bind_addr).await.map_err(RunError::Serve)?;
    let internal = bind("internal", internal_bind_addr)
        .await
        .map_err(RunError::Serve)?;
    let public_addr = public.local_addr().map_err(RunError::Serve)?;
    let internal_addr = internal.local_addr().map_err(RunError::Serve)?;
    tracing::info!(%public_addr, %internal_addr, "listening");
    // Once bound, so that a binary that cannot listen fetches nothing, and `listening` stays the
    // first line of the log.
    let refresher = KeySetRefresher::spawn(key_sets);
    let shutdown = async move {
        signal.recv().await;
        // Before the line, and waited for: a fetch and its retries can outlast the drain, and
        // would log after it. The sets loaded stay, for the requests in flight. A server that
        // fails first drops the refresher, which ends its tasks as well.
        refresher.stop().await;
        tracing::info!("shutting down");
    };
    serve(app, public, internal, shutdown).await
}

/// Serves `app` on `public` and `internal` until `shutdown` resolves, the realtime gateway's feed
/// running beside the HTTP servers from the start. Then the servers stop taking connections and
/// answer the requests in flight, and meanwhile the gateway closes every websocket with 1001:
/// hyper hands a connection over at the upgrade, so the HTTP drain never waits for one (BAR-5
/// spec §6.9). It returns once both are done, within the drain's 10 seconds, and the feed has
/// stopped. It binds nothing.
pub async fn serve(
    app: App,
    public: Listener,
    internal: Listener,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<(), RunError> {
    let App {
        http,
        gateway,
        feed,
    } = app;
    let feeding = feed.map(|feed| {
        let gateway = gateway.clone();
        tokio::spawn(async move { gateway.run_feed(feed).await })
    });
    // One shutdown, two drains: the servers start theirs when it resolves, and tell the gateway.
    let (draining, drain) = oneshot::channel();
    let shutdown = async move {
        shutdown.await;
        // The receiver is gone only once the sockets have closed, which waits for this send.
        let _ = draining.send(());
    };
    let closing = async {
        // An error says the servers stopped on a failure before the shutdown: the sockets close
        // and the feed stops all the same.
        let _ = drain.await;
        close_sockets(&gateway).await;
    };
    let (served, ()) = tokio::join!(serve_api(http, public, internal, shutdown), closing);
    if let Some(feeding) = feeding
        && let Err(error) = feeding.await
    {
        tracing::error!(error = %error, "the realtime feed's task failed");
    }
    served.map_err(RunError::Serve)
}

/// Closes every websocket with 1001, within [`CLOSE_LIMIT`].
async fn close_sockets(gateway: &Gateway) {
    if tokio::time::timeout(CLOSE_LIMIT, gateway.shutdown())
        .await
        .is_err()
    {
        tracing::warn!(
            waited_seconds = CLOSE_LIMIT.as_secs(),
            "stopped waiting for the websockets to close"
        );
    }
}

/// One probe per pool (spec §6.3): `postgres` for the primary and `postgres-read` for the read
/// pool, both critical, since the app's screens read from both; only the first when the primary
/// pool serves the reads too. Each answers with the adapter's sentence, which holds no
/// credential.
fn database_probes(pools: &Pools) -> Vec<HealthProbe> {
    let primary = pools.clone();
    let primary = HealthProbe::new("postgres", Criticality::Critical, move || {
        let pools = primary.clone();
        async move {
            pools
                .check_primary()
                .await
                .map_err(|cause| cause.to_string())
        }
    });
    let read = pools.clone();
    let read = HealthProbe::new("postgres-read", Criticality::Critical, move || {
        let pools = read.clone();
        async move { pools.check_read().await.map_err(|cause| cause.to_string()) }
    });
    if pools.read_is_primary() {
        vec![primary]
    } else {
        vec![primary, read]
    }
}

/// The probe of Valkey, `valkey`: optional, since the HTTP API answers without it, so readiness
/// is then `degraded` while the gateway closes each new socket with 1013 (BAR-5 spec §4.5). It
/// answers with the adapter's sentence, which holds no credential.
fn valkey_probe(valkey: &Valkey) -> HealthProbe {
    let valkey = valkey.clone();
    HealthProbe::new("valkey", Criticality::Optional, move || {
        let valkey = valkey.clone();
        async move { valkey.check().await.map_err(|cause| cause.to_string()) }
    })
}

/// `billing` with RevenueCat behind it, as `config` says.
fn switch_billing_on(
    billing: BillingPorts,
    config: BillingConfig,
    test_purchases: TestPurchases,
    valkey: &Valkey,
    user_agent: &UserAgent,
    metrics: &ProviderMetrics,
) -> Result<BillingPorts, Box<dyn Error + Send + Sync>> {
    let revenuecat = RevenueCat::new(
        &SourceUrl::parse(RevenueCat::API)?,
        config.project.get(),
        config.secret_key.into_exposed().into_string(),
        user_agent,
        BillingPorts::request_settings(),
        metrics,
    )?;
    let signatures = WebhookSignatures::new(config.webhook_secret.expose().as_str())?;
    Ok(billing.switched_on(valkey, revenuecat, signatures, test_purchases)?)
}

/// Why the binary stopped on a failure. Its text says what failed, and its sources say why.
#[derive(Debug)]
pub enum RunError {
    /// The logs could not start, so the failure is in no log.
    Logs(LoggingError),
    Metrics(MetricsError),
    /// The client of Valkey could not be built.
    Valkey(ValkeyError),
    /// The realtime gateway could not be wired: its limiter, its subscription or its metrics.
    Gateway(Box<dyn Error + Send + Sync>),
    /// Identity's ports could not be wired: its limits on signing in, or the count of its security
    /// events.
    Identity(Box<dyn Error + Send + Sync>),
    /// Capital's ports could not be wired: its limit on reading receipts.
    Capital(Box<dyn Error + Send + Sync>),
    /// Billing could not be switched on: RevenueCat's client, its notices' signature or the limit on
    /// readings.
    Billing(Box<dyn Error + Send + Sync>),
    /// The client of the mail server could not be built, or its metrics made.
    Mail(Box<dyn Error + Send + Sync>),
    /// The clients of Apple's and Google's key sets could not be built.
    KeySets(Box<dyn Error + Send + Sync>),
    /// A route the OpenAPI document cannot describe.
    App(BuildError),
    /// The OpenAPI document could not be written as JSON.
    Document(serde_json::Error),
    /// SIGTERM and SIGINT could not be listened for.
    Signal(io::Error),
    /// A listener could not be bound, or stopped serving.
    Serve(ServeError),
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Logs(error) => error.fmt(f),
            Self::Metrics(error) => error.fmt(f),
            Self::Valkey(_) => f.write_str("the Valkey client could not be built"),
            Self::Gateway(_) => f.write_str("the realtime gateway could not be wired"),
            Self::Identity(_) => f.write_str("identity could not be wired"),
            Self::Capital(_) => f.write_str("capital could not be wired"),
            Self::Billing(_) => f.write_str("billing could not be switched on"),
            Self::Mail(_) => f.write_str("the mail server's client could not be built"),
            Self::KeySets(_) => f.write_str("the key sets' clients could not be built"),
            Self::App(error) => error.fmt(f),
            Self::Document(_) => f.write_str("the OpenAPI document could not be written as JSON"),
            Self::Signal(_) => f.write_str("SIGTERM and SIGINT could not be listened for"),
            Self::Serve(error) => error.fmt(f),
        }
    }
}

/// A failure whose own error names the step is that error, its sources included; the others
/// name the step and keep the error as their source.
impl Error for RunError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Logs(error) => error.source(),
            Self::Metrics(error) => error.source(),
            Self::Valkey(error) => Some(error),
            Self::Gateway(error)
            | Self::Identity(error)
            | Self::Capital(error)
            | Self::Billing(error)
            | Self::Mail(error)
            | Self::KeySets(error) => Some(error.as_ref()),
            Self::App(error) => error.source(),
            Self::Document(error) => Some(error),
            Self::Signal(error) => Some(error),
            Self::Serve(error) => error.source(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr};
    use std::num::NonZeroU32;

    use async_trait::async_trait;
    use barras_adapter_http::testing::TestClient;
    use barras_adapter_postgres::DatabaseUrl;
    use barras_adapter_realtime::{ConnectDecision, PortError};
    use barras_adapter_redis::ValkeyUrl;
    use barras_identity::ports::SecurityEvent;
    use barras_testkit::{ConnectError, WebSocketClient, closed_port};
    use serde_json::{Value, json};

    use super::*;

    /// Databases nothing connects to: the pools are closed before any probe runs.
    const PRIMARY: &str = "postgres://barras:hunter2-secret@127.0.0.1:5999/barras";
    const REPLICA: &str = "postgres://barras:hunter2-secret@replica.example:5432/barras";

    /// A free port of the loopback interface, which the system picks.
    const ANY_PORT: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);

    /// What the internal port says of each dependency of the app whose probes are those of the
    /// pools to `primary` and `read`. The pools are closed first, so that every check fails at
    /// once, without a connection.
    async fn dependencies_reported(primary: &str, read: &str) -> Vec<Value> {
        let primary = DatabaseUrl::parse(primary).unwrap();
        let read = DatabaseUrl::parse(read).unwrap();
        let pools = Pools::new(SERVICE.name, &primary, &read, NonZeroU32::MIN);
        pools.close().await;
        let dependencies = Dependencies {
            probes: database_probes(&pools),
            ..Dependencies::offline().unwrap()
        };
        let app = build_app(dependencies).unwrap();

        let health = TestClient::internal(app.http().internal())
            .get("/health")
            .await;

        assert_eq!(health.status, 503);
        let body = String::from_utf8_lossy(health.bytes());
        assert!(!body.contains("hunter2"), "{body}");
        health.json()["dependencies"].as_array().unwrap().clone()
    }

    fn names(dependencies: &[Value]) -> Vec<&str> {
        dependencies
            .iter()
            .map(|dependency| dependency["name"].as_str().unwrap())
            .collect()
    }

    #[tokio::test]
    async fn equal_urls_make_one_critical_probe_named_postgres() {
        let reported = dependencies_reported(PRIMARY, PRIMARY).await;

        assert_eq!(names(&reported), ["postgres"]);
        assert_eq!(reported[0]["critical"], true);
        assert_eq!(reported[0]["error"], "the pool is closed");
    }

    #[tokio::test]
    async fn different_urls_make_a_critical_probe_for_each_pool() {
        let reported = dependencies_reported(PRIMARY, REPLICA).await;

        assert_eq!(names(&reported), ["postgres", "postgres-read"]);
        for dependency in &reported {
            assert_eq!(dependency["critical"], true, "{dependency}");
            // The adapter's sentence, as the check gives it.
            assert_eq!(dependency["error"], "the pool is closed", "{dependency}");
        }
    }

    #[tokio::test]
    async fn valkey_down_is_an_optional_dependency_that_leaves_readiness_degraded() {
        let url = ValkeyUrl::parse(&format!("redis://127.0.0.1:{}", closed_port())).unwrap();
        let valkey = Valkey::new(&url).unwrap();
        let dependencies = Dependencies {
            probes: vec![valkey_probe(&valkey)],
            ..Dependencies::offline().unwrap()
        };
        let app = build_app(dependencies).unwrap();

        let ready = TestClient::new(app.http()).get("/api/v1/health").await;
        // Within the second that the public request's run is given again.
        let health = TestClient::internal(app.http().internal())
            .get("/health")
            .await;

        assert_eq!(ready.status, 200);
        assert_eq!(ready.json()["data"]["status"], "degraded");
        let reported = health.json()["dependencies"].as_array().unwrap().clone();
        assert_eq!(names(&reported), ["valkey"]);
        assert_eq!(reported[0]["critical"], false);
        assert_eq!(reported[0]["status"], "down");
        // The adapter's sentence: its connection retries the refusal until the command's limit.
        let error = reported[0]["error"].as_str().unwrap();
        assert!(
            ["no answer within 1 second", "the connection was refused"].contains(&error),
            "{error}"
        );
    }

    #[test]
    fn the_document_holds_the_realtime_gateway_and_the_schemas_of_its_frames() {
        let app = build_app(Dependencies::offline().unwrap()).unwrap();

        let document: Value = serde_json::from_str(&app.http().openapi_json().unwrap()).unwrap();

        assert_eq!(document["x-realtime"]["path"], "/api/v1/realtime");
        assert_eq!(
            document["x-realtime"]["errorCodes"],
            serde_json::json!(["RATE_LIMITED"])
        );
        for schema in [
            "RealtimeEvent",
            "ClientFrame",
            "TickEvent",
            "MarketQuote",
            "ResyncEvent",
            "UserEvent",
        ] {
            assert!(
                document["components"]["schemas"][schema].is_object(),
                "{schema} is not in the document"
            );
        }
    }

    #[test]
    fn the_document_holds_the_identity_routes() {
        let app = build_app(Dependencies::offline().unwrap()).unwrap();

        let document: Value = serde_json::from_str(&app.http().openapi_json().unwrap()).unwrap();

        for path in [
            "/api/v1/consent",
            "/api/v1/auth/email/code",
            "/api/v1/auth/email/verify",
            "/api/v1/auth/nonce",
            "/api/v1/auth/apple",
            "/api/v1/auth/google",
            "/api/v1/auth/refresh",
            "/api/v1/auth/sign-out",
            "/api/v1/me",
            "/api/v1/me/consent",
            "/api/v1/auth/passkeys/registration/options",
            "/api/v1/auth/passkeys/registration",
            "/api/v1/auth/passkeys/sign-in/options",
            "/api/v1/auth/passkeys/sign-in",
        ] {
            assert!(
                document["paths"][path].is_object(),
                "{path} is not in the document"
            );
        }
    }

    #[tokio::test]
    async fn offline_an_identity_route_answers_that_its_store_is_unavailable() {
        let app = build_app(Dependencies::offline().unwrap()).unwrap();

        let consent = TestClient::new(app.http()).get("/api/v1/consent").await;

        assert_eq!(consent.status, 503);
        assert_eq!(consent.json()["error"]["code"], "IDENTITY_UNAVAILABLE");
    }

    #[tokio::test]
    async fn offline_the_association_files_name_no_app() {
        let app = build_app(Dependencies::offline().unwrap()).unwrap();
        let client = TestClient::new(app.http());

        let apple = client.get("/.well-known/apple-app-site-association").await;
        let android = client.get("/.well-known/assetlinks.json").await;

        assert_eq!(apple.status, 200);
        assert_eq!(apple.json(), json!({ "webcredentials": { "apps": [] } }));
        assert_eq!(android.status, 200);
        assert_eq!(android.json(), json!([]));
    }

    #[tokio::test]
    async fn the_association_files_name_the_apps_the_dependencies_hand_in() {
        let dependencies = Dependencies {
            association_files: AssociationFiles::new(
                ["ABCDE12345.co.barras.app"],
                [("co.barras.app", [0x6d; 32])],
            ),
            ..Dependencies::offline().unwrap()
        };
        let app = build_app(dependencies).unwrap();
        let client = TestClient::new(app.http());

        let apple = client.get(AssociationFiles::APPLE_PATH).await;
        let android = client.get(AssociationFiles::ANDROID_PATH).await;

        assert_eq!(
            apple.json()["webcredentials"]["apps"],
            json!(["ABCDE12345.co.barras.app"])
        );
        let target = &android.json()[0]["target"];
        assert_eq!(target["package_name"], "co.barras.app");
        assert_eq!(
            target["sha256_cert_fingerprints"],
            json!([vec!["6D"; 32].join(":")])
        );
    }

    #[tokio::test]
    async fn the_internal_port_renders_the_metrics_of_every_part_beside_the_http_ones() {
        let app = build_app(Dependencies::offline().unwrap()).unwrap();

        let metrics = TestClient::internal(app.http().internal())
            .get("/metrics")
            .await;

        assert_eq!(metrics.status, 200);
        let text = String::from_utf8_lossy(metrics.bytes());
        assert!(text.contains("\nrealtime_connections_open 0\n"), "{text}");
        for event in SecurityEvent::ALL {
            let none = format!("\nsecurity_events_total{{event=\"{event}\"}} 0\n");
            assert!(text.contains(&none), "{text}");
        }
        assert!(text.contains("\nbarras_build_info{"), "{text}");
    }

    #[tokio::test]
    async fn without_valkey_the_gateway_closes_a_socket_with_1013_and_stops_when_told() {
        let app = build_app(Dependencies::offline().unwrap()).unwrap();
        let public = bind("public", ANY_PORT).await.unwrap();
        let internal = bind("internal", ANY_PORT).await.unwrap();
        let url = format!("ws://{}/api/v1/realtime", public.local_addr().unwrap());
        let (stop, stopped) = oneshot::channel::<()>();
        let serving = tokio::spawn(serve(app, public, internal, async move {
            let _ = stopped.await;
        }));

        let mut client = WebSocketClient::connect(&url).await;
        let close = client.next_close(Duration::from_secs(10)).await;
        stop.send(()).unwrap();
        let served = serving.await.unwrap();

        assert_eq!(close.code, 1013);
        assert!(served.is_ok(), "{served:?}");
    }

    /// A limit on connections that refuses every one, which may try again in 7 seconds.
    struct RefuseEveryConnection;

    #[async_trait]
    impl ConnectLimiter for RefuseEveryConnection {
        async fn check(&self, _peer: IpAddr) -> Result<ConnectDecision, PortError> {
            Ok(ConnectDecision::Limited {
                retry_after: Duration::from_secs(7),
            })
        }
    }

    #[tokio::test]
    async fn a_connect_limiter_handed_in_decides_each_upgrade_in_place_of_the_wirings_own() {
        // The wiring's own, without Valkey, would let the first 30 upgrades of an address in.
        let dependencies = Dependencies {
            connect_limiter: Some(Arc::new(RefuseEveryConnection)),
            ..Dependencies::offline().unwrap()
        };
        let app = build_app(dependencies).unwrap();
        let public = bind("public", ANY_PORT).await.unwrap();
        let internal = bind("internal", ANY_PORT).await.unwrap();
        let url = format!("ws://{}/api/v1/realtime", public.local_addr().unwrap());
        let (stop, stopped) = oneshot::channel::<()>();
        let serving = tokio::spawn(serve(app, public, internal, async move {
            let _ = stopped.await;
        }));

        let first = WebSocketClient::try_connect(&url).await;
        stop.send(()).unwrap();
        let served = serving.await.unwrap();

        let Err(ConnectError::Refused(refusal)) = first else {
            panic!("the first upgrade was not refused");
        };
        assert_eq!(refusal.status, 429);
        assert_eq!(refusal.header("retry-after"), Some("7"));
        assert!(served.is_ok(), "{served:?}");
    }

    #[test]
    fn a_failure_whose_cause_names_no_step_names_it_and_keeps_the_cause() {
        let signal = RunError::Signal(io::Error::from(io::ErrorKind::PermissionDenied));
        let document = RunError::Document(serde_json::from_str::<u8>("x").unwrap_err());
        let valkey = RunError::Valkey(ValkeyError::NoAnswerInTime);
        let gateway = RunError::Gateway("the registry holds the metrics already".into());
        let identity = RunError::Identity("a scope is 1 to 32 letters".into());
        let billing = RunError::Billing("a scope is 1 to 32 letters".into());
        let capital = RunError::Capital("a scope is 1 to 32 letters".into());
        let mail = RunError::Mail("the sender is not an email address".into());
        let key_sets = RunError::KeySets("the system's roots could not be read".into());

        assert_eq!(
            signal.to_string(),
            "SIGTERM and SIGINT could not be listened for"
        );
        assert!(signal.source().unwrap().is::<io::Error>());
        assert_eq!(
            document.to_string(),
            "the OpenAPI document could not be written as JSON"
        );
        assert!(document.source().unwrap().is::<serde_json::Error>());
        assert_eq!(billing.to_string(), "billing could not be switched on");
        assert!(billing.source().is_some());
        assert_eq!(valkey.to_string(), "the Valkey client could not be built");
        assert!(valkey.source().unwrap().is::<ValkeyError>());
        assert_eq!(
            gateway.to_string(),
            "the realtime gateway could not be wired"
        );
        assert_eq!(
            gateway.source().unwrap().to_string(),
            "the registry holds the metrics already"
        );
        assert_eq!(identity.to_string(), "identity could not be wired");
        assert_eq!(
            identity.source().unwrap().to_string(),
            "a scope is 1 to 32 letters"
        );
        assert_eq!(capital.to_string(), "capital could not be wired");
        assert_eq!(
            capital.source().unwrap().to_string(),
            "a scope is 1 to 32 letters"
        );
        assert_eq!(
            mail.to_string(),
            "the mail server's client could not be built"
        );
        assert_eq!(
            mail.source().unwrap().to_string(),
            "the sender is not an email address"
        );
        assert_eq!(
            key_sets.to_string(),
            "the key sets' clients could not be built"
        );
        assert_eq!(
            key_sets.source().unwrap().to_string(),
            "the system's roots could not be read"
        );
    }

    #[test]
    fn a_failure_whose_error_names_the_step_reads_as_that_error_sources_included() {
        use barras_bootstrap::{AppEnv, LogLevel};

        // Whichever call comes second fails: a process has one global subscriber.
        let _first = init_logging(AppEnv::Local, LogLevel::Error);
        let logs = init_logging(AppEnv::Local, LogLevel::Error).unwrap_err();
        let (text, cause) = (logs.to_string(), logs.source().unwrap().to_string());

        let failure = RunError::Logs(logs);

        assert_eq!(failure.to_string(), text);
        assert_eq!(failure.source().unwrap().to_string(), cause);
    }

    /// What the tests of the app's tasks share: letting the other tasks run, and reading what
    /// they log.
    pub(crate) mod support {
        use std::future::Future;
        use std::io::{self, Write};
        use std::sync::{Arc, Mutex, PoisonError};

        use serde_json::Value;
        use tracing_subscriber::fmt::MakeWriter;

        /// Lets every task of the current-thread runtime run until it waits.
        pub(crate) async fn settle() {
            for _ in 0..100 {
                tokio::task::yield_now().await;
            }
        }

        #[derive(Clone, Default)]
        struct Capture(Arc<Mutex<Vec<u8>>>);

        impl Write for Capture {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                self.0
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .extend_from_slice(bytes);
                Ok(bytes.len())
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        impl<'writer> MakeWriter<'writer> for Capture {
            type Writer = Self;

            fn make_writer(&'writer self) -> Self::Writer {
                self.clone()
            }
        }

        /// What `future` gives, and the raw text and the parsed lines logged meanwhile in JSON. The
        /// subscriber is the default of this thread alone, which on the current-thread runtime is
        /// where the tasks it spawns run too.
        pub(crate) async fn logged<T>(future: impl Future<Output = T>) -> (T, String, Vec<Value>) {
            let capture = Capture::default();
            let output = {
                let _default = tracing::subscriber::set_default(
                    tracing_subscriber::fmt()
                        .json()
                        .with_writer(capture.clone())
                        .finish(),
                );
                future.await
            };
            let text = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
            let lines = text
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            (output, text, lines)
        }
    }
}
