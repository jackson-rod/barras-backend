//! Capital's ports as `barras-api` wires them (BAR-23 plan S9, BAR-24 plan S11, BAR-26 plan S6,
//! BAR-33 plan S5; BAR-43 spec §3.5): Postgres keeps a person's accounts, their investments with
//! their movements, the categories they made, their income and expenses, the drafts of those and
//! what repeats every month, on the pools, and Valkey counts the receipts they send; Home reads them all at once there, and the
//! rates through indicators; the instruments an investment may follow, and their prices, come from
//! markets; and a person's time zone, from settings.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_crypto::{DraftFingerprints, HmacKey};
use barras_adapter_http::{
    CapitalUseCases, DraftUseCases, RepetitionUseCases, TransactionUseCases, TransferUseCases,
};
use barras_adapter_postgres::{
    CapitalAccountRepository, CapitalCashFlowRepository, CapitalCategoryRepository,
    CapitalDashboardRepository, CapitalDraftRepository, CapitalInvestmentRepository,
    CapitalRepetitionRepository, CapitalTransactionRepository, CapitalTransferRepository, Pools,
    RateRepository, SettingsRepository,
};
use barras_adapter_redis::{InvalidScope, Valkey, ValkeyReadingLimits};
use barras_capital::application::{
    ArchiveAccount, ArchiveCategory, ArchiveInvestment, ChangeRepetition, ConfirmDraft,
    ConvertSums, CreateAccount, CreateCategory, CreateInvestment, DeleteMovement,
    DeleteTransaction, DeleteTransfer, DiscardDraft, EditTransaction, GetDashboard, GetDraft,
    GetMonth, GetPlaceCurrencies, GetPlaces, GetSpending, KeepReading, ListAccounts,
    ListCategories, ListDrafts, ListInvestments, ListMovements, ListRepetitions, ListTransactions,
    ListTransfers, ReadReceipt, RecordMovement, RecordTransaction, RecordTransfer, RenameCategory,
    StopRepetition, UpdateAccount, UpdateInvestment,
};
use barras_capital::domain::account::{Account, AccountChange, AccountId, NewAccount};
use barras_capital::domain::cash_flow::{CategorySum, DaysInZone};
use barras_capital::domain::category::{Category, CategoryId, NewCategory};
use barras_capital::domain::claim::{Attempt, Made};
use barras_capital::domain::dashboard::StoredCapital;
use barras_capital::domain::draft::{Draft, DraftId, DraftKey, DraftSource, NewReading};
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::exchange_rate::ExchangeRate;
use barras_capital::domain::fingerprint::Fingerprint;
use barras_capital::domain::investment::{
    Investment, InvestmentChange, InvestmentId, NewInvestment,
};
use barras_capital::domain::linking::ListedInstrument;
use barras_capital::domain::movement::{Movement, MovementId};
use barras_capital::domain::movement_account::NamedAccount;
use barras_capital::domain::movement_key::MovementKey;
use barras_capital::domain::name::Name;
use barras_capital::domain::periods::Periods;
use barras_capital::domain::place::Kept;
use barras_capital::domain::repetition::{
    DueRepetition, Repetition, RepetitionDetails, RepetitionId,
};
use barras_capital::domain::transaction::{
    NewTransaction, Transaction, TransactionDetails, TransactionFilter, TransactionId,
    TransactionKey,
};
use barras_capital::domain::transfer::{
    NewTransfer, Transfer, TransferId, TransferKey, TransferSides, Transferred,
};
use barras_capital::domain::valuation::InstrumentPrice;
use barras_capital::ports::{
    AccountStore, CashFlowStore, CategoryStore, DashboardStore, DraftStore, ExchangeRates,
    Fingerprints, InstrumentCatalog, InvestmentStore, MarketPrices, PersonZone, ReadingLimits,
    Recorded, RepetitionStep, RepetitionStore, TransactionRecorded, TransactionStore,
    TransferStore, Unrecorded,
};
use barras_indicators::application::GetRatesInForce;
use barras_kernel::{Clock, InstrumentId, Page, PageLimit, SystemClock, TimeZone, UserId};
use barras_settings::application::GetSettings;
use time::{Date, OffsetDateTime};

