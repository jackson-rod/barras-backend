//! `Instrument` and `Instruments`: an instrument of the catalog as the routes of markets answer it.

use barras_kernel::Page;
use barras_kernel::fixed_code::FixedCode;
use barras_markets::domain::instrument;
use serde::Serialize;
use utoipa::ToSchema;

/// An instrument of the catalog: what a person can follow and hold.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Instrument {
    /// The id by which the instrument is read.
    #[schema(format = "uuid")]
    id: String,
    /// Its symbol, as `market:{symbol}` of the realtime gateway names it: 1 to 32 characters of
    /// `A-Z 0-9 . - _`.
    #[schema(pattern = r"^[A-Z0-9._-]{1,32}$")]
    symbol: String,
    /// Its name, as the screen shows it.
    name: String,
    /// What it is: `crypto` or `stocks`.
    class: String,
    /// The currency of its prices.
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: String,
    /// The code by which onboarding's cryptos name it: `btc`, `eth`, `usdt`, `usdc` or `sol`;
    /// `null` for every other instrument.
    #[schema(example = "btc")]
    onboarding_code: Option<String>,
}

/// A page of the catalog's instruments, by name.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Instruments {
    items: Vec<Instrument>,
    /// What `after` takes to read the next page; `null` on the last.
    next: Option<String>,
}

impl From<instrument::Instrument> for Instrument {
    fn from(instrument: instrument::Instrument) -> Self {
        Self {
            id: instrument.id.to_string(),
            symbol: instrument.symbol.as_str().to_owned(),
            name: instrument.name,
            class: instrument.class.code().to_owned(),
            currency: instrument.currency.as_str().to_owned(),
            onboarding_code: instrument
                .onboarding_code
                .map(|code| code.as_str().to_owned()),
        }
    }
}

impl From<Page<instrument::Instrument>> for Instruments {
    fn from(page: Page<instrument::Instrument>) -> Self {
        let page = page.map(Instrument::from);
        Self {
            items: page.items,
            next: page.next.map(|next| next.as_str().to_owned()),
        }
    }
}
