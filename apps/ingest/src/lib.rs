//! `barras-ingest`: the feed connections and the scheduled jobs (BAR-6), and the internal port
//! that reports on them. This is the composition root; `main.rs` only hands it the command line,
//! so the tests reach the same code as the binary.
//!
//! The jobs run on the runner of `barras-adapter-jobs`, whose ports are bridged to the Postgres
//! adapter's locks and runs. The binary runs one job of its own, which prunes the old runs (BAR-6
//! spec §3.5); the jobs of the rates, `fx_trm` and `fx_pairs` (BAR-21 plan S9), the one of the
//! capital snapshots, `capital_snapshots` (BAR-25 plan S6), the one that warns and deletes
//! accounts, `purge_accounts` (BAR-112 plan S6), the one that deletes the push tokens of the
//! sessions ended, `prune_device_tokens` (BAR-31 plan S10), the one that erases the drafts no one
//! confirmed, `expire_drafts` (BAR-49 plan R7), the one that records what repeats every month,
//! `record_repetitions` (BAR-115 plan R5), billing's, `renew_subscriptions`,
//! `remove_billing_customers` and `prune_billing_notices` (BAR-54 plan, task 7), the one that fires the
//! price alerts, `check_price_alerts`, and the one that reads the receipts of the notifications,
//! `read_push_receipts` (BAR-57 plan R6, R11), those of the bars, `market_bars` and
//! `prune_market_bars`, the one of the trends, `trend_scores` (BAR-38 plan, task 4), the one of the
//! headlines, `news_el_espectador` (BAR-37 plan, task 5), those of the official figures,
//! `indicators_oecd`, and of the banks' rates, `bank_rates` (BAR-39 plan, task 4), and the feed of
//! the live quotes, `bitstamp_market` (BAR-34 plan R14), are those [`run`] hands in through
//! [`Dependencies`], as a test hands in its own. The feed and `market_bars` run only while
//! `INGEST_SOURCES` names `bitstamp`, `news_el_espectador` while it names `el_espectador`, and
//! `indicators_oecd` while it names `oecd`; `renew_subscriptions` and `remove_billing_customers`
//! only while RevenueCat is configured, and `check_price_alerts` and `read_push_receipts` only while
//! Expo is.

// Taken for its features, not code; named so that cargo never reports it as an unused dependency.
use workspace_hack as _;

pub mod cli;
mod config;
mod day_closes;
mod deletion_mail;
mod deletion_trail;
pub mod device_tokens;
pub mod drafts;
pub mod indicators;
pub mod market_bars;
pub mod market_feed;
mod market_log;
pub mod market_source;
pub mod news;
mod notify;
pub mod price_alerts;
mod pruning;
pub mod purge;
pub mod push_receipts;
pub mod quote_publisher;
pub mod rates;
pub mod repetitions;
mod runner;
pub mod snapshots;
pub mod subscriptions;
pub mod trend_publisher;
pub mod trends;

use std::error::Error;
use std::fmt;
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use barras_adapter_http::{
    Criticality, HealthProbe, InternalApp, Listener, Metrics, MetricsError, ServeError,
    ServiceInfo, bind, serve_internal,
};
use barras_adapter_jobs::{Feed, Job, Runner, RunnerError};
use barras_adapter_postgres::{
    BankRateRepository, CapitalDraftRepository, CapitalRepetitionRepository,
    CapitalSnapshotRepository, DeviceTokenRepository, HeadlineRepository, IngestRuns,
    MarketsBarRepository, MarketsInstrumentRepository, MarketsQuoteRepository,
    MarketsTrendRepository, ObservationRepository, Pools, PushTicketRepository, RateRepository,
};
use barras_adapter_providers::{
    BankRatesProvider, BitstampRest, BitstampStream, BuildError, ClientSettings,
    ElEspectadorProvider, ExpoPushSender, OecdProvider, ProviderMetrics, RevenueCat, SmtpMailer,
    SmtpSettings, SourceUrl, StreamSettings, UserAgent,
};
use barras_adapter_redis::{Valkey, ValkeyError};
use barras_bootstrap::{LoggingError, ShutdownSignal, init_logging, install_panic_hook};
use barras_identity::domain::session::SessionLifetimes;
use barras_kernel::SystemClock;
use tokio_util::sync::CancellationToken;

