//! The PostgreSQL adapter: the one way the workspace reaches Postgres (ADR-0007). It holds the
//! rule a database URL follows ([`DatabaseUrl`]); the primary and read pools with their
//! readiness checks ([`Pools`]), which the composition root wraps in its health probes; the
//! migrations of `migrations/`, embedded at compile time, with the run that applies them
//! ([`migrate`]); and, for the local database alone, the seed runner ([`seed`]) and the reset that
//! rebuilds it ([`reset`]), both behind the local-database guard, which allows an address of this
//! machine only and, on every connection, the server that started as the local one, and says why
//! it refused one ([`NotLocal`]). It also holds what barras-ingest's runner keeps in Postgres:
//! the record of each run of a job, in `barras.ingest_runs` ([`IngestRuns`]), and the advisory
//! lock that lets one instance at a time run a job ([`JobLocks`]). And it holds the repositories
//! that implement the modules' persistence ports: identity's consents ([`ConsentRepository`]),
//! accounts ([`AccountRepository`]), sessions ([`SessionRepository`]) and passkeys
//! ([`PasskeyRepository`]); settings' settings ([`SettingsRepository`]) and onboarding
//! ([`OnboardingRepository`]); capital's accounts ([`CapitalAccountRepository`]), investments
//! with their movements ([`CapitalInvestmentRepository`]), people's own categories
//! ([`CapitalCategoryRepository`]), their income and expenses ([`CapitalTransactionRepository`]),
//! those that repeat every month ([`CapitalRepetitionRepository`]),
//! what they add up to ([`CapitalCashFlowRepository`]), what they move between their accounts
//! ([`CapitalTransferRepository`])
//! and daily snapshots ([`CapitalSnapshotRepository`]); goals' goals with the contributions to them
//! ([`GoalRepository`]); indicators' rates ([`RateRepository`]), official figures
//! ([`ObservationRepository`]) and rates of the banks ([`BankRateRepository`]); markets' catalog
//! of instruments ([`MarketsInstrumentRepository`]), latest quotes ([`MarketsQuoteRepository`]),
//! bars ([`MarketsBarRepository`]), the reads of Mercados over the three
//! ([`MarketsMarketRepository`]), each person's favourites ([`MarketsFavoriteRepository`]),
//! lists ([`MarketsWatchlistRepository`]) and price alerts ([`MarketsPriceAlertRepository`]); and
//! news' headlines ([`HeadlineRepository`]).
//!
//! Its SQL is checked at compile time against the metadata committed in `.sqlx/`, which `just
//! db-prepare` rewrites and `just db-check` holds to the queries and the migrations.
//!
//! It takes credentials as plain values from the composition root and never logs, displays or
//! returns them: no type of it that holds sqlx's connect options has `Debug`, since theirs
//! prints the password, and every failure it reports before a connection is made is a sentence
//! of a fixed set ([`DatabaseUnavailable`]), never sqlx's text.

mod billing;
mod budgets;
mod capital;
mod claims;
mod database_url;
mod goals;
mod guard;
mod identity;
mod indicators;
mod ingest;
mod markets;
mod migrate;
mod news;
mod person_lock;
mod pools;
mod reset;
mod seed;
mod settings;
mod unavailable;

pub use billing::{NoticeRepository, RemovalRepository, SubscriptionRepository};
pub use budgets::BudgetRepository;
pub use capital::{
    CapitalAccountRepository, CapitalCashFlowRepository, CapitalCategoryRepository,
    CapitalDashboardRepository, CapitalDraftRepository, CapitalInvestmentRepository,
    CapitalRepetitionRepository, CapitalSnapshotRepository, CapitalTransactionRepository,
    CapitalTransferRepository,
};
#[cfg(any(test, feature = "testing"))]
pub use claims::{ClaimSteps, ClaimsError};
pub use database_url::{DatabaseUrl, UrlProblem};
pub use goals::GoalRepository;
pub use guard::NotLocal;
pub use identity::{
    AccountRepository, ConsentRepository, DeletionRepository, PasskeyRepository, SessionRepository,
};
pub use indicators::{BankRateRepository, ObservationRepository, RateRepository};
pub use ingest::{
    IngestRun, IngestRuns, IngestRunsError, JobLock, JobLockError, JobLocks, Keepalives, NewRun,
    RunEnd, RunState,
};
pub use markets::{
    MarketsBarRepository, MarketsFavoriteRepository, MarketsInstrumentRepository,
    MarketsMarketRepository, MarketsPriceAlertRepository, MarketsQuoteRepository,
    MarketsReachedAlertRepository, MarketsTrendRepository, MarketsWatchlistRepository,
};
pub use migrate::{AppliedMigration, MigrateError, MigrationFailure, migrate, migrate_with};
pub use news::HeadlineRepository;
pub use pools::Pools;
pub use reset::{Reset, ResetError, reset};
pub use seed::{AppliedSeed, ErrorPosition, SeedError, SeedFailure, seed};
pub use settings::{
    DeviceTokenRepository, OnboardingRepository, PushTicketRepository, SettingsRepository,
};
pub use unavailable::DatabaseUnavailable;

// Taken for its features, not code; named so that cargo never reports it as an unused dependency.
use workspace_hack as _;