use crate::exchange_rates::RatesInForce;
use crate::instrument_catalog::ListedInstruments;
use crate::market_prices::QuotedPrices;
use crate::markets::{MarketsPorts, attributions};
use crate::person_zone::ZoneInSettings;

/// Every port capital's use cases take, and the clock they read.
pub struct CapitalPorts {
    accounts: Arc<dyn AccountStore>,
    categories: Arc<dyn CategoryStore>,
    transactions: Arc<dyn TransactionStore>,
    repetitions: Arc<dyn RepetitionStore>,
    transfers: Arc<dyn TransferStore>,
    drafts: Arc<dyn DraftStore>,
    fingerprints: Arc<dyn Fingerprints>,
    reading_limits: Arc<dyn ReadingLimits>,
    flows: Arc<dyn CashFlowStore>,
    zones: Arc<dyn PersonZone>,
    investments: Arc<dyn InvestmentStore>,
    dashboard: Arc<dyn DashboardStore>,
    rates: Arc<dyn ExchangeRates>,
    catalog: Arc<dyn InstrumentCatalog>,
    prices: Arc<dyn MarketPrices>,
    clock: Arc<dyn Clock>,
}

impl CapitalPorts {
    /// The stores, the rates and the time zones on `pools`, the catalog and the prices on `markets`'
    /// stores, at the time `clock` gives: identity's own, in the binary. `draft_key` makes the
    /// fingerprints of what is read, and `valkey` counts how many receipts a person sends. Nothing
    /// connects until one is used.
    ///
    /// # Errors
    ///
    /// The limit on reading, whose scope the rate limiter refuses.
    pub fn wire(
        pools: &Pools,
        valkey: &Valkey,
        clock: Arc<dyn Clock>,
        markets: &MarketsPorts,
        draft_key: HmacKey,
    ) -> Result<Self, InvalidScope> {
        let rates = GetRatesInForce {
            rates: Arc::new(RateRepository::new(pools)),
        };
        Ok(Self {
            accounts: Arc::new(CapitalAccountRepository::new(pools)),
            categories: Arc::new(CapitalCategoryRepository::new(pools)),
            transactions: Arc::new(CapitalTransactionRepository::new(pools)),
            repetitions: Arc::new(CapitalRepetitionRepository::new(pools)),
            transfers: Arc::new(CapitalTransferRepository::new(pools)),
            drafts: Arc::new(CapitalDraftRepository::new(pools)),
            fingerprints: Arc::new(DraftFingerprints::new(draft_key)),
            reading_limits: Arc::new(ValkeyReadingLimits::new(valkey)?),
            flows: Arc::new(CapitalCashFlowRepository::new(pools)),
            zones: Arc::new(ZoneInSettings(GetSettings {
                settings: Arc::new(SettingsRepository::new(pools)),
            })),
            investments: Arc::new(CapitalInvestmentRepository::new(pools)),
            dashboard: Arc::new(CapitalDashboardRepository::new(pools)),
            rates: Arc::new(RatesInForce(rates)),
            catalog: Arc::new(ListedInstruments(markets.get_instrument())),
            prices: Arc::new(QuotedPrices {
                prices: markets.get_prices(),
                attributions: attributions(),
            }),
            clock,
        })
    }

    /// Ports that answer unavailable, for an app that serves nothing, as the one that writes the
    /// OpenAPI document.
    pub fn offline() -> Self {
        Self {
            accounts: Arc::new(Unwired),
            categories: Arc::new(Unwired),
            transactions: Arc::new(Unwired),
            repetitions: Arc::new(Unwired),
            transfers: Arc::new(Unwired),
            drafts: Arc::new(Unwired),
            fingerprints: Arc::new(Unwired),
            reading_limits: Arc::new(Unwired),
            flows: Arc::new(Unwired),
            zones: Arc::new(Unwired),
            investments: Arc::new(Unwired),
            dashboard: Arc::new(Unwired),
            rates: Arc::new(Unwired),
            catalog: Arc::new(Unwired),
            prices: Arc::new(Unwired),
            clock: Arc::new(SystemClock),
        }
    }

