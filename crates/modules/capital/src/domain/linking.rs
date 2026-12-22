//! The link of an investment to an instrument of markets' catalog (BAR-32 spec §3.21; BAR-33 plan
//! R8): when a link asked for holds.

use barras_kernel::{Currency, InstrumentId};

use crate::domain::asset_class::AssetClass;
use crate::domain::errors::CapitalError;

/// An instrument the catalog lists, as a link weighs it: its class and its currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListedInstrument {
    pub class: AssetClass,
    pub currency: Currency,
}

/// A link a person asks for: the instrument's id, and what the catalog answered for it, `None`
/// when it lists no instrument of that id, delisted or never listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkRequest {
    pub id: InstrumentId,
    pub listed: Option<ListedInstrument>,
}

/// The link an investment of `class` in `currency`, linked to `current`, holds once `requested`
/// is asked for. Nothing asked for unlinks it. The link it holds already, asked for again, is kept
/// unchecked, so that an investment whose instrument was delisted still takes a new name. Any
/// other is refused, `INSTRUMENT_NOT_LINKABLE`, for a bank product, which follows no instrument,
/// and for an id the catalog does not list or lists in another class or currency.
pub fn decide(
    class: AssetClass,
    currency: Currency,
    current: Option<InstrumentId>,
    requested: Option<LinkRequest>,
) -> Result<Option<InstrumentId>, CapitalError> {
    let Some(request) = requested else {
        return Ok(None);
    };
    if current == Some(request.id) {
        return Ok(current);
    }
    match request.listed {
        Some(listed)
            if class != AssetClass::Bank && listed == (ListedInstrument { class, currency }) =>
        {
            Ok(Some(request.id))
        }
        _ => Err(CapitalError::InstrumentNotLinkable),
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    fn listed(class: AssetClass, currency: Currency) -> Option<ListedInstrument> {
        Some(ListedInstrument { class, currency })
    }

    fn asked(id: InstrumentId, listed: Option<ListedInstrument>) -> Option<LinkRequest> {
        Some(LinkRequest { id, listed })
    }

    fn assert_refused(decided: Result<Option<InstrumentId>, CapitalError>) {
        assert_eq!(
            decided.unwrap_err().code(),
            CapitalError::INSTRUMENT_NOT_LINKABLE
        );
    }

    #[test]
    fn nothing_asked_for_links_nothing_and_unlinks_what_was_linked() {
        let stored = InstrumentId::generate();
        let unlinked = decide(AssetClass::Crypto, Currency::USD, None, None);
        let dropped = decide(AssetClass::Crypto, Currency::USD, Some(stored), None);
        assert_eq!((unlinked.unwrap(), dropped.unwrap()), (None, None));
    }

    #[test]
    fn a_listed_instrument_of_the_class_and_the_currency_is_linked() {
        let btc = InstrumentId::generate();
        let ecopetrol = InstrumentId::generate();
        let crypto = asked(btc, listed(AssetClass::Crypto, Currency::USD));
        let stocks = asked(ecopetrol, listed(AssetClass::Stocks, Currency::COP));
        let crypto = decide(AssetClass::Crypto, Currency::USD, None, crypto);
        let stocks = decide(AssetClass::Stocks, Currency::COP, None, stocks);
        assert_eq!(
            (crypto.unwrap(), stocks.unwrap()),
            (Some(btc), Some(ecopetrol))
        );
    }

    #[test]
    fn a_new_link_takes_the_place_of_the_stored_one() {
        let (stored, eth) = (InstrumentId::generate(), InstrumentId::generate());
        let requested = asked(eth, listed(AssetClass::Crypto, Currency::USD));
        let decided = decide(AssetClass::Crypto, Currency::USD, Some(stored), requested);
        assert_eq!(decided.unwrap(), Some(eth));
    }

    #[test]
    fn the_stored_link_asked_for_again_is_kept_though_the_catalog_no_longer_lists_it() {
        let stored = InstrumentId::generate();
        let decided = decide(
            AssetClass::Stocks,
            Currency::COP,
            Some(stored),
            asked(stored, None),
        );
        assert_eq!(decided.unwrap(), Some(stored));
    }

    #[test]
    fn a_bank_product_links_to_no_instrument() {
        let id = InstrumentId::generate();
        for listed in [
            listed(AssetClass::Bank, Currency::COP),
            listed(AssetClass::Stocks, Currency::COP),
        ] {
            assert_refused(decide(
                AssetClass::Bank,
                Currency::COP,
                None,
                asked(id, listed),
            ));
        }
    }

    #[test]
    fn an_instrument_the_catalog_does_not_list_is_refused() {
        let requested = asked(InstrumentId::generate(), None);
        let stored = Some(InstrumentId::generate());
        assert_refused(decide(AssetClass::Crypto, Currency::USD, None, requested));
        assert_refused(decide(AssetClass::Crypto, Currency::USD, stored, requested));
    }

    #[test]
    fn an_instrument_of_another_class_or_currency_is_refused() {
        let id = InstrumentId::generate();
        let stocks = asked(id, listed(AssetClass::Stocks, Currency::USD));
        let in_pesos = asked(id, listed(AssetClass::Crypto, Currency::COP));
        assert_refused(decide(AssetClass::Crypto, Currency::USD, None, stocks));
        assert_refused(decide(AssetClass::Crypto, Currency::USD, None, in_pesos));
    }
}
