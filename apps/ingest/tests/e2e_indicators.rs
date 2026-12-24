//! The jobs of the official figures and of the banks' rates, `indicators_oecd` and `bank_rates`,
//! each run in process against a Postgres container, a recorded source and a fixed clock (BAR-39
//! plan, task 4): what each writes, what a second run corrects, and the code each fails with. The
//! runner's part, the lock, the record and the retries, is the sample job's tests'.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

mod support;

use std::num::NonZeroU32;
use std::sync::Arc;

use barras_adapter_jobs::Job as _;
use barras_adapter_postgres::{
    BankRateRepository, DatabaseUrl, ObservationRepository, Pools, migrate,
};
use barras_adapter_providers::{
    BankRatesProvider, ClientSettings, OecdProvider, ProviderMetrics, SourceUrl, UserAgent,
};
use barras_ingest::Dependencies;
use barras_ingest::indicators::{BankRates, OfficialFigures};
use barras_kernel::FixedClock;
use barras_testkit::{PostgresContainer, RecordedSource};
use time::OffsetDateTime;
use time::macros::datetime;
use tokio_util::sync::CancellationToken;

use crate::support::logged;

/// The recordings of the providers' contract tests, read where those keep them.
const CAPTURED: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/adapters/providers/tests/fixtures"
);

/// The recordings written by hand, for the cases those cannot serve.
const WRITTEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

/// The day of the recordings, at 08:00 in Bogotá.
const NOW: OffsetDateTime = datetime!(2026-12-23 13:00 UTC);

/// A database of the test's own, with every migration applied, and what the providers take.
struct Fixture {
    database: PostgresContainer,
    pools: Pools,
    metrics: ProviderMetrics,
    user_agent: UserAgent,
}

impl Fixture {
    async fn start() -> Self {
        let database = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(database.url()).unwrap();
        migrate(&url).await.unwrap();
        let pools = Pools::new("e2e_indicators", &url, &url, NonZeroU32::new(2).unwrap());
        let dependencies = Dependencies::new(pools.clone()).unwrap();
        Self {
            database,
            pools,
            metrics: ProviderMetrics::register(dependencies.metrics.registry()).unwrap(),
            user_agent: UserAgent::new("barras-ingest", env!("CARGO_PKG_VERSION")).unwrap(),
        }
    }

    fn official_figures(&self, source: &RecordedSource) -> OfficialFigures {
        let base = SourceUrl::parse(&format!("{}/public/rest/data", source.url())).unwrap();
        let settings = ClientSettings::default();
        let oecd = OecdProvider::new(&base, &self.user_agent, settings, &self.metrics).unwrap();
        OfficialFigures::new(
            Arc::new(oecd),
            Arc::new(ObservationRepository::new(&self.pools)),
            Arc::new(FixedClock::new(NOW)),
        )
    }

    fn bank_rates(&self, source: &RecordedSource) -> BankRates {
        let dataset = format!("{}/resource/axk9-g2nh.json", source.url());
        let dataset = SourceUrl::parse(&dataset).unwrap();
        let settings = ClientSettings::default();
        let dataset =
            BankRatesProvider::new(&dataset, &self.user_agent, settings, &self.metrics).unwrap();
        BankRates::new(
            Arc::new(dataset),
            Arc::new(BankRateRepository::new(&self.pools)),
            Arc::new(FixedClock::new(NOW)),
        )
    }

    /// Every month kept, one a line.
    fn months(&self) -> String {
        self.database.psql(
            "SELECT series_code, period, round(value, 2) FROM barras.indicator_observations \
             ORDER BY series_code, period",
        )
    }
}

async fn source(folder: &str, recording: &str) -> RecordedSource {
    RecordedSource::start(format!("{folder}/{recording}")).await
}

#[tokio::test]
async fn the_figures_are_kept_since_2010_then_corrected_though_the_other_series_fails() {
    let fixture = Fixture::start().await;

    let first = source(CAPTURED, "oecd/success.json").await;
    let job = fixture.official_figures(&first);
    job.run(CancellationToken::new()).await.unwrap();

    let kept = fixture.months();
    assert_eq!(kept.lines().count(), 10, "{kept}");
    assert!(kept.contains("inflation|2026-11-01|6.62"), "{kept}");
    assert!(kept.contains("unemployment|2026-10-01|8.39"), "{kept}");

    // The next run asks for the whole history again: a correction, and a series the source refuses.
    let second = source(WRITTEN, "oecd/corrected_then_no_data.json").await;
    let job = fixture.official_figures(&second);
    let (run, lines) = logged(job.run(CancellationToken::new())).await;

    assert_eq!(run.unwrap_err().code(), "INDICATORS_FAILED");
    let corrected = kept.replace("2026-11-01|6.62", "2026-11-01|6.70");
    assert_eq!(fixture.months(), corrected);
    let warnings: Vec<_> = lines
        .iter()
        .filter(|line| line["level"] == "WARN")
        .collect();
    let [warning] = warnings[..] else {
        panic!("one warning: {lines:?}")
    };
    assert_eq!(warning["fields"]["series"], "unemployment");
    assert_eq!(warning["fields"]["code"], "INDICATORS_FAILED");
}

#[tokio::test]
async fn the_rates_of_the_banks_last_cuts_are_kept() {
    let fixture = Fixture::start().await;
    let source = source(CAPTURED, "bank_rates/success.json").await;

    let job = fixture.bank_rates(&source);
    let (run, lines) = logged(job.run(CancellationToken::new())).await;
    run.unwrap();

    // The recording holds four of the nine banks the provider reads.
    let missing = lines.iter().find(|line| line["level"] == "WARN").unwrap();
    assert_eq!(missing["fields"]["code"], "BANK_MISSING");
    assert_eq!(
        missing["fields"]["institutions"],
        "davivienda,banco_de_bogota,scotiabank_colpatria,lulo_bank,rappipay"
    );
    let kept = fixture.database.psql(
        "SELECT institution, product, count(*), max(cut_date) FROM barras.bank_rates \
         GROUP BY institution, product ORDER BY institution, product",
    );
    assert_eq!(
        kept,
        "bancolombia|cdt|13|2026-12-21\n\
         bancolombia|savings|2|2026-12-21\n\
         bbva|cdt|11|2026-12-21\n\
         bbva|savings|2|2026-12-21\n\
         nequi|savings|2|2026-12-21\n\
         nu|cdt|10|2026-12-21\n\
         nu|savings|2|2026-12-21"
    );
}

#[tokio::test]
async fn bank_rates_that_do_not_come_fail_the_run_and_write_nothing() {
    let fixture = Fixture::start().await;
    let source = source(CAPTURED, "bank_rates/no_data.json").await;

    let job = fixture.bank_rates(&source);
    let (run, _) = logged(job.run(CancellationToken::new())).await;

    assert_eq!(run.unwrap_err().code(), "BANK_RATES_FAILED");
    let rows = "SELECT count(*) FROM barras.bank_rates";
    assert_eq!(fixture.database.psql(rows), "0");
}
