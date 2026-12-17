//! `Institution`: the banks, wallets, exchanges and brokers a person uses, onboarding's step 3
//! (BAR-96 spec §3.6).

use super::fixed_code::FixedCode;
use super::institution_group::InstitutionGroup;

/// An institution a person uses. The wireframe's three groups are one list, since each item
/// knows its group; `Other` stands for any institution the list lacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Institution {
    Bancolombia,
    Davivienda,
    BancoDeBogota,
    Bbva,
    ScotiabankColpatria,
    Nu,
    Nequi,
    Daviplata,
    LuloBank,
    Rappipay,
    Binance,
    Bitso,
    Buda,
    Trii,
    Other,
}

impl Institution {
    pub fn group(self) -> InstitutionGroup {
        match self {
            Self::Bancolombia
            | Self::Davivienda
            | Self::BancoDeBogota
            | Self::Bbva
            | Self::ScotiabankColpatria => InstitutionGroup::Bank,
            Self::Nu | Self::Nequi | Self::Daviplata | Self::LuloBank | Self::Rappipay => {
                InstitutionGroup::NeobankOrWallet
            }
            Self::Binance | Self::Bitso | Self::Buda | Self::Trii => {
                InstitutionGroup::ExchangeOrBroker
            }
            Self::Other => InstitutionGroup::Other,
        }
    }

    /// The institution's proper name, which no language changes, so that an app that lacks
    /// words for a newer code still shows it. `Other` has none: the app writes its word.
    pub fn name(self) -> Option<&'static str> {
        match self {
            Self::Bancolombia => Some("Bancolombia"),
            Self::Davivienda => Some("Davivienda"),
            Self::BancoDeBogota => Some("Banco de Bogotá"),
            Self::Bbva => Some("BBVA"),
            Self::ScotiabankColpatria => Some("Scotiabank Colpatria"),
            Self::Nu => Some("Nu"),
            Self::Nequi => Some("Nequi"),
            Self::Daviplata => Some("Daviplata"),
            Self::LuloBank => Some("Lulo Bank"),
            Self::Rappipay => Some("RappiPay"),
            Self::Binance => Some("Binance"),
            Self::Bitso => Some("Bitso"),
            Self::Buda => Some("Buda"),
            Self::Trii => Some("trii"),
            Self::Other => None,
        }
    }
}

impl FixedCode for Institution {
    const ALL: &'static [Self] = &[
        Self::Bancolombia,
        Self::Davivienda,
        Self::BancoDeBogota,
        Self::Bbva,
        Self::ScotiabankColpatria,
        Self::Nu,
        Self::Nequi,
        Self::Daviplata,
        Self::LuloBank,
        Self::Rappipay,
        Self::Binance,
        Self::Bitso,
        Self::Buda,
        Self::Trii,
        Self::Other,
    ];

    fn code(self) -> &'static str {
        match self {
            Self::Bancolombia => "bancolombia",
            Self::Davivienda => "davivienda",
            Self::BancoDeBogota => "banco_de_bogota",
            Self::Bbva => "bbva",
            Self::ScotiabankColpatria => "scotiabank_colpatria",
            Self::Nu => "nu",
            Self::Nequi => "nequi",
            Self::Daviplata => "daviplata",
            Self::LuloBank => "lulo_bank",
            Self::Rappipay => "rappipay",
            Self::Binance => "binance",
            Self::Bitso => "bitso",
            Self::Buda => "buda",
            Self::Trii => "trii",
            Self::Other => "other",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::fixed_code::tests::assert_catalog;

    #[test]
    fn its_codes_are_these_in_this_order() {
        assert_catalog::<Institution>(
            &[
                "bancolombia",
                "davivienda",
                "banco_de_bogota",
                "bbva",
                "scotiabank_colpatria",
                "nu",
                "nequi",
                "daviplata",
                "lulo_bank",
                "rappipay",
                "binance",
                "bitso",
                "buda",
                "trii",
                "other",
            ],
            "banco_popular",
        );
    }

    #[test]
    fn each_institution_has_its_group_and_its_name() {
        let served: Vec<_> = Institution::ALL
            .iter()
            .map(|institution| (institution.group().code(), institution.name()))
            .collect();
        assert_eq!(
            served,
            [
                ("bank", Some("Bancolombia")),
                ("bank", Some("Davivienda")),
                ("bank", Some("Banco de Bogotá")),
                ("bank", Some("BBVA")),
                ("bank", Some("Scotiabank Colpatria")),
                ("neobank_or_wallet", Some("Nu")),
                ("neobank_or_wallet", Some("Nequi")),
                ("neobank_or_wallet", Some("Daviplata")),
                ("neobank_or_wallet", Some("Lulo Bank")),
                ("neobank_or_wallet", Some("RappiPay")),
                ("exchange_or_broker", Some("Binance")),
                ("exchange_or_broker", Some("Bitso")),
                ("exchange_or_broker", Some("Buda")),
                ("exchange_or_broker", Some("trii")),
                ("other", None),
            ]
        );
    }
}
