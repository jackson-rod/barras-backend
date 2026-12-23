//! `ListAliases`: the names by which a headline may mention each instrument (BAR-32 spec §3.2).

use std::sync::Arc;

use crate::domain::alias::InstrumentAlias;
use crate::domain::errors::MarketsError;
use crate::ports::InstrumentStore;

/// Every alias of every listed instrument, whole: news tags its headlines by them.
pub struct ListAliases {
    pub instruments: Arc<dyn InstrumentStore>,
}

impl ListAliases {
    pub async fn execute(&self) -> Result<Vec<InstrumentAlias>, MarketsError> {
        self.instruments.aliases().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::instrument_class::InstrumentClass::{Crypto, Stocks};
    use crate::testing::{FakeInstruments, alias, sample};

    #[tokio::test]
    async fn it_lists_every_alias_of_the_listed_instruments_and_none_of_a_delisted_one() {
        let share = sample("CIBEST", "Grupo Cibest", Stocks);
        let preferred = sample("PFCIBEST", "Grupo Cibest Preferencial", Stocks);
        let gone = sample("DOGE-USD", "Dogecoin", Crypto);
        let store = FakeInstruments::with([share.clone(), preferred.clone()])
            .and_delisted([gone.clone()])
            .and_aliases([
                alias(&preferred, "cibest"),
                alias(&gone, "dogecoin"),
                alias(&share, "grupo cibest"),
                alias(&share, "cibest"),
            ]);
        let list = ListAliases {
            instruments: Arc::new(store),
        };

        let mut expected = [
            alias(&share, "cibest"),
            alias(&share, "grupo cibest"),
            alias(&preferred, "cibest"),
        ];
        expected.sort_by_key(|one| (one.instrument, one.alias.as_str().to_owned()));
        assert_eq!(list.execute().await.unwrap(), expected);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let store = FakeInstruments::default();
        store.outage.set(true);
        let list = ListAliases {
            instruments: Arc::new(store),
        };
        assert_code(list.execute().await, MarketsError::UNAVAILABLE);
    }
}