    /// The use case of what was spent lately, on which budgets' `Spending` is bridged.
    pub(crate) fn get_spending(&self) -> GetSpending {
        GetSpending {
            flows: Arc::clone(&self.flows),
            zones: Arc::clone(&self.zones),
            rates: Arc::clone(&self.rates),
            clock: Arc::clone(&self.clock),
        }
    }

    /// The use case of the categories, on which budgets' `ExpenseCategories` is bridged.
    pub(crate) fn list_categories(&self) -> ListCategories {
        ListCategories {
            categories: Arc::clone(&self.categories),
        }
    }

    /// The use case of what a person's accounts and investments hold, on which goals' `Places` is
    /// bridged.
    pub(crate) fn get_places(&self) -> GetPlaces {
        GetPlaces {
            accounts: Arc::clone(&self.accounts),
            investments: Arc::clone(&self.investments),
            prices: Arc::clone(&self.prices),
        }
    }

    /// The use case of their currencies alone, on which `Places` is bridged too.
    pub(crate) fn get_place_currencies(&self) -> GetPlaceCurrencies {
        GetPlaceCurrencies {
            accounts: Arc::clone(&self.accounts),
            investments: Arc::clone(&self.investments),
        }
    }

    /// The use case of the conversion, on which goals' `Conversion` is bridged.
    pub(crate) fn convert_sums(&self) -> ConvertSums {
        ConvertSums {
            rates: Arc::clone(&self.rates),
            clock: Arc::clone(&self.clock),
        }
    }

    /// The use cases of the routes of capital, on these ports.
    pub(crate) fn use_cases(self) -> CapitalUseCases {
        let list_categories = self.list_categories();
        CapitalUseCases {
            list_accounts: ListAccounts {
                accounts: Arc::clone(&self.accounts),
            },
            create_account: CreateAccount {
                accounts: Arc::clone(&self.accounts),
                clock: Arc::clone(&self.clock),
            },
            update_account: UpdateAccount {
                accounts: Arc::clone(&self.accounts),
                clock: Arc::clone(&self.clock),
            },
            archive_account: ArchiveAccount {
                accounts: self.accounts,
                clock: Arc::clone(&self.clock),
            },
            list_categories,
            create_category: CreateCategory {
                categories: Arc::clone(&self.categories),
                clock: Arc::clone(&self.clock),
            },
            rename_category: RenameCategory {
                categories: Arc::clone(&self.categories),
                clock: Arc::clone(&self.clock),
            },
            archive_category: ArchiveCategory {
                categories: self.categories,
                clock: Arc::clone(&self.clock),
            },
            transactions: TransactionUseCases {
                list: ListTransactions {
                    transactions: Arc::clone(&self.transactions),
                    zones: Arc::clone(&self.zones),
                },
                record: RecordTransaction {
                    transactions: Arc::clone(&self.transactions),
                    clock: Arc::clone(&self.clock),
                },
                edit: EditTransaction {
                    transactions: Arc::clone(&self.transactions),
                    clock: Arc::clone(&self.clock),
                },
                delete: DeleteTransaction {
                    transactions: self.transactions,
                    clock: Arc::clone(&self.clock),
                },
            },
            drafts: DraftUseCases {
                read_receipt: ReadReceipt {
                    limits: self.reading_limits,
                    keep: KeepReading {
                        drafts: Arc::clone(&self.drafts),
                        fingerprints: self.fingerprints,
                        clock: Arc::clone(&self.clock),
                    },
                },
                list: ListDrafts {
                    drafts: Arc::clone(&self.drafts),
                },
                get: GetDraft {
                    drafts: Arc::clone(&self.drafts),
                },
                confirm: ConfirmDraft {
                    drafts: Arc::clone(&self.drafts),
                    clock: Arc::clone(&self.clock),
                },
                discard: DiscardDraft {
                    drafts: self.drafts,
                    clock: Arc::clone(&self.clock),
                },
            },
            repetitions: RepetitionUseCases {
                list: ListRepetitions {
                    repetitions: Arc::clone(&self.repetitions),
                },
                change: ChangeRepetition {
                    repetitions: Arc::clone(&self.repetitions),
                    clock: Arc::clone(&self.clock),
                },
                stop: StopRepetition {
                    repetitions: self.repetitions,
                },
            },
            transfers: TransferUseCases {
                list: ListTransfers {
                    transfers: Arc::clone(&self.transfers),
                },
                record: RecordTransfer {
                    transfers: Arc::clone(&self.transfers),
                    clock: Arc::clone(&self.clock),
                },
                delete: DeleteTransfer {
                    transfers: self.transfers,
                    clock: Arc::clone(&self.clock),
                },
            },
            get_month: GetMonth {
                flows: self.flows,
                zones: self.zones,
                rates: Arc::clone(&self.rates),
                clock: Arc::clone(&self.clock),
            },
            list_investments: ListInvestments {
                investments: Arc::clone(&self.investments),
                prices: Arc::clone(&self.prices),
            },
            create_investment: CreateInvestment {
                investments: Arc::clone(&self.investments),
                catalog: Arc::clone(&self.catalog),
                clock: Arc::clone(&self.clock),
            },
            update_investment: UpdateInvestment {
                investments: Arc::clone(&self.investments),
                catalog: self.catalog,
                clock: Arc::clone(&self.clock),
            },
            archive_investment: ArchiveInvestment {
                investments: Arc::clone(&self.investments),
                clock: Arc::clone(&self.clock),
            },
            record_movement: RecordMovement {
                investments: Arc::clone(&self.investments),
                clock: Arc::clone(&self.clock),
            },
            delete_movement: DeleteMovement {
                investments: Arc::clone(&self.investments),
                clock: Arc::clone(&self.clock),
            },
            list_movements: ListMovements {
                investments: self.investments,
            },
            get_dashboard: GetDashboard {
                store: self.dashboard,
                prices: self.prices,
                rates: self.rates,
                clock: self.clock,
            },
        }
    }
}

