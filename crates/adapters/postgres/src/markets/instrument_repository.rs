//! `InstrumentStore` on `barras.instruments` and `barras.instrument_aliases`. Each method is one statement on the read pool. A
//! page is read one instrument past its limit, so that `page_of` knows whether another follows;
//! it starts after the `(name, id)` of the instrument `after` names, read in the same statement
//! among every instrument, a delisted one included, since a page may end on an instrument that is
//! delisted before the next is asked for (BAR-33 plan R5).

use async_trait::async_trait;
use barras_kernel::fixed_code::{self, FixedCode};
use barras_kernel::{Currency, InstrumentId, Page, PageLimit};
use barras_markets::domain::alias::{Alias, InstrumentAlias};
use barras_markets::domain::errors::MarketsError;
use barras_markets::domain::instrument::{self, Instrument, InstrumentFilter, SourcedInstrument};
use barras_markets::domain::instrument_class::InstrumentClass;
use barras_markets::domain::onboarding_code::OnboardingCode;
use barras_markets::domain::symbol::Symbol;
use barras_markets::ports::InstrumentStore;
use sqlx::PgPool;
use uuid::Uuid;

use super::{StoreError, database};
use crate::Pools;

/// The tables the repository reads, as their unreadable rows name them.
const TABLE: &str = "instruments";
const ALIASES: &str = "instrument_aliases";

/// The catalog of instruments, which only the migrations write.
#[derive(Debug, Clone)]
pub struct MarketsInstrumentRepository {
    /// For every read: no write of a caller precedes one, so a replica's lag hides nothing.
    read: PgPool,
}

impl MarketsInstrumentRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            read: pools.read().clone(),
        }
    }
}

#[async_trait]
impl InstrumentStore for MarketsInstrumentRepository {
    async fn page(
        &self,
        filter: &InstrumentFilter,
        after: Option<InstrumentId>,
        limit: PageLimit,
    ) -> Result<Page<Instrument>, MarketsError> {
        // The text is found by `strpos`, not `LIKE`, so that a `%` or a `_` it holds is a
        // character like any other (R6). When `after` names no instrument, the row comparison
        // meets no row, is null, and keeps none: the page is empty (R5).
        let rows = sqlx::query_as!(
            InstrumentRow,
            "SELECT id, symbol, name, class, currency, onboarding_code
             FROM barras.instruments
             WHERE delisted_at IS NULL
               AND ($1::text IS NULL OR class = $1)
               AND ($2::text IS NULL
                    OR strpos(lower(name), lower($2)) > 0
                    OR strpos(lower(symbol), lower($2)) > 0)
               AND ($3::uuid IS NULL
                    OR (name, id) > (SELECT start.name, start.id
                                     FROM barras.instruments AS start
                                     WHERE start.id = $3))
             ORDER BY name, id
             LIMIT $4",
            filter.class.map(InstrumentClass::code),
            filter.text.as_ref().map(|text| text.as_str()),
            after.map(|id| id.as_uuid()),
            i64::from(limit.get()) + 1,
        )
        .fetch_all(&self.read)
        .await
        .map_err(database)?;
        let read = rows
            .into_iter()
            .map(Instrument::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        instrument::page_of(read, limit, |instrument| instrument.id)
    }

    async fn listed(&self, id: InstrumentId) -> Result<Option<Instrument>, MarketsError> {
        let row = sqlx::query_as!(
            InstrumentRow,
            "SELECT id, symbol, name, class, currency, onboarding_code
             FROM barras.instruments
             WHERE id = $1 AND delisted_at IS NULL",
            id.as_uuid(),
        )
        .fetch_optional(&self.read)
        .await
        .map_err(database)?;
        row.map(Instrument::try_from).transpose()
    }

    async fn sourced(&self, source: &str) -> Result<Vec<SourcedInstrument>, MarketsError> {
        // By bytes, as the port says, whatever the database's collation.
        let rows = sqlx::query_as!(
            SourcedRow,
            r#"SELECT id, symbol, currency, source_symbol AS "source_symbol!"
               FROM barras.instruments
               WHERE source = $1 AND delisted_at IS NULL
               ORDER BY symbol COLLATE "C""#,
            source,
        )
        .fetch_all(&self.read)
        .await
        .map_err(database)?;
        rows.into_iter().map(SourcedInstrument::try_from).collect()
    }

    async fn aliases(&self) -> Result<Vec<InstrumentAlias>, MarketsError> {
        // By bytes, as the port says, whatever the database's collation.
        let rows = sqlx::query_as!(
            AliasRow,
            r#"SELECT names.instrument_id, names.alias
               FROM barras.instrument_aliases AS names
               JOIN barras.instruments AS named ON named.id = names.instrument_id
               WHERE named.delisted_at IS NULL
               ORDER BY names.instrument_id, names.alias COLLATE "C""#,
        )
        .fetch_all(&self.read)
        .await
        .map_err(database)?;
        rows.into_iter().map(InstrumentAlias::try_from).collect()
    }
}

fn unreadable() -> StoreError {
    StoreError::Unreadable { table: TABLE }
}

/// The columns of a row of `barras.instruments` that a source's feed needs.
#[derive(Debug, Clone, PartialEq)]
struct SourcedRow {
    id: Uuid,
    symbol: String,
    currency: String,
    /// Null with the source alone, by a CHECK of the table, so never in a row of a source.
    source_symbol: String,
}

impl From<SourcedInstrument> for SourcedRow {
    fn from(instrument: SourcedInstrument) -> Self {
        Self {
            id: instrument.id.as_uuid(),
            symbol: instrument.symbol.as_str().to_owned(),
            currency: instrument.currency.as_str().to_owned(),
            source_symbol: instrument.pair,
        }
    }
}

impl TryFrom<SourcedRow> for SourcedInstrument {
    type Error = MarketsError;