use crate::device_tokens::PrunePushTokens;
use crate::drafts::ExpireDrafts;
use crate::indicators::{BankRates, OfficialFigures};
use crate::market_bars::{KeepMarketBars, PruneMarketBars};
use crate::market_feed::{BitstampMarket, FeedPorts, FeedSettings};
use crate::market_source::BitstampSource;
use crate::news::ElEspectadorNews;
use crate::price_alerts::{CheckAlerts, PUSH_CLIENT};
use crate::pruning::PruneIngestRuns;
use crate::purge::PurgeAccounts;
use crate::push_receipts::ReadReceipts;
use crate::quote_publisher::ValkeyQuotePublisher;
use crate::repetitions::RecordRepetitions;
use crate::snapshots::CapitalSnapshots;
use crate::subscriptions::{
    PACE, PruneBillingNotices, RemoveBillingCustomers, RenewSubscriptionsJob,
};
use crate::trend_publisher::ValkeyTrendPublisher;
use crate::trends::TrendScores;

pub use config::{
    ApiUrlValue, BillingConfig, DatabaseUrlValue, EmailFromValue, IngestConfig, MarketDataSource,
    PushConfig, SmtpUrlValue, SourceUrlValue, SourcesValue, StreamUrlValue, ValkeyUrlValue,
};
pub use notify::NotifyConfig;

/// The binary as it names itself in its metrics, on its internal port and to Postgres.
const SERVICE: ServiceInfo = ServiceInfo {
    name: "barras-ingest",
    version: env!("CARGO_PKG_VERSION"),
};

// The 10 seconds the binary has after SIGTERM or Ctrl-C (ADR-0029), shared out. The runs get 6
// to end once cancelled; the runner then waits at most 2 more for the interrupted ones to be
// recorded and their locks released, each release bounded on its own. The drain of the internal
// port and the runner's stop get 9 in all, and the pool closes in the last one.

/// The time a run gets to end once the shutdown cancels it.
const RUNS_GRACE: Duration = Duration::from_secs(6);

/// The most the drain of the internal port and the runner's stop take together, from the signal.
const STOP_LIMIT: Duration = Duration::from_secs(9);

/// The most the pool takes to close: a connection a stuck task still holds would keep it open.
const CLOSE_LIMIT: Duration = Duration::from_secs(1);

/// What the wiring takes from outside the app: the registry its metrics go to, the database the
/// jobs keep their locks and their runs in, the Valkey it reports on, and the jobs and the feeds it
/// runs besides its own.
pub struct Dependencies {
    pub metrics: Metrics,
    /// The pool of the jobs' database, built without connecting, so that the binary serves while
    /// Postgres is down, its readiness answering 503 (BAR-6 spec §4.5).
    pub pools: Pools,
    /// The Valkey the ticks go to, built without connecting, for its probe: `None` in a test that
    /// needs none.
    pub valkey: Option<Valkey>,
    /// The jobs the runner runs besides the one that prunes the old runs: in the binary, those of
    /// the rates, the three of billing, the two that ask Expo, the one of the capital snapshots, the one that warns and deletes accounts, the
    /// one that deletes the push tokens of the sessions ended, those of the bars, the one of the
    /// trends, the one of the headlines, and those of the official figures and of the banks' rates, which [`run`] wires; a test hands in its own.
    pub jobs: Vec<Arc<dyn Job>>,
    /// The feeds the runner keeps connected: in the binary, the one of the live quotes, unless its
    /// source is switched off.
    pub feeds: Vec<Arc<dyn Feed>>,
}

impl Dependencies {
    /// Metrics of their own, the jobs' database, no Valkey, and no job nor feed yet: the binary adds its own
    /// to each field, a test its own.
    pub fn new(pools: Pools) -> Result<Self, MetricsError> {
        Ok(Self {
            metrics: Metrics::new(SERVICE)?,
            pools,
            valkey: None,
            jobs: Vec::new(),
            feeds: Vec::new(),
        })
    }
}

