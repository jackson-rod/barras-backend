//! The tests that need this crate's `testing` feature, which a test under `tests/` would get only
//! through a dependency of the crate on itself (ADR-0027), or what the crate keeps to itself, as
//! the mailer's jitter.

use prometheus::{Encoder as _, Registry, TextEncoder};

mod bank_rates;
mod bitstamp_rest;
mod bitstamp_stream;
mod el_espectador;
mod expo_push;
mod key_sets;
mod oecd;
mod post;
mod revenuecat;
mod sample;
mod smtp;
mod stream;
mod trm;
mod usd_pairs;

/// Each outcome under which the attempts of `provider` were counted in `registry`, with its count,
/// as `<outcome> <count>`.
fn attempts(registry: &Registry, provider: &str) -> Vec<String> {
    let mut text = Vec::new();
    TextEncoder::new()
        .encode(&registry.gather(), &mut text)
        .unwrap();
    let series = format!("\",provider=\"{provider}\"}} ");
    let mut counted: Vec<String> = String::from_utf8(text)
        .unwrap()
        .lines()
        .filter_map(|line| line.strip_prefix("provider_requests_total{outcome=\""))
        .filter_map(|line| line.split_once(series.as_str()))
        .filter(|(_, count)| *count != "0")
        .map(|(outcome, count)| format!("{outcome} {count}"))
        .collect();
    counted.sort();
    counted
}
