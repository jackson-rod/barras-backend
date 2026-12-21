//! `ListInstruments`: a page of the catalog, by name (BAR-33 plan R5, R6).

use std::sync::Arc;

use barras_kernel::{InstrumentId, Page, PageLimit};

use crate::domain::errors::MarketsError;
use crate::domain::instrument::{Instrument, InstrumentFilter};
use crate::ports::InstrumentStore;

/// What `ListInstruments` is asked: which instruments, how many, and after which one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListInstrumentsInput {
    pub filter: InstrumentFilter,
    pub limit: PageLimit,
    pub after: Option<InstrumentId>,
}

/// The listed instruments that pass the filter, by name then id, one page at a time.
pub struct ListInstruments {
    pub instruments: Arc<dyn InstrumentStore>,
}

impl ListInstruments {
    pub async fn execute(
        &self,
        input: ListInstrumentsInput,
    ) -> Result<Page<Instrument>, MarketsError> {
        self.instruments
            .page(&input.filter, input.after, input.limit)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::instrument_class::InstrumentClass::{self, Crypto, Stocks};
    use crate::domain::search_text::SearchText;
    use crate::testing::{FakeInstruments, sample};

    /// A share named as another, as Grupo Sura's ordinary and preferred ones are: the id orders
    /// the two.
    fn sura(id: &str, symbol: &str) -> Instrument {
        let id = InstrumentId::parse(id).unwrap();
        Instrument {
            id,
            ..sample(symbol, "Sura", Stocks)
        }
    }

    /// The catalog, held out of order; its listed instruments as the list gives them, by name then
    /// id; and the one delisted, whose name sorts among them.
    fn catalog() -> (Arc<FakeInstruments>, Vec<Instrument>, Instrument) {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        let ecopetrol = sample("ECOPETROL", "Ecopetrol", Stocks);
        let ether = sample("ETH-USD", "Ethereum", Crypto);
        let sura_ordinary = sura("0190a000-0000-7000-8000-000000000001", "GRUPOSURA");
        let sura_preferred = sura("0190a000-0000-7000-8000-000000000002", "PFGRUPSURA");
        let dogecoin = sample("DOGE-USD", "Dogecoin", Crypto);
        let held = [
            &sura_preferred,
            &ether,
            &bitcoin,
            &sura_ordinary,
            &ecopetrol,
        ];
        let store = FakeInstruments::with(held.map(Clone::clone)).and_delisted([dogecoin.clone()]);
        let by_name = vec![bitcoin, ecopetrol, ether, sura_ordinary, sura_preferred];
        (Arc::new(store), by_name, dogecoin)
    }

    fn filter(class: Option<InstrumentClass>, text: Option<&str>) -> InstrumentFilter {
        let text = text.map(|text| SearchText::new(text).unwrap());
        InstrumentFilter { class, text }
    }

    async fn list(
        store: &Arc<FakeInstruments>,
        filter: InstrumentFilter,
        limit: u32,
        after: Option<InstrumentId>,
    ) -> Result<Page<Instrument>, MarketsError> {
        let use_case = ListInstruments {
            instruments: store.clone(),
        };
        let limit = PageLimit::new(limit).unwrap();
        let input = ListInstrumentsInput {
            filter,
            limit,
            after,
        };
        use_case.execute(input).await
    }

    /// Every page from the first, each after the `next` of the one before, as a person scrolls.
    async fn every_page(store: &Arc<FakeInstruments>, limit: u32) -> Vec<Page<Instrument>> {
        let mut pages: Vec<Page<Instrument>> = Vec::new();
        loop {
            let next = pages.last().map(|page| page.next.clone());
            let after = match next {
                Some(None) => return pages,
                after => after
                    .flatten()
                    .map(|cursor| InstrumentId::parse(cursor.as_str()).unwrap()),
            };
            pages.push(
                list(store, InstrumentFilter::default(), limit, after)
                    .await
                    .unwrap(),
            );
        }
    }

    fn items(page: Page<Instrument>) -> Vec<Instrument> {
        page.items
    }

    #[tokio::test]
    async fn the_pages_hold_every_listed_instrument_once_by_name_then_id() {
        let (store, by_name, _) = catalog();
        for limit in [1, 2, 3] {
            let pages = every_page(&store, limit).await;
            let listed: Vec<Instrument> = pages.into_iter().flat_map(items).collect();
            assert_eq!(listed, by_name, "pages of {limit}");
        }
    }

    #[tokio::test]
    async fn a_page_that_ends_with_the_last_instrument_has_no_next() {
        let (store, by_name, _) = catalog();
        let whole = list(&store, InstrumentFilter::default(), 5, None)
            .await
            .unwrap();
        assert_eq!((whole.items, whole.next), (by_name.clone(), None));
        let after_the_fourth = Some(by_name[3].id);
        let last = list(&store, InstrumentFilter::default(), 1, after_the_fourth)
            .await
            .unwrap();
        assert_eq!((last.items, last.next), (vec![by_name[4].clone()], None));
    }

    #[tokio::test]
    async fn the_class_keeps_its_own_instruments() {
        let (store, by_name, _) = catalog();
        let stocks = [&by_name[1], &by_name[3], &by_name[4]]
            .map(Clone::clone)
            .to_vec();
        let page = list(&store, filter(Some(Stocks), None), 50, None)
            .await
            .unwrap();
        assert_eq!(page.items, stocks);
        let after_bitcoin = Some(by_name[0].id);
        let page = list(&store, filter(Some(Stocks), None), 50, after_bitcoin)
            .await
            .unwrap();
        assert_eq!(page.items, stocks, "a page of stocks after a crypto");
    }

    #[tokio::test]
    async fn the_text_is_found_in_the_name_or_the_symbol_in_any_case() {
        let (store, by_name, _) = catalog();
        let [bitcoin, ecopetrol, ether, sura_ordinary, sura_preferred] =
            by_name.try_into().unwrap();
        let cases = [
            (filter(None, Some("bitc")), vec![bitcoin.clone()]),
            (filter(None, Some("ETHER")), vec![ether.clone()]),
            (filter(None, Some("pfgrup")), vec![sura_preferred.clone()]),
            (
                filter(None, Some("usd")),
                vec![bitcoin.clone(), ether.clone()],
            ),
            (
                filter(None, Some("SURA")),
                vec![sura_ordinary, sura_preferred],
            ),
            (filter(Some(Stocks), Some("e")), vec![ecopetrol]),
            (filter(Some(Crypto), Some("bogota")), vec![]),
        ];
        for (filter, expected) in cases {
            let page = list(&store, filter.clone(), 50, None).await.unwrap();
            assert_eq!(page.items, expected, "{filter:?}");
        }
    }

    #[tokio::test]
    async fn a_delisted_instrument_is_left_out_and_a_page_goes_on_after_it() {
        let (store, by_name, dogecoin) = catalog();
        let page = list(&store, filter(None, Some("doge")), 50, None)
            .await
            .unwrap();
        assert_eq!(page.items, vec![]);
        let page = list(&store, InstrumentFilter::default(), 50, Some(dogecoin.id))
            .await
            .unwrap();
        assert_eq!(page.items, by_name[1..]);
    }

    #[tokio::test]
    async fn a_page_after_no_instrument_is_empty() {
        let (store, _, _) = catalog();
        let unknown = Some(InstrumentId::generate());
        let page = list(&store, InstrumentFilter::default(), 50, unknown)
            .await
            .unwrap();
        assert_eq!(
            page,
            Page {
                items: vec![],
                next: None
            }
        );
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let (store, _, _) = catalog();
        store.outage.set(true);
        let result = list(&store, InstrumentFilter::default(), 50, None).await;
        assert_code(result, MarketsError::UNAVAILABLE);
    }
}