/// The application, as [`build_app`] wires it: the internal port's app, and the runner, which
/// [`serve`] starts beside it.
pub struct App {
    internal: InternalApp,
    runner: Runner,
}

impl App {
    /// The internal port: the health of the database, and the metrics, the runner's among them.
    pub fn internal(&self) -> &InternalApp {
        &self.internal
    }
}

/// The one function that wires the application: the runner, its ports bridged to the Postgres
/// adapter, with the job that prunes the old runs, and the jobs and the feeds handed in; the probes of the
/// database and of Valkey; and the internal app, which reports them and renders the runner's
/// metrics beside its own. Refused when two of them share a name, or a name or a schedule is not valid.
pub fn build_app(dependencies: Dependencies) -> Result<App, RunError> {
    let Dependencies {
        metrics,
        pools,
        valkey,
        jobs,
        feeds,
    } = dependencies;
    let pruning: Arc<dyn Job> = Arc::new(PruneIngestRuns::new(IngestRuns::new(&pools)));
    let jobs = std::iter::once(pruning).chain(jobs).collect();
    let runner = Runner::new(runner::ports(&pools), jobs, feeds, metrics.registry())
        .map_err(RunError::Runner)?
        .with_grace(RUNS_GRACE);
    let probes = std::iter::once(database_probe(&pools))
        .chain(valkey.as_ref().map(valkey_probe))
        .collect();
    let internal = InternalApp::new(metrics, probes);
    Ok(App { internal, runner })
}

/// Starts the logs, then runs the jobs and serves the internal port until SIGTERM or Ctrl-C, and
/// returns once the requests in flight are answered, the runs stopped and the database pool
/// closed: within 10 seconds of the signal.
pub async fn run(config: IngestConfig) -> Result<(), RunError> {
    init_logging(config.env, config.log_level).map_err(RunError::Logs)?;
    install_panic_hook();
    // Inside the runtime, since the pool starts a task on it, and without connecting: a database
    // that is down at start leaves the binary unready, not stopped (BAR-6 spec §4.5). One URL, so
    // one pool, for the writes and the reads.
    let database_url = config.database_url.expose().get();
    let pools = Pools::new(
        SERVICE.name,
        database_url,
        database_url,
        config.database_pool_size,
    );
    let mut dependencies = Dependencies::new(pools.clone()).map_err(RunError::Metrics)?;
    // Without connecting too: with Valkey down the binary is degraded, and its jobs run.
    let valkey = Valkey::new(config.valkey_url.expose().get()).map_err(RunError::Valkey)?;
    let work = binary_work(&config, &pools, &valkey, &dependencies.metrics)
        .map_err(RunError::Providers)?;
    dependencies.valkey = Some(valkey);
    dependencies.jobs = work.jobs;
    dependencies.feeds = work.feeds;
    let served = listen(dependencies, config.internal_bind_addr).await;
    // Whatever ended the serving, so that Postgres sees each connection end rather than the
    // process vanish from under it.
    if tokio::time::timeout(CLOSE_LIMIT, pools.close())
        .await
        .is_err()
    {
        tracing::warn!(
            waited_seconds = CLOSE_LIMIT.as_secs(),
            "stopped waiting for the database pool to close"
        );
    }
    served?;
    tracing::info!("stopped");
    Ok(())
}

/// What the binary runs besides the job that prunes the old runs.
struct Work {
    jobs: Vec<Arc<dyn Job>>,
    feeds: Vec<Arc<dyn Feed>>,
}