/// Every port of the offline app but the clock: each call answers unavailable.
#[derive(Debug)]
struct Unwired;

impl fmt::Display for Unwired {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("capital is not wired: this app serves no requests")
    }
}

impl Error for Unwired {}

fn unavailable() -> CapitalError {
    CapitalError::Unavailable(Box::new(Unwired))
}

#[async_trait]
impl AccountStore for Unwired {
    async fn list(&self, _user: UserId) -> Result<Vec<Account>, CapitalError> {
        Err(unavailable())
    }

    async fn among(
        &self,
        _user: UserId,
        _ids: &[AccountId],
    ) -> Result<Vec<Kept<Account>>, CapitalError> {
        Err(unavailable())
    }

    async fn create(
        &self,
        _user: UserId,
        _attempt: Attempt<AccountId, NewAccount>,
        _at: OffsetDateTime,
    ) -> Result<Made<Account>, CapitalError> {
        Err(unavailable())
    }

    async fn update(
        &self,
        _user: UserId,
        _id: AccountId,
        _change: AccountChange,
        _at: OffsetDateTime,
    ) -> Result<Account, CapitalError> {
        Err(unavailable())
    }

    async fn archive(
        &self,
        _user: UserId,
        _id: AccountId,
        _at: OffsetDateTime,
    ) -> Result<(), CapitalError> {
        Err(unavailable())
    }
}

#[async_trait]
impl CategoryStore for Unwired {
    async fn list(&self, _user: UserId) -> Result<Vec<Category>, CapitalError> {
        Err(unavailable())
    }

    async fn create(
        &self,
        _user: UserId,
        _new: NewCategory,
        _at: OffsetDateTime,
    ) -> Result<Category, CapitalError> {
        Err(unavailable())
    }

    async fn rename(
        &self,
        _user: UserId,
        _id: CategoryId,
        _name: Name,
        _at: OffsetDateTime,
    ) -> Result<Category, CapitalError> {
        Err(unavailable())
    }

