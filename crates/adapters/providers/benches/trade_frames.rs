//! The reading of a burst of Bitstamp's trades (BAR-34 plan R13): 1,000 frames, each of the 297
//! bytes of the largest that the plan's spike saw. `cargo bench -p barras-adapter-providers --bench
//! trade_frames` runs it, in a few seconds.
#![allow(clippy::unwrap_used)] // a benchmark: a frame it cannot read must stop it

use std::hint::black_box;
use std::time::Duration;

use barras_adapter_providers::BitstampFrame;
use criterion::{Criterion, Throughput, criterion_group, criterion_main};

const FRAMES: u32 = 1_000;
const FRAME_BYTES: usize = 297;

/// A trade's frame in the source's own shape and order, made up; `number` tells one from another.
fn frame(number: u32) -> String {
    let frame = format!(
        r#"{{"data":{{"id":710{number:06},"timestamp":"1797911471","amount":1116.93797319,"amount_str":"1116.93797319","price":4.35971,"price_str":"4.35971","type":0,"microtimestamp":"1797911471{number:06}","buy_order_id":2085177329979392,"sell_order_id":2085177278431233}},"channel":"live_trades_uniusd","event":"trade"}}"#
    );
    assert_eq!(frame.len(), FRAME_BYTES);
    frame
}

fn trade_frames(criterion: &mut Criterion) {
    let frames: Vec<String> = (0..FRAMES).map(frame).collect();
    let mut group = criterion.benchmark_group("bitstamp");
    group.throughput(Throughput::Elements(u64::from(FRAMES)));
    group.bench_function("read_1000_trade_frames", |bencher| {
        bencher.iter(|| {
            for frame in &frames {
                black_box(BitstampFrame::read(black_box(frame)).unwrap());
            }
        });
    });
    group.finish();
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(3));
    targets = trade_frames
}
criterion_main!(benches);