/// The jobs the binary hands in, each on the system's clock and its repository on the pools: the
/// rates' (BAR-21 plan S9), the capital snapshots' (BAR-25 plan S6), the one that warns and
/// deletes accounts, through the mail server of `INGEST_SMTP_URL` (BAR-112 plan S6), the one that
/// deletes the push tokens of the sessions ended, a session judged live by identity's lifetimes
/// (BAR-31 plan S4, S10), the one that erases the drafts no one confirmed (BAR-49 plan R7), the one
/// that records what repeats every month (BAR-115 plan R5), those of billing, of which two need
/// RevenueCat's configuration (BAR-54 plan, task 7), the two that need Expo's (BAR-57 plan R12), those of the bars, the one of the trends (BAR-38 plan, task 4), the one
/// of the headlines (BAR-37 plan, task 5), and those of the official figures and of the banks' rates
/// (BAR-39 plan, task 4); and its feed (BAR-34 plan R14). The providers' metrics, the sources' and the mail server's, `smtp`,
/// are registered here, once, in the app's registry, which refuses a second registration.
fn binary_work(
    config: &IngestConfig,
    pools: &Pools,
    valkey: &Valkey,
    metrics: &Metrics,
) -> Result<Work, Box<dyn Error + Send + Sync>> {
    let provider_metrics = ProviderMetrics::register(metrics.registry())?;
    let user_agent = UserAgent::new(SERVICE.name, SERVICE.version)?;
    let mut jobs = rates::jobs(
        config.trm_url.get(),
        config.fx_pairs_url.get(),
        &user_agent,
        &provider_metrics,
        Arc::new(RateRepository::new(pools)),
        Arc::new(SystemClock),
    )?;
    let bars = Arc::new(MarketsBarRepository::new(pools));
    jobs.push(Arc::new(CapitalSnapshots::new(
        Arc::new(CapitalSnapshotRepository::new(pools)),
        bars.clone(),
        Arc::new(SystemClock),
    )));
    let mailer = SmtpMailer::new(
        config.smtp_url.expose().get(),
        config.email_from.get().as_str(),
        SmtpSettings::default(),
        &provider_metrics,
    )?;
    jobs.push(Arc::new(PurgeAccounts::new(
        pools,
        mailer,
        Arc::new(SystemClock),
    )));
    jobs.push(Arc::new(PrunePushTokens::new(
        Arc::new(DeviceTokenRepository::new(
            pools,
            SessionLifetimes::STANDARD,
        )),
        Arc::new(PushTicketRepository::new(pools)),
        Arc::new(SystemClock),
    )));
    jobs.push(Arc::new(ExpireDrafts::new(
        Arc::new(CapitalDraftRepository::new(pools)),
        Arc::new(SystemClock),
    )));
    jobs.push(Arc::new(RecordRepetitions::new(
        Arc::new(CapitalRepetitionRepository::new(pools)),
        Arc::new(SystemClock),
    )));
    jobs.push(Arc::new(PruneBillingNotices::new(
        pools,
        Arc::new(SystemClock),
    )));
    match &config.billing {
        Some(billing) => {
            let revenuecat = Arc::new(revenuecat(billing, &user_agent, &provider_metrics)?);
            jobs.push(Arc::new(RenewSubscriptionsJob::new(
                pools,
                revenuecat.clone(),
                config.test_purchases.get(),
                Arc::new(SystemClock),
            )));
            jobs.push(Arc::new(RemoveBillingCustomers::new(
                pools,
                revenuecat,
                Arc::new(SystemClock),
            )));
        }
        None => tracing::info!("billing is off: RevenueCat is not configured"),
    }
    match &config.push {
        Some(push) => {
            let expo = |settings| {
                ExpoPushSender::new(
                    push.url.get(),
                    push.access_token.expose().clone(),
                    &user_agent,
                    settings,
                    &provider_metrics,
                )
            };
            jobs.push(Arc::new(CheckAlerts::new(
                pools,
                Arc::new(expo(PUSH_CLIENT)?),
                Arc::new(SystemClock),
            )));
            jobs.push(Arc::new(ReadReceipts::new(
                pools,
                Arc::new(expo(ClientSettings::default())?),
                Arc::new(SystemClock),
            )));
        }
        None => tracing::info!("push notifications are off: Expo is not configured"),
    }
    let trends = Arc::new(MarketsTrendRepository::new(pools));
    let headlines = Arc::new(HeadlineRepository::new(pools));
    let bank_rates = Arc::new(BankRateRepository::new(pools));
    jobs.push(Arc::new(PruneMarketBars::new(
        bars.clone(),
        trends.clone(),
        bank_rates.clone(),
        Arc::new(SystemClock),
    )));
    let dataset = BankRatesProvider::new(
        config.bank_rates_url.get(),
        &user_agent,
        ClientSettings::default(),
        &provider_metrics,
    )?;
    jobs.push(Arc::new(BankRates::new(
        Arc::new(dataset),
        bank_rates,
        Arc::new(SystemClock),
    )));
    jobs.push(Arc::new(TrendScores::new(
        trends,
        headlines.clone(),
        Arc::new(ValkeyTrendPublisher::new(valkey.clone())),
        Arc::new(SystemClock),
    )));
    let mut feeds: Vec<Arc<dyn Feed>> = Vec::new();
    if config.sources.includes(MarketDataSource::Bitstamp) {
        let instruments = Arc::new(MarketsInstrumentRepository::new(pools));
        // A client each, so that a first fill of a thousand requests holds up no minute of the
        // feed's (BAR-34 plan S8).
        jobs.push(Arc::new(KeepMarketBars::new(
            instruments.clone(),
            Arc::new(bitstamp(config, &user_agent, &provider_metrics)?),
            bars.clone(),
            Arc::new(SystemClock),
        )));
        let ports = FeedPorts {
            instruments,
            source: Arc::new(bitstamp(config, &user_agent, &provider_metrics)?),
            publisher: Arc::new(ValkeyQuotePublisher::new(valkey.clone())),
            quotes: Arc::new(MarketsQuoteRepository::new(pools)),
            bars,
            clock: Arc::new(SystemClock),
        };
        feeds.push(Arc::new(BitstampMarket::new(
            ports,
            FeedSettings::default(),
        )));
    }
    if config.sources.includes(MarketDataSource::ElEspectador) {
        let feed = ElEspectadorProvider::new(
            config.el_espectador_url.get(),
            &user_agent,
            ClientSettings::default(),
            &provider_metrics,
        )?;
        jobs.push(Arc::new(ElEspectadorNews::new(
            Arc::new(feed),
            Arc::new(MarketsInstrumentRepository::new(pools)),
            headlines,
            Arc::new(SystemClock),
        )));
    }
    if config.sources.includes(MarketDataSource::Oecd) {
        let oecd = OecdProvider::new(
            config.oecd_url.get(),
            &user_agent,
            ClientSettings::default(),
            &provider_metrics,
        )?;
        jobs.push(Arc::new(OfficialFigures::new(
            Arc::new(oecd),
            Arc::new(ObservationRepository::new(pools)),
            Arc::new(SystemClock),
        )));
    }
    Ok(Work { jobs, feeds })
}