    async fn archive(
        &self,
        _user: UserId,
        _id: CategoryId,
        _at: OffsetDateTime,
    ) -> Result<(), CapitalError> {
        Err(unavailable())
    }
}

#[async_trait]
impl TransactionStore for Unwired {
    async fn record(
        &self,
        _user: UserId,
        _attempt: Attempt<TransactionId, NewTransaction>,
        _at: OffsetDateTime,
    ) -> Result<Made<TransactionRecorded>, CapitalError> {
        Err(unavailable())
    }

    async fn edit(
        &self,
        _user: UserId,
        _id: TransactionId,
        _details: TransactionDetails,
        _at: OffsetDateTime,
    ) -> Result<TransactionRecorded, CapitalError> {
        Err(unavailable())
    }

    async fn delete(
        &self,
        _user: UserId,
        _id: TransactionId,
        _at: OffsetDateTime,
    ) -> Result<Account, CapitalError> {
        Err(unavailable())
    }

    async fn list(
        &self,
        _user: UserId,
        _filter: TransactionFilter,
        _limit: PageLimit,
        _after: Option<TransactionKey>,
    ) -> Result<Page<Transaction>, CapitalError> {
        Err(unavailable())
    }
}

#[async_trait]
impl RepetitionStore for Unwired {
    async fn list(&self, _user: UserId) -> Result<Vec<Repetition>, CapitalError> {
        Err(unavailable())
    }

    async fn change(
        &self,
        _user: UserId,
        _id: RepetitionId,
        _details: RepetitionDetails,
        _at: OffsetDateTime,
    ) -> Result<Repetition, CapitalError> {
        Err(unavailable())
    }

    async fn stop(&self, _user: UserId, _id: RepetitionId) -> Result<(), CapitalError> {
        Err(unavailable())
    }

    async fn due(
        &self,
        _at: OffsetDateTime,
        _after: Option<RepetitionId>,
    ) -> Result<Vec<DueRepetition>, CapitalError> {
        Err(unavailable())
    }

    async fn record_next(
        &self,
        _due: DueRepetition,
        _transaction: TransactionId,
        _at: OffsetDateTime,
    ) -> Result<RepetitionStep, CapitalError> {
        Err(unavailable())
    }
}

#[async_trait]
impl TransferStore for Unwired {
    async fn record(
        &self,
        _user: UserId,
        _attempt: Attempt<TransferId, NewTransfer>,
        _at: OffsetDateTime,
    ) -> Result<Made<Transferred>, CapitalError> {
        Err(unavailable())
    }

    async fn delete(
        &self,
        _user: UserId,
        _id: TransferId,
        _at: OffsetDateTime,
    ) -> Result<TransferSides, CapitalError> {
        Err(unavailable())
    }

    async fn list(
        &self,
        _user: UserId,
        _account: Option<AccountId>,
        _limit: PageLimit,
        _after: Option<TransferKey>,
    ) -> Result<Page<Transfer>, CapitalError> {
        Err(unavailable())
    }
}

#[async_trait]
impl DraftStore for Unwired {
    async fn keep(
        &self,
        _user: UserId,
        _reading: NewReading,
        _at: OffsetDateTime,
    ) -> Result<Made<Draft>, CapitalError> {
        Err(unavailable())
    }

    async fn list(
        &self,
        _user: UserId,
        _limit: PageLimit,
        _after: Option<DraftKey>,
    ) -> Result<Page<Draft>, CapitalError> {
        Err(unavailable())
    }

    async fn find(&self, _user: UserId, _id: DraftId) -> Result<Draft, CapitalError> {
        Err(unavailable())
    }

    async fn confirm(
        &self,
        _user: UserId,
        _id: DraftId,
        _attempt: Attempt<TransactionId, TransactionDetails>,
        _at: OffsetDateTime,
    ) -> Result<Made<TransactionRecorded>, CapitalError> {
        Err(unavailable())
    }

    async fn discard(
        &self,
        _user: UserId,
        _id: DraftId,
        _at: OffsetDateTime,
    ) -> Result<(), CapitalError> {
        Err(unavailable())
    }

