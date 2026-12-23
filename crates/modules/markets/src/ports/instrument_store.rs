//! `InstrumentStore`: where the catalog of instruments is kept (BAR-33 plan S3).

use async_trait::async_trait;
use barras_kernel::{InstrumentId, Page, PageLimit};

use crate::domain::alias::InstrumentAlias;
use crate::domain::errors::MarketsError;
use crate::domain::instrument::{Instrument, InstrumentFilter, SourcedInstrument};

/// The catalog of instruments, which only the migrations write. Its reads answer the listed
/// instruments alone: a delisted one is never deleted, and stays only as the place a page may start
/// after. Every failure is `Unavailable`.
#[async_trait]
pub trait InstrumentStore: Send + Sync {
    /// The listed instruments that pass the filter, by name then id, after the one given (R5).
    ///
    /// Names sort under Postgres's collation. The text is found in the name or the symbol, in any
    /// case, as a plain substring, with no accent folded (R6). `after` is an instrument's id, listed
    /// or delisted, found before the filter: the page starts after its `(name, id)`, so that a list
    /// goes on after an instrument delisted since its last page. An id of no instrument answers an
    /// empty page. The page holds at most `limit` instruments, and `next` is the last one's id,
    /// canonical, as a `Cursor`, when more follow: `instrument::page_of` makes it from a read of
    /// `limit + 1`.
    async fn page(
        &self,
        filter: &InstrumentFilter,
        after: Option<InstrumentId>,
        limit: PageLimit,
    ) -> Result<Page<Instrument>, MarketsError>;

    /// The listed instrument with the id; none when no listed one has it.
    async fn listed(&self, id: InstrumentId) -> Result<Option<Instrument>, MarketsError>;

    /// The listed instruments the source prices, by symbol, in the order of its bytes.
    async fn sourced(&self, source: &str) -> Result<Vec<SourcedInstrument>, MarketsError>;

    /// Every alias of every listed instrument, by the instrument's id, then by the alias, in the
    /// order of its bytes.
    async fn aliases(&self) -> Result<Vec<InstrumentAlias>, MarketsError>;
}