/// RevenueCat for the jobs, which share one client, so that together they keep one pace.
fn revenuecat(
    config: &BillingConfig,
    user_agent: &UserAgent,
    metrics: &ProviderMetrics,
) -> Result<RevenueCat, Box<dyn Error + Send + Sync>> {
    let revenuecat = RevenueCat::new(
        &SourceUrl::parse(RevenueCat::API)?,
        config.project.get(),
        config.secret_key.expose().as_str().to_owned(),
        user_agent,
        ClientSettings::default(),
        metrics,
    )?;
    Ok(revenuecat.paced(PACE))
}

/// Bitstamp at the two URLs of the configuration, with requests paced on their own.
fn bitstamp(
    config: &IngestConfig,
    user_agent: &UserAgent,
    metrics: &ProviderMetrics,
) -> Result<BitstampSource, BuildError> {
    let rest = config.bitstamp_rest_url.get();
    let stream = config.bitstamp_stream_url.get();
    Ok(BitstampSource::new(
        BitstampRest::new(rest, user_agent, ClientSettings::default(), metrics)?,
        BitstampStream::new(stream, StreamSettings::default(), metrics)?,
    ))
}

/// Wires the app that `dependencies` give, binds the internal address and serves it there until
/// SIGTERM or Ctrl-C, as [`serve`] does.
async fn listen(
    dependencies: Dependencies,
    internal_bind_addr: SocketAddr,
) -> Result<(), RunError> {
    let app = build_app(dependencies)?;
    // Before anything is bound, so that failing to listen for the signals stops the binary at
    // start rather than once it serves.
    let mut signal = ShutdownSignal::install().map_err(RunError::Signal)?;
    let internal = bind("internal", internal_bind_addr)
        .await
        .map_err(RunError::Serve)?;
    let internal_addr = internal.local_addr().map_err(RunError::Serve)?;
    tracing::info!(%internal_addr, "listening");
    let shutdown = async move {
        signal.recv().await;
        tracing::info!("shutting down");
    };
    serve(app, internal, shutdown).await
}

