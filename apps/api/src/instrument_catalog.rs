//! Capital's `InstrumentCatalog`, bridged to the catalog markets keeps (BAR-33 plan R8, S5): a
//! module depends on no other, so the composition root hands the call of the port to markets' use
//! case, and the answer back in capital's terms, the class and the currency an investment must
//! share to follow the instrument.

use async_trait::async_trait;
use barras_capital::domain::asset_class::AssetClass;
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::linking::ListedInstrument;
use barras_capital::ports::InstrumentCatalog;
use barras_kernel::InstrumentId;
use barras_markets::application::GetInstrument;
use barras_markets::domain::errors::MarketsError;
use barras_markets::domain::instrument_class::InstrumentClass;

/// The listed instruments, as markets answers them.
pub(crate) struct ListedInstruments(pub(crate) GetInstrument);

#[async_trait]
impl InstrumentCatalog for ListedInstruments {
    async fn listed(&self, id: InstrumentId) -> Result<Option<ListedInstrument>, CapitalError> {
        match self.0.execute(id).await {
            Ok(instrument) => Ok(Some(ListedInstrument {
                class: asset_class(instrument.class),
                currency: instrument.currency,
            })),
            // Markets answers a delisted instrument as one no instrument has: neither is listed.
            Err(MarketsError::InstrumentNotFound) => Ok(None),
            Err(
                error @ (MarketsError::FavoriteLimitReached
                | MarketsError::PlanRequired
                | MarketsError::ChartDateNotValid
                | MarketsError::Unavailable(_)
                | MarketsError::SourceFailed(_)),
            ) => Err(CapitalError::Unavailable(Box::new(error))),
        }
    }
}

/// The class of the investments that may follow an instrument of the class: no bank's.
fn asset_class(class: InstrumentClass) -> AssetClass {
    match class {
        InstrumentClass::Crypto => AssetClass::Crypto,
        InstrumentClass::Stocks => AssetClass::Stocks,
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;
    use std::sync::Arc;

    use barras_kernel::{AppError as _, Currency};
    use barras_markets::testing::{FakeInstruments, sample};

    use super::*;

    fn bridge(store: FakeInstruments) -> ListedInstruments {
        ListedInstruments(GetInstrument {
            instruments: Arc::new(store),
        })
    }

    #[tokio::test]
    async fn a_listed_instrument_answers_its_class_and_its_currency_in_capital_s_terms() {
        let bitcoin = sample("BTC-USD", "Bitcoin", InstrumentClass::Crypto);
        let ecopetrol = sample("ECOPETROL", "Ecopetrol", InstrumentClass::Stocks);
        let bridge = bridge(FakeInstruments::with([bitcoin.clone(), ecopetrol.clone()]));

        let answers = [
            bridge.listed(bitcoin.id).await.unwrap(),
            bridge.listed(ecopetrol.id).await.unwrap(),
        ];

        let listed = |class, currency| Some(ListedInstrument { class, currency });
        assert_eq!(
            answers,
            [
                listed(AssetClass::Crypto, Currency::USD),
                listed(AssetClass::Stocks, Currency::COP),
            ]
        );
    }

    #[tokio::test]
    async fn a_delisted_instrument_and_an_id_no_instrument_has_are_not_listed() {
        let delisted = sample("LTC-USD", "Litecoin", InstrumentClass::Crypto);
        let bridge = bridge(FakeInstruments::with([]).and_delisted([delisted.clone()]));

        assert_eq!(bridge.listed(delisted.id).await.unwrap(), None);
        assert_eq!(bridge.listed(InstrumentId::generate()).await.unwrap(), None);
    }

    #[tokio::test]
    async fn markets_failing_is_capital_unavailable_and_keeps_why() {
        let store = FakeInstruments::default();
        store.outage.set(true);

        let failure = bridge(store)
            .listed(InstrumentId::generate())
            .await
            .unwrap_err();

        assert_eq!(failure.code(), CapitalError::UNAVAILABLE);
        let cause = failure.source().unwrap();
        assert!(cause.is::<MarketsError>(), "{cause}");
    }
}
