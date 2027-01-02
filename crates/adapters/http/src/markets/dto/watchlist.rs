//! `NewWatchlist`, `WatchlistUpdate`, `Watchlist` and `Watchlists`: the lists of instruments of a
//! person on Pro, as their routes take and answer them (BAR-53 spec §3.10).

use barras_kernel::UserId;
use barras_markets::application::{CreateWatchlistInput, EditWatchlistInput, ListWatchlistsOutput};
use barras_markets::domain::watchlist::{
    self, WATCHLIST_INSTRUMENT_LIMIT, WatchedInstruments, WatchlistDetails, WatchlistId,
    WatchlistName,
};
use garde::Validate;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::instrument_id;
use super::market::{Market, MarketAttribution};
use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::{Refusals, record_id, required};

/// A list to make.
// No `Debug`: it holds what a person follows. Each required field is read as an `Option`, so that one
// missing is refused beside the others.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NewWatchlist {
    /// The list's id, a UUID version 7 the app makes once and sends on every try.
    #[garde(skip)]
    #[schema(required = true, nullable = false, format = "uuid")]
    id: Option<String>,
    /// 1 to 40 characters once trimmed, on one line.
    #[garde(skip)]
    #[schema(required = true, nullable = false)]
    name: Option<String>,
    /// The ids of its instruments, in the order they are shown, each once; `[]` for none yet.
    #[garde(skip)]
    #[schema(required = true, nullable = false, max_items = 50)]
    instrument_ids: Option<Vec<String>>,
}

/// What a list becomes: whole, so that an instrument left out leaves it.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct WatchlistUpdate {
    /// 1 to 40 characters once trimmed, on one line.
    #[garde(skip)]
    #[schema(required = true, nullable = false)]
    name: Option<String>,
    /// The ids of its instruments, in the order they are shown, each once; `[]` for none.
    #[garde(skip)]
    #[schema(required = true, nullable = false, max_items = 50)]
    instrument_ids: Option<Vec<String>>,
}

/// One of the person's lists.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Watchlist {
    #[schema(format = "uuid")]
    id: String,
    name: String,
    /// The ids of its instruments, in the order they are shown.
    #[schema(max_items = 50)]
    instrument_ids: Vec<String>,
}

/// The person's lists, and the instruments they hold.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Watchlists {
    /// In the order they were made.
    #[schema(max_items = 10)]
    lists: Vec<Watchlist>,
    /// Each instrument of the lists, once however many hold it, by name.
    instruments: Vec<Market>,
    /// Whom the prices are owed to, which the screen that shows them must say; empty when no source
    /// prices any of the instruments.
    sources: Vec<MarketAttribution>,
}

impl NewWatchlist {
    pub(crate) fn into_input(self, user: UserId) -> Result<CreateWatchlistInput, ApiError> {
        let mut refusals = Refusals::default();
        let id = required(&mut refusals, "id", self.id.as_deref(), record_id);
        let details = details(&mut refusals, self.name, self.instrument_ids);
        let (id, details) = refusals.finish(id.zip(details))?;
        Ok(CreateWatchlistInput {
            user,
            id: WatchlistId::from_uuid(id.as_uuid()),
            details,
        })
    }
}

impl WatchlistUpdate {
    pub(crate) fn into_input(
        self,
        user: UserId,
        id: WatchlistId,
    ) -> Result<EditWatchlistInput, ApiError> {
        let mut refusals = Refusals::default();
        let details = details(&mut refusals, self.name, self.instrument_ids);
        let details = refusals.finish(details)?;
        Ok(EditWatchlistInput { user, id, details })
    }
}

/// What a list is made of, as it was sent, each field refused under its own key.
fn details(
    refusals: &mut Refusals,
    name: Option<String>,
    instrument_ids: Option<Vec<String>>,
) -> Option<WatchlistDetails> {
    let name = required(refusals, "name", name.as_deref(), |refusals, key, text| {
        refusals.read(key, WatchlistName::parse(text), IS_NOT_VALID)
    });
    let ids = refusals.require("instrumentIds", instrument_ids);
    let instruments = ids.and_then(|ids| watched(refusals, "instrumentIds", &ids));
    let (name, instruments) = name.zip(instruments)?;
    Some(WatchlistDetails { name, instruments })
}

/// The instruments of a list. One longer than a list may be is refused before any of it is read, so
/// that an answer never holds a message for each of thousands.
fn watched(refusals: &mut Refusals, key: &str, ids: &[String]) -> Option<WatchedInstruments> {
    if ids.len() > WATCHLIST_INSTRUMENT_LIMIT {
        refusals.refuse(key, IS_NOT_VALID);
        return None;
    }
    let ids: Vec<_> = ids
        .iter()
        .enumerate()
        .map(|(index, id)| instrument_id(refusals, &format!("{key}[{index}]"), id))
        .collect();
    let ids = ids.into_iter().collect::<Option<_>>()?;
    refusals.read(key, WatchedInstruments::new(ids), IS_NOT_VALID)
}

impl From<watchlist::Watchlist> for Watchlist {
    fn from(list: watchlist::Watchlist) -> Self {
        let ids = list.details.instruments.ids().iter();
        Self {
            id: list.id.to_string(),
            name: list.details.name.as_str().to_owned(),
            instrument_ids: ids.map(ToString::to_string).collect(),
        }
    }
}

impl From<ListWatchlistsOutput> for Watchlists {
    fn from(output: ListWatchlistsOutput) -> Self {
        let ListWatchlistsOutput {
            watched,
            attributions,
        } = output;
        Self {
            lists: watched.lists.into_iter().map(Watchlist::from).collect(),
            instruments: watched.instruments.into_iter().map(Market::from).collect(),
            sources: attributions.into_iter().map(Into::into).collect(),
        }
    }
}