/// Runs the jobs of `app` and serves its internal port on `internal` until `shutdown` resolves.
/// Then the server stops taking connections and answers the requests in flight, and meanwhile
/// the runner stops scheduling and cancels its runs, which have 6 seconds to end: one still
/// going then is recorded as interrupted and its lock released (BAR-6 spec §4.1). It returns
/// once both are done, or 9 seconds after `shutdown` resolved, with a warning. It binds nothing.
pub async fn serve(
    app: App,
    internal: Listener,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<(), RunError> {
    let App {
        internal: internal_app,
        runner,
    } = app;
    let running = runner.start();
    // One shutdown, two drains: the server starts its own when it resolves, and tells the runner.
    let stopping = CancellationToken::new();
    // Dropped as well when the server stops on a failure before the shutdown, which drops this
    // future: the runner stops all the same.
    let told = stopping.clone().drop_guard();
    let shutdown = async move {
        shutdown.await;
        drop(told);
    };
    let runner_stopped = async {
        stopping.cancelled().await;
        running.shutdown().await;
    };
    let both = async {
        let (served, ()) = tokio::join!(
            serve_internal(internal_app, internal, shutdown),
            runner_stopped
        );
        served
    };
    let deadline = async {
        stopping.cancelled().await;
        tokio::time::sleep(STOP_LIMIT).await;
    };
    tokio::select! {
        biased;
        served = both => served.map_err(RunError::Serve),
        () = deadline => {
            // What is left goes with the runtime, and a job's lock with its connection.
            tracing::warn!(
                waited_seconds = STOP_LIMIT.as_secs(),
                "stopped waiting for the internal port and the runner to stop"
            );
            Ok(())
        }
    }
}

/// The probe of the jobs' database, `postgres`: critical, since no job runs without its lock and
/// its record. It answers with the adapter's sentence, which holds no credential.
fn database_probe(pools: &Pools) -> HealthProbe {
    let pools = pools.clone();
    HealthProbe::new("postgres", Criticality::Critical, move || {
        let pools = pools.clone();
        async move {
            pools
                .check_primary()
                .await
                .map_err(|cause| cause.to_string())
        }
    })
}

/// The probe of Valkey, `valkey`: optional, since the jobs run and the quotes are written without
/// it, so the binary is then `degraded` (BAR-34 plan S14). It answers with the adapter's sentence,
/// which holds no credential.
fn valkey_probe(valkey: &Valkey) -> HealthProbe {
    let valkey = valkey.clone();
    HealthProbe::new("valkey", Criticality::Optional, move || {
        let valkey = valkey.clone();
        async move { valkey.check().await.map_err(|cause| cause.to_string()) }
    })
}

/// Why the binary stopped on a failure. Its text says what failed, and its sources say why.
#[derive(Debug)]
pub enum RunError {
    /// The logs could not start, so the failure is in no log.
    Logs(LoggingError),
    Metrics(MetricsError),
    /// The client of Valkey could not be built.
    Valkey(ValkeyError),
    /// The clients of the sources or of the mail server could not be built, or their metrics
    /// registered.
    Providers(Box<dyn Error + Send + Sync>),
    /// The jobs handed to the runner could not be run: a fault of the wiring.
    Runner(RunnerError),
    /// SIGTERM and SIGINT could not be listened for.
    Signal(io::Error),
    /// The listener could not be bound, or stopped serving.
    Serve(ServeError),
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Logs(error) => error.fmt(f),
            Self::Metrics(error) => error.fmt(f),
            Self::Valkey(_) => f.write_str("the Valkey client could not be built"),
            Self::Providers(_) => f.write_str("the providers could not be built"),
            Self::Runner(error) => error.fmt(f),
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
            Self::Providers(error) => Some(error.as_ref()),
            Self::Runner(error) => error.source(),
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
    use barras_adapter_http::testing::{TestClient, fetch};
    use barras_adapter_jobs::{JobError, Schedule};
    use barras_adapter_postgres::DatabaseUrl;
    use barras_adapter_redis::ValkeyUrl;
    use barras_bootstrap::with_sources;
    use tokio::sync::oneshot;

    use super::*;

    /// A database nobody connects to: its pool is closed before anything uses it.
    const DATABASE: &str = "postgres://barras:hunter2-secret@127.0.0.1:5999/barras";

    /// A free port of the loopback interface, which the system picks.
    const ANY_PORT: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);

    /// The pool of a database nobody connects to, closed, so that every use of it fails at once,
    /// without a connection.
    pub(crate) async fn closed_pools() -> Pools {
        let url = DatabaseUrl::parse(DATABASE).unwrap();
        let pools = Pools::new(SERVICE.name, &url, &url, NonZeroU32::MIN);
        pools.close().await;
        pools
    }

    /// A job that never runs here, since its lock cannot be taken on a closed pool.
    struct Named(&'static str);

    #[async_trait]
    impl Job for Named {
        fn name(&self) -> &'static str {
            self.0
        }

        fn schedule(&self) -> Schedule {
            Schedule::Every(Duration::from_secs(60))
        }

        async fn run(&self, _cancel: CancellationToken) -> Result<(), JobError> {
            Ok(())
        }
    }

    /// The app on a closed pool, with `jobs` handed in.
    async fn app_with(jobs: Vec<Arc<dyn Job>>) -> Result<App, RunError> {
        let dependencies = Dependencies {
            jobs,
            ..Dependencies::new(closed_pools().await).unwrap()
        };
        build_app(dependencies)
    }

    #[tokio::test]
    async fn the_internal_port_reports_the_jobs_database_as_the_critical_probe_postgres() {
        let app = app_with(Vec::new()).await.unwrap();

        let health = TestClient::internal(app.internal()).get("/health").await;

        assert_eq!(health.status, 503);
        let body = String::from_utf8_lossy(health.bytes());
        assert!(!body.contains("hunter2"), "{body}");
        let dependencies = health.json()["dependencies"].clone();
        assert_eq!(dependencies.as_array().unwrap().len(), 1, "{dependencies}");
        assert_eq!(dependencies[0]["name"], "postgres");
        assert_eq!(dependencies[0]["critical"], true);
        // The adapter's sentence, as the check gives it.
        assert_eq!(dependencies[0]["error"], "the pool is closed");
    }

    #[tokio::test]
    async fn the_internal_port_reports_valkey_as_the_optional_probe_valkey() {
        let url = format!("redis://127.0.0.1:{}", barras_testkit::closed_port());
        let dependencies = Dependencies {
            valkey: Some(Valkey::new(&ValkeyUrl::parse(&url).unwrap()).unwrap()),
            ..Dependencies::new(closed_pools().await).unwrap()
        };
        let app = build_app(dependencies).unwrap();

        let health = TestClient::internal(app.internal()).get("/health").await;

        let reported = health.json()["dependencies"][1].clone();
        assert_eq!(reported["name"], "valkey");
        assert_eq!(reported["critical"], false);
        assert_eq!(reported["status"], "down");
        // The adapter's sentence: its connection retries the refusal until the command's limit.
        let error = reported["error"].as_str().unwrap();
        assert!(
            ["no answer within 1 second", "the connection was refused"].contains(&error),
            "{error}"
        );
    }

    #[test]
    fn a_valkey_client_that_cannot_be_built_names_the_step_and_keeps_the_cause() {
        let valkey = RunError::Valkey(ValkeyError::NoAnswerInTime);

        assert_eq!(
            with_sources(&valkey),
            "the Valkey client could not be built: Valkey did not answer within 1 second"
        );
    }

    #[tokio::test]
    async fn the_runner_runs_the_pruning_job_and_those_handed_in_its_metrics_on_the_internal_port()
    {
        let app = app_with(vec![Arc::new(Named("sample"))]).await.unwrap();

        let metrics = TestClient::internal(app.internal()).get("/metrics").await;

        assert_eq!(metrics.status, 200);
        let text = String::from_utf8_lossy(metrics.bytes());
        for job in ["prune_ingest_runs", "sample"] {
            let line =
                format!("\ningest_job_runs_total{{job=\"{job}\",outcome=\"succeeded\"}} 0\n");
            assert!(text.contains(&line), "{job}: {text}");
        }
        assert!(text.contains("\nbarras_build_info{"), "{text}");
    }

    #[tokio::test]
    async fn a_job_handed_in_cannot_take_the_name_of_the_pruning_job() {
        let Err(error) = app_with(vec![Arc::new(Named("prune_ingest_runs"))]).await else {
            panic!("two jobs shared a name");
        };

        assert!(
            matches!(
                error,
                RunError::Runner(RunnerError::NameTaken {
                    job: "prune_ingest_runs"
                })
            ),
            "{error:?}"
        );
        assert_eq!(
            with_sources(&error),
            "two jobs are named `prune_ingest_runs`"
        );
    }

    #[tokio::test]
    async fn with_the_database_down_the_app_serves_its_internal_port_and_stops_when_told() {
        let app = app_with(Vec::new()).await.unwrap();
        let internal = bind("internal", ANY_PORT).await.unwrap();
        let internal_addr = internal.local_addr().unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        let serving = tokio::spawn(serve(app, internal, async move {
            let _ = stopped.await;
        }));

        let health = fetch(internal_addr, "/health").await;
        stop.send(()).unwrap();
        let served = tokio::time::timeout(Duration::from_secs(10), serving).await;

        assert_eq!(health.status, 503);
        assert!(matches!(served, Ok(Ok(Ok(())))), "{served:?}");
    }

    #[test]
    fn a_failure_whose_cause_names_no_step_names_it_and_keeps_the_cause() {
        let signal = RunError::Signal(io::Error::other("connection reset"));

        assert_eq!(
            signal.to_string(),
            "SIGTERM and SIGINT could not be listened for"
        );
        assert!(signal.source().unwrap().is::<io::Error>());
        assert_eq!(
            with_sources(&signal),
            "SIGTERM and SIGINT could not be listened for: connection reset"
        );
    }

    #[test]
    fn providers_that_cannot_be_built_name_the_step_and_keep_the_cause() {
        let providers = RunError::Providers("the metrics are registered already".into());

        assert_eq!(
            with_sources(&providers),
            "the providers could not be built: the metrics are registered already"
        );
    }

    #[test]
    fn a_failure_whose_error_names_the_step_reads_as_that_error_sources_included() {
        use barras_bootstrap::{AppEnv, LogLevel};

        // Whichever call comes second fails: a process has one global subscriber.
        let _first = init_logging(AppEnv::Local, LogLevel::Error);
        let logs = init_logging(AppEnv::Local, LogLevel::Error).unwrap_err();
        let whole = with_sources(&logs);

        let failure = RunError::Logs(logs);

        assert_eq!(with_sources(&failure), whole);
    }

    /// What the tests of the jobs share: the lines a run logs, read back as JSON.
    pub(crate) mod support {
        use std::future::Future;
        use std::io::{self, Write};
        use std::sync::{Arc, Mutex, PoisonError};

        use serde_json::Value;
        use tracing_subscriber::fmt::MakeWriter;

        /// Where the subscriber of a test writes its lines.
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