    fn try_from(row: SourcedRow) -> Result<Self, Self::Error> {
        Ok(Self {
            id: InstrumentId::from_uuid(row.id),
            symbol: Symbol::new(&row.symbol).map_err(|_| unreadable())?,
            currency: Currency::new(&row.currency).map_err(|_| unreadable())?,
            pair: row.source_symbol,
        })
    }
}

/// A row of `barras.instrument_aliases`.
#[derive(Debug, Clone, PartialEq)]
struct AliasRow {
    instrument_id: Uuid,
    alias: String,
}

impl From<InstrumentAlias> for AliasRow {
    fn from(named: InstrumentAlias) -> Self {
        Self {
            instrument_id: named.instrument.as_uuid(),
            alias: named.alias.as_str().to_owned(),
        }
    }
}

impl TryFrom<AliasRow> for InstrumentAlias {
    type Error = MarketsError;

    fn try_from(row: AliasRow) -> Result<Self, Self::Error> {
        Ok(Self {
            instrument: InstrumentId::from_uuid(row.instrument_id),
            alias: Alias::new(&row.alias).map_err(|_| StoreError::Unreadable { table: ALIASES })?,
        })
    }
}

/// The columns of a row of `barras.instruments` that an instrument holds: the source and the dates
/// stay out of it (R11; BAR-36 plan R9).
#[derive(Debug, PartialEq)]
pub(super) struct InstrumentRow {
    pub(super) id: Uuid,
    pub(super) symbol: String,
    pub(super) name: String,
    pub(super) class: String,
    pub(super) currency: String,
    pub(super) onboarding_code: Option<String>,
}

impl From<Instrument> for InstrumentRow {
    fn from(instrument: Instrument) -> Self {
        Self {
            id: instrument.id.as_uuid(),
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

impl TryFrom<InstrumentRow> for Instrument {
    type Error = MarketsError;

    fn try_from(row: InstrumentRow) -> Result<Self, Self::Error> {
        Ok(Self {
            id: InstrumentId::from_uuid(row.id),
            symbol: Symbol::new(&row.symbol).map_err(|_| unreadable())?,
            name: row.name,
            class: fixed_code::read(&row.class).map_err(|_| unreadable())?,
            currency: Currency::new(&row.currency).map_err(|_| unreadable())?,
            onboarding_code: row
                .onboarding_code
                .as_deref()
                .map(OnboardingCode::new)
                .transpose()
                .map_err(|_| unreadable())?,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    fn row(class: &str, currency: &str) -> InstrumentRow {
        InstrumentRow {
            id: Uuid::from_u128(0x01a2_95e5_e000_7000_8000_0000_000a_0001),
            symbol: "BTC-USD".to_owned(),
            name: "Bitcoin".to_owned(),
            class: class.to_owned(),
            currency: currency.to_owned(),
            onboarding_code: Some("btc".to_owned()),
        }
    }

    #[test]
    fn a_row_of_each_class_round_trips_through_its_instrument() {
        for class in InstrumentClass::ALL {
            let instrument = Instrument::try_from(row(class.code(), "USD")).unwrap();
            assert_eq!(instrument.class, *class);
            assert_eq!(InstrumentRow::from(instrument), row(class.code(), "USD"));
        }
    }

    #[test]
    fn an_instrument_round_trips_through_its_row() {
        let instrument = Instrument {
            id: InstrumentId::generate(),
            symbol: Symbol::new("PFCIBEST").unwrap(),
            name: "Grupo Cibest Preferencial".to_owned(),
            class: InstrumentClass::Stocks,
            currency: Currency::new("COP").unwrap(),
            onboarding_code: None,
        };
        let row = InstrumentRow::from(instrument.clone());
        assert_eq!(Instrument::try_from(row).unwrap(), instrument);
    }

    #[test]
    fn a_sourced_instrument_round_trips_through_its_row_and_a_value_refused_is_unreadable() {
        let sourced = SourcedRow {
            id: Uuid::from_u128(0x01a2_95e5_e000_7000_8000_0000_000a_0001),
            symbol: "BTC-USD".to_owned(),
            currency: "USD".to_owned(),
            source_symbol: "btcusd".to_owned(),
        };
        let instrument = SourcedInstrument::try_from(sourced.clone()).unwrap();
        assert_eq!(instrument.pair, "btcusd");
        assert_eq!(SourcedRow::from(instrument), sourced);
        let broken: [fn(&mut SourcedRow); 2] = [
            |row| row.symbol = "btc-usd".to_owned(),
            |row| row.currency = "usd".to_owned(),
        ];
        for breaks in broken {
            let mut row = sourced.clone();
            breaks(&mut row);
            let error = SourcedInstrument::try_from(row).unwrap_err();
            assert_eq!(error.code(), "MARKETS_UNAVAILABLE");
        }
    }

    #[test]
    fn an_alias_round_trips_through_its_row_and_one_refused_is_unreadable() {
        let row = AliasRow {
            instrument_id: Uuid::from_u128(0x01a2_95e5_e000_7000_8000_0000_000a_0121),
            alias: "grupo exito".to_owned(),
        };
        let named = InstrumentAlias::try_from(row.clone()).unwrap();
        assert_eq!(named.alias.as_str(), "grupo exito");
        assert_eq!(AliasRow::from(named), row);

        let broken = AliasRow {
            alias: "Éxito".to_owned(),
            ..row
        };
        let error = InstrumentAlias::try_from(broken).unwrap_err();
        assert_eq!(error.code(), "MARKETS_UNAVAILABLE");
        let cause = std::error::Error::source(&error).map(ToString::to_string);
        assert_eq!(
            cause.as_deref(),
            Some("a row of barras.instrument_aliases cannot be read")
        );
    }

    #[test]
    fn a_row_with_a_value_its_type_refuses_is_unreadable() {
        let broken: [fn(&mut InstrumentRow); 6] = [
            |row| row.symbol = "btc-usd".to_owned(),
            |row| row.symbol = String::new(),
            |row| row.class = "bonds".to_owned(),
            |row| row.currency = "usd".to_owned(),
            |row| row.currency = "DOLLAR".to_owned(),
            |row| row.onboarding_code = Some("BTC".to_owned()),
        ];
        for breaks in broken {
            let mut row = row("crypto", "USD");
            breaks(&mut row);
            let error = Instrument::try_from(row).unwrap_err();
            assert_eq!(error.code(), "MARKETS_UNAVAILABLE");
            let cause = std::error::Error::source(&error).map(ToString::to_string);
            assert_eq!(
                cause.as_deref(),
                Some("a row of barras.instruments cannot be read")
            );
        }
    }
}
