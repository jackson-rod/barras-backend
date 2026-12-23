//! The ranking of the trends (BAR-38 plan R9), at the size of the catalog, 50 instruments, and at
//! ten times it, each with its 30 days. It is here since a module crate takes no criterion.
//! `cargo bench -p barras-ingest --bench trend_scores` runs it, in a few seconds.
#![allow(clippy::unwrap_used)] // a benchmark: a sample it cannot make must stop it

use std::hint::black_box;
use std::time::Duration;

use barras_kernel::InstrumentId;
use barras_markets::domain::market_change::MarketChange;
use barras_markets::domain::market_number::MarketNumber;
use barras_markets::domain::symbol::Symbol;
use barras_markets::domain::trend::{self, TrendActivity, TrendSignals};
use criterion::{BatchSize, BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use time::OffsetDateTime;

/// The signals of the `n`-th instrument, made up: spread out, with ties among the headlines.
fn signals(n: u32) -> TrendSignals {
    let number = |text: String| MarketNumber::parse(&text).unwrap();
    let spread = n * 7_919 % 1_000;
    let change = format!("{}.{:02}", i64::from(spread % 40) - 20, spread % 100);
    TrendSignals {
        activity: TrendActivity {
            instrument: InstrumentId::generate(),
            symbol: Symbol::new(&format!("C{n}-USD")).unwrap(),
            change_24h: MarketChange::new(change.parse().unwrap()).unwrap(),
            volume_24h: number(format!("{}.93797319", 1_000 + spread)),
            quote_volume_24h: number(format!("{}.25", 90_000 + spread)),
            daily_volumes: (0..30)
                .map(|day| number(format!("{}.12345678", 900 + spread + day)))
                .collect(),
        },
        headlines: spread % 4,
    }
}

fn trend_scores(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("trends");
    for instruments in [50, 500] {
        let given: Vec<_> = (0..instruments).map(signals).collect();
        group.throughput(Throughput::Elements(u64::from(instruments)));
        group.bench_function(BenchmarkId::new("score", instruments), |bencher| {
            bencher.iter_batched(
                || given.clone(),
                |given| trend::score(black_box(given), OffsetDateTime::UNIX_EPOCH),
                BatchSize::SmallInput,
            );
        });
    }
    group.finish();
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(3));
    targets = trend_scores
}
criterion_main!(benches);