    async fn expire(
        &self,
        _before: OffsetDateTime,
        _at: OffsetDateTime,
    ) -> Result<u64, CapitalError> {
        Err(unavailable())
    }
}

/// The same for every source: the store that would compare them is unavailable.
impl Fingerprints for Unwired {
    fn of(&self, _user: UserId, _source: DraftSource, _text: &[String]) -> Fingerprint {
        Fingerprint::from_bytes([0; 32])
    }
}

#[async_trait]
impl ReadingLimits for Unwired {
    async fn receipt(&self, _user: UserId) -> Result<(), CapitalError> {
        Err(unavailable())
    }
}

#[async_trait]
impl CashFlowStore for Unwired {
    async fn day_in(&self, _zone: &TimeZone, _at: OffsetDateTime) -> Result<Date, CapitalError> {
        Err(unavailable())
    }

    async fn sums(
        &self,
        _user: UserId,
        _days: &DaysInZone,
    ) -> Result<Vec<CategorySum>, CapitalError> {
        Err(unavailable())
    }
}

#[async_trait]
impl PersonZone for Unwired {
    async fn of(&self, _user: UserId) -> Result<TimeZone, CapitalError> {
        Err(unavailable())
    }
}

#[async_trait]
impl InvestmentStore for Unwired {
    async fn list(&self, _user: UserId) -> Result<Vec<Investment>, CapitalError> {
        Err(unavailable())
    }

    async fn among(
        &self,
        _user: UserId,
        _ids: &[InvestmentId],
    ) -> Result<Vec<Kept<Investment>>, CapitalError> {
        Err(unavailable())
    }

    async fn create(
        &self,
        _user: UserId,
        _attempt: Attempt<InvestmentId, NewInvestment>,
        _at: OffsetDateTime,
    ) -> Result<Made<Investment>, CapitalError> {
        Err(unavailable())
    }

    async fn update(
        &self,
        _user: UserId,
        _id: InvestmentId,
        _change: InvestmentChange,
        _at: OffsetDateTime,
    ) -> Result<Investment, CapitalError> {
        Err(unavailable())
    }

    async fn archive(
        &self,
        _user: UserId,
        _id: InvestmentId,
        _at: OffsetDateTime,
    ) -> Result<(), CapitalError> {
        Err(unavailable())
    }

    async fn record(
        &self,
        _user: UserId,
        _id: InvestmentId,
        _attempt: Attempt<MovementId, Movement>,
        _account: Option<NamedAccount>,
        _at: OffsetDateTime,
    ) -> Result<Made<Recorded>, CapitalError> {
        Err(unavailable())
    }

    async fn delete(
        &self,
        _user: UserId,
        _id: InvestmentId,
        _movement: MovementId,
        _at: OffsetDateTime,
    ) -> Result<Unrecorded, CapitalError> {
        Err(unavailable())
    }

    async fn movements(
        &self,
        _user: UserId,
        _id: InvestmentId,
        _limit: PageLimit,
        _after: Option<MovementKey>,
    ) -> Result<Page<Movement>, CapitalError> {
        Err(unavailable())
    }
}

#[async_trait]
impl DashboardStore for Unwired {
    async fn read(
        &self,
        _user: UserId,
        _baselines: Periods<Date>,
    ) -> Result<StoredCapital, CapitalError> {
        Err(unavailable())
    }
}

#[async_trait]
impl ExchangeRates for Unwired {
    async fn in_force(&self, _days: &[Date]) -> Result<Vec<ExchangeRate>, CapitalError> {
        Err(unavailable())
    }
}

#[async_trait]
impl InstrumentCatalog for Unwired {
    async fn listed(&self, _id: InstrumentId) -> Result<Option<ListedInstrument>, CapitalError> {
        Err(unavailable())
    }
}

#[async_trait]
impl MarketPrices for Unwired {
    async fn in_force(
        &self,
        _instruments: &[InstrumentId],
        _baselines: &[Date],
    ) -> Result<Vec<InstrumentPrice>, CapitalError> {
        Err(unavailable())
    }
}

#[cfg(test)]
mod tests;
