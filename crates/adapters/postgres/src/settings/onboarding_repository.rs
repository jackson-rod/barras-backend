//! `OnboardingStore` on `barras.user_settings`, which holds the progress and the display currency,
//! and `barras.financial_profiles`, which holds the answers of steps 2 to 7, on the primary pool.
//! A read is one query. A step, the name and the finish are each one transaction: each locks the
//! person's progress, the name once it has made the person's row, decides under the lock with
//! `progress::advance` or `progress::complete`, and writes, so that two saves at once keep both
//! answers and the higher step. A write binds the time it is handed, the
//! kernel's `Clock` read by the use case, never the database's `now()`: an insert sets `created_at`
//! and `updated_at` to it, and every write moves `updated_at`, even when the progress stays put.

use async_trait::async_trait;
use barras_kernel::{Currency, UserId};
use barras_settings::domain::budget_plan::BudgetPlan;
use barras_settings::domain::errors::SettingsError;
use barras_settings::domain::fixed_code::{self, FixedCode};
use barras_settings::domain::fixed_expenses::FixedExpenses;
use barras_settings::domain::income::Income;
use barras_settings::domain::onboarding::Onboarding;
use barras_settings::domain::picks::{Goals, Picks};
use barras_settings::domain::plan_choice::PlanChoice;
use barras_settings::domain::progress::{self, Progress};
use barras_settings::domain::step::{Preferences, Step, StepAnswer};
use barras_settings::domain::stock_interest::StockInterest;
use barras_settings::ports::OnboardingStore;
use rust_decimal::Decimal;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;

use super::{StoreError, database};
use crate::Pools;

/// The tables the repository holds, as their unreadable rows name them.
const SETTINGS: &str = "user_settings";
const PROFILES: &str = "financial_profiles";

/// Each person's place in onboarding and their answers to its steps.
#[derive(Debug, Clone)]
pub struct OnboardingRepository {
    pool: PgPool,
}

impl OnboardingRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.primary().clone(),
        }
    }
}

#[async_trait]
impl OnboardingStore for OnboardingRepository {
    async fn read(&self, user: UserId) -> Result<Onboarding, SettingsError> {
        // Joined to a row of its own, so that one query answers a person with neither row, with
        // either or with both.
        let row = sqlx::query_as!(
            OnboardingRow,
            r#"SELECT s.display_currency AS "display_currency?",
                      s.onboarding_last_step AS "onboarding_last_step?",
                      s.onboarding_completed_at AS "onboarding_completed_at?",
                      p.cryptos AS "cryptos?",
                      p.stock_interest AS "stock_interest?",
                      p.institutions AS "institutions?",
                      p.income_currency AS "income_currency?",
                      p.net_income AS "net_income?",
                      p.gross_income AS "gross_income?",
                      p.fixed_expense_kinds AS "fixed_expense_kinds?",
                      p.fixed_expenses_currency AS "fixed_expenses_currency?",
                      p.fixed_expenses_total AS "fixed_expenses_total?",
                      p.budget_plan AS "budget_plan?",
                      p.spending_percent AS "spending_percent?",
                      p.saving_percent AS "saving_percent?",
                      p.investing_percent AS "investing_percent?",
                      p.goals AS "goals?"
               FROM (SELECT $1::uuid AS user_id) AS me
               LEFT JOIN barras.user_settings AS s ON s.user_id = me.user_id
               LEFT JOIN barras.financial_profiles AS p ON p.user_id = me.user_id"#,
            user.as_uuid(),
        )
        .fetch_one(&self.pool)
        .await
        .map_err(database)?;
        Onboarding::try_from(row)
    }

    async fn save_step(
        &self,
        user: UserId,
        answer: StepAnswer,
        now: OffsetDateTime,
    ) -> Result<Progress, SettingsError> {
        let mut transaction = self.pool.begin().await.map_err(database)?;
        let held = locked_progress(&mut transaction, user).await?;
        // A step before the name is refused here, and the dropped transaction has written nothing.
        let last_step = progress::advance(held.last_step(), answer.step())?;
        let progress = set_last_step(&mut transaction, user, last_step, now).await?;
        write_answer(&mut transaction, user, &answer, now).await?;
        transaction.commit().await.map_err(database)?;
        Progress::try_from(progress).map_err(SettingsError::from)
    }

    async fn mark_named(
        &self,
        user: UserId,
        now: OffsetDateTime,
    ) -> Result<Progress, SettingsError> {
        let mut transaction = self.pool.begin().await.map_err(database)?;
        // The name makes the person's row, not started, so that the lock has a row to hold.
        sqlx::query!(
            "INSERT INTO barras.user_settings (user_id, created_at, updated_at)
             VALUES ($1, $2, $2)
             ON CONFLICT (user_id) DO NOTHING",
            user.as_uuid(),
            now,
        )
        .execute(&mut *transaction)
        .await
        .map_err(database)?;
        let held = locked_progress(&mut transaction, user).await?;
        // Naming moves no one back: a person who renames themselves keeps their place.
        let last_step = progress::advance(held.last_step(), Step::Name)?;
        let progress = set_last_step(&mut transaction, user, last_step, now).await?;
        transaction.commit().await.map_err(database)?;
        Progress::try_from(progress).map_err(SettingsError::from)
    }

    async fn complete(&self, user: UserId, now: OffsetDateTime) -> Result<Progress, SettingsError> {
        let mut transaction = self.pool.begin().await.map_err(database)?;
        let held = locked_progress(&mut transaction, user).await?;
        // A finish before the name is refused here, and the dropped transaction has written
        // nothing; a second finish writes the first time again.
        let completed = progress::complete(held, now)?;
        let progress = sqlx::query_as!(
            ProgressRow,
            "UPDATE barras.user_settings SET onboarding_completed_at = $2, updated_at = $3
             WHERE user_id = $1
             RETURNING onboarding_last_step, onboarding_completed_at",
            user.as_uuid(),
            completed.completed_at(),
            now,
        )
        .fetch_one(&mut *transaction)
        .await
        .map_err(database)?;
        transaction.commit().await.map_err(database)?;
        Progress::try_from(progress).map_err(SettingsError::from)
    }
}

/// The person's progress, read under their row's lock, which every write of their onboarding
/// takes before it decides; not started when they have no row, which nothing then locks: the name
/// makes the row before it takes the lock, and every other write waits for that row.
async fn locked_progress(
    connection: &mut PgConnection,
    user: UserId,
) -> Result<Progress, SettingsError> {
    let row = sqlx::query_as!(
        ProgressRow,
        "SELECT onboarding_last_step, onboarding_completed_at
         FROM barras.user_settings
         WHERE user_id = $1
         FOR UPDATE",
        user.as_uuid(),
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    row.map_or(Ok(Progress::not_started()), Progress::try_from)
        .map_err(SettingsError::from)
}

/// Moves the person's last step to the one decided under the lock; every write moves
/// `updated_at`, even when the step stays put.
async fn set_last_step(
    connection: &mut PgConnection,
    user: UserId,
    last_step: u8,
    now: OffsetDateTime,
) -> Result<ProgressRow, SettingsError> {
    sqlx::query_as!(
        ProgressRow,
        "UPDATE barras.user_settings SET onboarding_last_step = $2, updated_at = $3
         WHERE user_id = $1
         RETURNING onboarding_last_step, onboarding_completed_at",
        user.as_uuid(),
        i16::from(last_step),
        now,
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(database)
}

/// Puts the answer in place of its step's columns, `None` writing nulls, and makes the person's
/// profile with their first answer. Step 2's display currency is a setting, kept beside the
/// progress.
async fn write_answer(
    connection: &mut PgConnection,
    user: UserId,
    answer: &StepAnswer,
    now: OffsetDateTime,
) -> Result<(), SettingsError> {
    let user = user.as_uuid();
    let written = match answer {
        StepAnswer::Preferences(preferences) => {
            sqlx::query!(
                "UPDATE barras.user_settings SET display_currency = $2 WHERE user_id = $1",
                user,
                preferences.display_currency.as_ref().map(Currency::as_str),
            )
            .execute(&mut *connection)
            .await
            .map_err(database)?;
            let cryptos = codes(preferences.cryptos.as_ref().map(Picks::as_slice));
            sqlx::query!(
                "INSERT INTO barras.financial_profiles
                     (user_id, cryptos, stock_interest, created_at, updated_at)
                 VALUES ($1, $2, $3, $4, $4)
                 ON CONFLICT (user_id) DO UPDATE
                 SET cryptos = excluded.cryptos, stock_interest = excluded.stock_interest,
                     updated_at = excluded.updated_at",
                user,
                cryptos.as_deref(),
                preferences.stock_interest.map(StockInterest::code),
                now,
            )
            .execute(&mut *connection)
            .await
        }
        StepAnswer::Institutions(institutions) => {
            let institutions = codes(institutions.as_ref().map(Picks::as_slice));
            sqlx::query!(
                "INSERT INTO barras.financial_profiles
                     (user_id, institutions, created_at, updated_at)
                 VALUES ($1, $2, $3, $3)
                 ON CONFLICT (user_id) DO UPDATE
                 SET institutions = excluded.institutions, updated_at = excluded.updated_at",
                user,
                institutions.as_deref(),
                now,
            )
            .execute(&mut *connection)
            .await
        }
        StepAnswer::Income(income) => {
            let columns = IncomeColumns::from(*income);
            sqlx::query!(
                "INSERT INTO barras.financial_profiles
                     (user_id, income_currency, net_income, gross_income, created_at, updated_at)
                 VALUES ($1, $2, $3, $4, $5, $5)
                 ON CONFLICT (user_id) DO UPDATE
                 SET income_currency = excluded.income_currency,
                     net_income = excluded.net_income, gross_income = excluded.gross_income,
                     updated_at = excluded.updated_at",
                user,
                columns.currency,
                columns.net,
                columns.gross,
                now,
            )
            .execute(&mut *connection)
            .await
        }
        StepAnswer::FixedExpenses(expenses) => {
            let columns = ExpenseColumns::from(expenses.as_ref());
            sqlx::query!(
                "INSERT INTO barras.financial_profiles
                     (user_id, fixed_expense_kinds, fixed_expenses_currency, fixed_expenses_total,
                      created_at, updated_at)
                 VALUES ($1, $2, $3, $4, $5, $5)
                 ON CONFLICT (user_id) DO UPDATE
                 SET fixed_expense_kinds = excluded.fixed_expense_kinds,
                     fixed_expenses_currency = excluded.fixed_expenses_currency,
                     fixed_expenses_total = excluded.fixed_expenses_total,
                     updated_at = excluded.updated_at",
                user,
                columns.kinds.as_deref(),
                columns.currency,
                columns.total,
                now,
            )
            .execute(&mut *connection)
            .await
        }
        StepAnswer::BudgetPlan(choice) => {
            let columns = PlanColumns::from(*choice);
            sqlx::query!(
                "INSERT INTO barras.financial_profiles
                     (user_id, budget_plan, spending_percent, saving_percent, investing_percent,
                      created_at, updated_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $6)
                 ON CONFLICT (user_id) DO UPDATE
                 SET budget_plan = excluded.budget_plan,
                     spending_percent = excluded.spending_percent,
                     saving_percent = excluded.saving_percent,
                     investing_percent = excluded.investing_percent,
                     updated_at = excluded.updated_at",
                user,
                columns.plan,
                columns.spending,
                columns.saving,
                columns.investing,
                now,
            )
            .execute(&mut *connection)
            .await
        }
        StepAnswer::Goals(goals) => {
            let goals = codes(goals.as_ref().map(Goals::as_slice));
            sqlx::query!(
                "INSERT INTO barras.financial_profiles (user_id, goals, created_at, updated_at)
                 VALUES ($1, $2, $3, $3)
                 ON CONFLICT (user_id) DO UPDATE
                 SET goals = excluded.goals, updated_at = excluded.updated_at",
                user,
                goals.as_deref(),
                now,
            )
            .execute(&mut *connection)
            .await
        }
    };
    written.map_err(database)?;
    Ok(())
}

/// A person's place in onboarding, as `barras.user_settings` holds it.
struct ProgressRow {
    onboarding_last_step: i16,
    onboarding_completed_at: Option<OffsetDateTime>,
}

impl TryFrom<ProgressRow> for Progress {
    type Error = StoreError;

    fn try_from(row: ProgressRow) -> Result<Self, Self::Error> {
        let last_step = u8::try_from(row.onboarding_last_step).map_err(|_| unreadable(SETTINGS))?;
        Progress::new(last_step, row.onboarding_completed_at).map_err(|_| unreadable(SETTINGS))
    }
}

/// A person's onboarding as the read joins it: a column is null where the step has no answer,
/// and every column of a table is null where the person has no row in it.
struct OnboardingRow {
    display_currency: Option<String>,
    onboarding_last_step: Option<i16>,
    onboarding_completed_at: Option<OffsetDateTime>,
    cryptos: Option<Vec<String>>,
    stock_interest: Option<String>,
    institutions: Option<Vec<String>>,
    income_currency: Option<String>,
    net_income: Option<Decimal>,
    gross_income: Option<Decimal>,
    fixed_expense_kinds: Option<Vec<String>>,
    fixed_expenses_currency: Option<String>,
    fixed_expenses_total: Option<Decimal>,
    budget_plan: Option<String>,
    spending_percent: Option<i16>,
    saving_percent: Option<i16>,
    investing_percent: Option<i16>,
    goals: Option<Vec<String>>,
}

impl From<Onboarding> for OnboardingRow {
    fn from(onboarding: Onboarding) -> Self {
        let income = IncomeColumns::from(onboarding.income);
        let expenses = ExpenseColumns::from(onboarding.fixed_expenses.as_ref());
        let plan = PlanColumns::from(onboarding.budget_plan);
        let preferences = onboarding.preferences;
        Self {
            display_currency: preferences
                .display_currency
                .map(|currency| currency.as_str().to_owned()),
            onboarding_last_step: Some(i16::from(onboarding.progress.last_step())),
            onboarding_completed_at: onboarding.progress.completed_at(),
            cryptos: codes(preferences.cryptos.as_ref().map(Picks::as_slice)),
            stock_interest: preferences
                .stock_interest
                .map(|interest| interest.code().to_owned()),
            institutions: codes(onboarding.institutions.as_ref().map(Picks::as_slice)),
            income_currency: income.currency,
            net_income: income.net,
            gross_income: income.gross,
            fixed_expense_kinds: expenses.kinds,
            fixed_expenses_currency: expenses.currency,
            fixed_expenses_total: expenses.total,
            budget_plan: plan.plan.map(str::to_owned),
            spending_percent: plan.spending,
            saving_percent: plan.saving,
            investing_percent: plan.investing,
            goals: codes(onboarding.goals.as_ref().map(Goals::as_slice)),
        }
    }
}

impl TryFrom<OnboardingRow> for Onboarding {
    type Error = SettingsError;

    fn try_from(row: OnboardingRow) -> Result<Self, Self::Error> {
        // A person with no row of settings has not started.
        let progress = Progress::try_from(ProgressRow {
            onboarding_last_step: row.onboarding_last_step.unwrap_or(0),
            onboarding_completed_at: row.onboarding_completed_at,
        })?;
        Ok(Self {
            progress,
            preferences: preferences(row.display_currency, row.cryptos, row.stock_interest)?,
            institutions: picks(row.institutions)?,
            income: income(row.income_currency, row.net_income, row.gross_income)?,
            fixed_expenses: fixed_expenses(
                row.fixed_expense_kinds,
                row.fixed_expenses_currency,
                row.fixed_expenses_total,
            )?,
            budget_plan: plan_choice(
                row.budget_plan.as_deref(),
                [
                    row.spending_percent,
                    row.saving_percent,
                    row.investing_percent,
                ],
            )?,
            goals: goals(row.goals)?,
        })
    }
}

/// Step 4's columns.
struct IncomeColumns {
    currency: Option<String>,
    net: Option<Decimal>,
    gross: Option<Decimal>,
}

impl From<Option<Income>> for IncomeColumns {
    fn from(income: Option<Income>) -> Self {
        Self {
            currency: income.map(|income| income.currency().as_str().to_owned()),
            net: income.map(Income::net),
            gross: income.and_then(Income::gross),
        }
    }
}

/// Step 5's columns.
struct ExpenseColumns {
    kinds: Option<Vec<String>>,
    currency: Option<String>,
    total: Option<Decimal>,
}

impl From<Option<&FixedExpenses>> for ExpenseColumns {
    fn from(expenses: Option<&FixedExpenses>) -> Self {
        Self {
            kinds: codes(expenses.map(|expenses| expenses.kinds().as_slice())),
            currency: expenses.map(|expenses| expenses.currency().as_str().to_owned()),
            total: expenses.map(FixedExpenses::total),
        }
    }
}

/// Step 6's columns: a fixed plan's split is stored with it, as a custom one is, so that the
/// table holds the four together.
struct PlanColumns {
    plan: Option<&'static str>,
    spending: Option<i16>,
    saving: Option<i16>,
    investing: Option<i16>,
}

impl From<Option<PlanChoice>> for PlanColumns {
    fn from(choice: Option<PlanChoice>) -> Self {
        let split = choice.map(PlanChoice::split);
        Self {
            plan: choice.map(|choice| choice.plan().code()),
            spending: split.map(|split| i16::from(split.spending)),
            saving: split.map(|split| i16::from(split.saving)),
            investing: split.map(|split| i16::from(split.investing)),
        }
    }
}

fn unreadable(table: &'static str) -> StoreError {
    StoreError::Unreadable { table }
}

/// The codes of a list, in its order; `None` where the step has no answer.
fn codes<T: FixedCode>(items: Option<&[T]>) -> Option<Vec<String>> {
    items.map(|items| items.iter().map(|item| item.code().to_owned()).collect())
}

/// The items of stored codes. A code is read as a stored answer is, so a retired one still reads.
fn items<T: FixedCode>(codes: &[String]) -> Result<Vec<T>, StoreError> {
    codes
        .iter()
        .map(|code| fixed_code::read::<T>(code).map_err(|_| unreadable(PROFILES)))
        .collect()
}

fn picks<T: FixedCode + PartialEq>(
    codes: Option<Vec<String>>,
) -> Result<Option<Picks<T>>, StoreError> {
    codes
        .map(|codes| Picks::new(items(&codes)?).map_err(|_| unreadable(PROFILES)))
        .transpose()
}

fn goals(codes: Option<Vec<String>>) -> Result<Option<Goals>, StoreError> {
    codes
        .map(|codes| Goals::new(items(&codes)?).map_err(|_| unreadable(PROFILES)))
        .transpose()
}

/// A stored currency, read by its shape alone, never against the list a person picks from: so one
/// the table lists and the list lacks, as a currency dropped from the list leaves, still reads.
fn currency(code: &str, table: &'static str) -> Result<Currency, StoreError> {
    Currency::new(code).map_err(|_| unreadable(table))
}

/// Step 2's answers; the display currency is the one of them that `barras.user_settings` holds.
fn preferences(
    display_currency: Option<String>,
    cryptos: Option<Vec<String>>,
    stock_interest: Option<String>,
) -> Result<Preferences, StoreError> {
    Ok(Preferences {
        display_currency: display_currency
            .as_deref()
            .map(|code| currency(code, SETTINGS))
            .transpose()?,
        cryptos: picks(cryptos)?,
        stock_interest: stock_interest
            .as_deref()
            .map(fixed_code::read::<StockInterest>)
            .transpose()
            .map_err(|_| unreadable(PROFILES))?,
    })
}

fn income(
    currency_code: Option<String>,
    net: Option<Decimal>,
    gross: Option<Decimal>,
) -> Result<Option<Income>, StoreError> {
    match (currency_code, net, gross) {
        (None, None, None) => Ok(None),
        (Some(code), Some(net), gross) => Income::new(currency(&code, PROFILES)?, net, gross)
            .map(Some)
            .map_err(|_| unreadable(PROFILES)),
        _ => Err(unreadable(PROFILES)),
    }
}

fn fixed_expenses(
    kinds: Option<Vec<String>>,
    currency_code: Option<String>,
    total: Option<Decimal>,
) -> Result<Option<FixedExpenses>, StoreError> {
    match (picks(kinds)?, currency_code, total) {
        (None, None, None) => Ok(None),
        (Some(kinds), Some(code), Some(total)) => {
            FixedExpenses::new(kinds, currency(&code, PROFILES)?, total)
                .map(Some)
                .map_err(|_| unreadable(PROFILES))
        }
        _ => Err(unreadable(PROFILES)),
    }
}

/// A plan reads back with the split stored beside it, whatever the plan: a fixed plan's is the
/// plan's own when it was saved, which a later change of the plan's split does not rewrite.
fn plan_choice(
    plan: Option<&str>,
    [spending, saving, investing]: [Option<i16>; 3],
) -> Result<Option<PlanChoice>, StoreError> {
    let Some(plan) = plan else {
        let no_split = spending.is_none() && saving.is_none() && investing.is_none();
        return if no_split {
            Ok(None)
        } else {
            Err(unreadable(PROFILES))
        };
    };
    let plan = fixed_code::read::<BudgetPlan>(plan).map_err(|_| unreadable(PROFILES))?;
    let share = |share: Option<i16>| {
        share
            .map(u8::try_from)
            .transpose()
            .map_err(|_| unreadable(PROFILES))
    };
    PlanChoice::read(plan, share(spending)?, share(saving)?, share(investing)?)
        .map(Some)
        .map_err(|_| unreadable(PROFILES))
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use barras_settings::domain::budget_plan::Split;
    use barras_settings::domain::crypto::Crypto;
    use barras_settings::domain::expense_kind::ExpenseKind;
    use barras_settings::domain::goal::Goal;
    use barras_settings::domain::institution::Institution;

    use super::*;

    fn at() -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap()
    }

    /// An amount in cents, as the API's money has at most two decimals.
    fn cents(cents: i64) -> Decimal {
        Decimal::new(cents, 2)
    }

    fn picks<T: PartialEq>(items: Vec<T>) -> Picks<T> {
        Picks::new(items).unwrap()
    }

    fn every_answer() -> Onboarding {
        Onboarding {
            progress: Progress::new(7, Some(at())).unwrap(),
            preferences: Preferences {
                display_currency: Some(Currency::USD),
                cryptos: Some(picks(vec![Crypto::Sol, Crypto::Btc])),
                stock_interest: Some(StockInterest::Interested),
            },
            institutions: Some(picks(vec![Institution::Nu, Institution::Bancolombia])),
            income: Some(
                Income::new(Currency::COP, cents(450_000_050), Some(cents(520_000_000))).unwrap(),
            ),
            fixed_expenses: Some(
                FixedExpenses::new(
                    picks(vec![ExpenseKind::Housing, ExpenseKind::Debt]),
                    Currency::COP,
                    cents(180_000_000),
                )
                .unwrap(),
            ),
            budget_plan: Some(
                PlanChoice::new(BudgetPlan::Custom, Some(40), Some(30), Some(30)).unwrap(),
            ),
            goals: Some(Goals::new(vec![Goal::GrowMoney, Goal::GetOutOfDebt]).unwrap()),
        }
    }

    fn listed(codes: &Option<Vec<String>>) -> Option<Vec<&str>> {
        codes
            .as_ref()
            .map(|codes| codes.iter().map(String::as_str).collect())
    }

    #[test]
    fn an_onboarding_with_every_answer_round_trips_through_its_row() {
        let row = OnboardingRow::from(every_answer());
        assert_eq!(row.display_currency.as_deref(), Some("USD"));
        assert_eq!(row.onboarding_last_step, Some(7));
        assert_eq!(row.onboarding_completed_at, Some(at()));
        assert_eq!(listed(&row.cryptos), Some(vec!["sol", "btc"]));
        assert_eq!(row.stock_interest.as_deref(), Some("interested"));
        assert_eq!(listed(&row.institutions), Some(vec!["nu", "bancolombia"]));
        assert_eq!(row.income_currency.as_deref(), Some("COP"));
        assert_eq!(row.net_income, Some(cents(450_000_050)));
        assert_eq!(row.gross_income, Some(cents(520_000_000)));
        assert_eq!(
            listed(&row.fixed_expense_kinds),
            Some(vec!["housing", "debt"])
        );
        assert_eq!(row.fixed_expenses_currency.as_deref(), Some("COP"));
        assert_eq!(row.fixed_expenses_total, Some(cents(180_000_000)));
        assert_eq!(row.budget_plan.as_deref(), Some("custom"));
        let split = (
            row.spending_percent,
            row.saving_percent,
            row.investing_percent,
        );
        assert_eq!(split, (Some(40), Some(30), Some(30)));
        assert_eq!(
            listed(&row.goals),
            Some(vec!["grow_money", "get_out_of_debt"])
        );
        assert_eq!(Onboarding::try_from(row).unwrap(), every_answer());
    }

    #[test]
    fn the_onboarding_of_a_new_person_round_trips_through_a_row_of_nulls() {
        let row = OnboardingRow::from(Onboarding::new_person());
        assert_eq!(row.onboarding_last_step, Some(0));
        let nulls = [
            row.display_currency.is_none(),
            row.onboarding_completed_at.is_none(),
            row.cryptos.is_none(),
            row.stock_interest.is_none(),
            row.institutions.is_none(),
            row.income_currency.is_none(),
            row.net_income.is_none(),
            row.gross_income.is_none(),
            row.fixed_expense_kinds.is_none(),
            row.fixed_expenses_currency.is_none(),
            row.fixed_expenses_total.is_none(),
            row.budget_plan.is_none(),
            row.spending_percent.is_none(),
            row.saving_percent.is_none(),
            row.investing_percent.is_none(),
            row.goals.is_none(),
        ];
        assert_eq!(nulls, [true; 16]);
        assert_eq!(Onboarding::try_from(row).unwrap(), Onboarding::new_person());
    }

    #[test]
    fn a_person_without_a_row_of_settings_has_not_started() {
        let row = OnboardingRow {
            onboarding_last_step: None,
            ..OnboardingRow::from(Onboarding::new_person())
        };
        assert_eq!(Onboarding::try_from(row).unwrap(), Onboarding::new_person());
    }

    #[test]
    fn each_step_answered_alone_round_trips_through_its_row() {
        let new_person = Onboarding::new_person;
        let fixed = |plan| PlanChoice::new(plan, None, None, None).unwrap();
        let each = [
            Onboarding {
                progress: Progress::new(4, None).unwrap(),
                ..new_person()
            },
            Onboarding {
                preferences: Preferences {
                    display_currency: Some(Currency::EUR),
                    cryptos: Some(picks(Vec::new())),
                    stock_interest: None,
                },
                ..new_person()
            },
            Onboarding {
                preferences: Preferences {
                    display_currency: None,
                    cryptos: None,
                    stock_interest: Some(StockInterest::NotNow),
                },
                ..new_person()
            },
            Onboarding {
                institutions: Some(picks(Vec::new())),
                ..new_person()
            },
            Onboarding {
                institutions: Some(picks(vec![Institution::Trii])),
                ..new_person()
            },
            Onboarding {
                income: Some(Income::new(Currency::VES, cents(1), None).unwrap()),
                ..new_person()
            },
            Onboarding {
                fixed_expenses: Some(
                    FixedExpenses::new(picks(Vec::new()), Currency::EUR, cents(1)).unwrap(),
                ),
                ..new_person()
            },
            Onboarding {
                budget_plan: Some(fixed(BudgetPlan::Balanced)),
                ..new_person()
            },
            Onboarding {
                budget_plan: Some(fixed(BudgetPlan::Saver)),
                ..new_person()
            },
            Onboarding {
                budget_plan: Some(fixed(BudgetPlan::Investor)),
                ..new_person()
            },
            Onboarding {
                budget_plan: Some(
                    PlanChoice::new(BudgetPlan::Custom, Some(60), Some(0), Some(40)).unwrap(),
                ),
                ..new_person()
            },
            Onboarding {
                goals: Some(Goals::new(vec![Goal::SaveForGoal]).unwrap()),
                ..new_person()
            },
            Onboarding {
                goals: Some(Goals::new(Goal::ALL.to_vec()).unwrap()),
                ..new_person()
            },
        ];
        for onboarding in each {
            let row = OnboardingRow::from(onboarding.clone());
            assert_eq!(Onboarding::try_from(row).unwrap(), onboarding);
        }
    }

    #[test]
    fn a_fixed_plan_is_stored_with_its_split_and_reads_back_with_the_split_its_row_holds() {
        let saver = PlanChoice::new(BudgetPlan::Saver, None, None, None).unwrap();
        let mut row = OnboardingRow::from(Onboarding {
            budget_plan: Some(saver),
            ..Onboarding::new_person()
        });
        let split = (
            row.spending_percent,
            row.saving_percent,
            row.investing_percent,
        );
        assert_eq!(split, (Some(55), Some(35), Some(10)));

        // As a row saved before the plan's split changed holds it.
        row.spending_percent = Some(60);
        row.saving_percent = Some(25);
        row.investing_percent = Some(15);
        let read = Onboarding::try_from(row).unwrap().budget_plan.unwrap();
        let stored = Split {
            spending: 60,
            saving: 25,
            investing: 15,
        };
        assert_eq!((read.plan(), read.split()), (BudgetPlan::Saver, stored));
    }

    #[test]
    fn no_plan_with_one_share_stored_is_unreadable() {
        for shares in [
            [Some(40), None, None],
            [None, Some(40), None],
            [None, None, Some(40)],
        ] {
            let read = plan_choice(None, shares);
            assert!(
                matches!(read, Err(StoreError::Unreadable { table: PROFILES })),
                "{shares:?}"
            );
        }
    }

    fn texts(codes: &[&str]) -> Option<Vec<String>> {
        Some(codes.iter().map(|code| (*code).to_owned()).collect())
    }

    #[test]
    fn a_stored_currency_the_list_lacks_reads() {
        let gbp = Currency::new("GBP").unwrap();
        let mut row = OnboardingRow::from(every_answer());
        row.display_currency = Some("GBP".to_owned());
        row.income_currency = Some("GBP".to_owned());
        row.fixed_expenses_currency = Some("GBP".to_owned());

        let read = Onboarding::try_from(row).unwrap();

        let currencies = (
            read.preferences.display_currency,
            read.income.map(Income::currency),
            read.fixed_expenses.as_ref().map(FixedExpenses::currency),
        );
        assert_eq!(currencies, (Some(gbp), Some(gbp), Some(gbp)));
    }

    #[test]
    fn a_row_with_a_value_its_type_refuses_is_unreadable_and_names_its_table() {
        let settings: [fn(&mut OnboardingRow); 4] = [
            |row| row.display_currency = Some("usd".to_owned()),
            |row| row.onboarding_last_step = Some(8),
            |row| row.onboarding_last_step = Some(-1),
            // Finished before the name.
            |row| row.onboarding_last_step = Some(0),
        ];
        let profiles: [fn(&mut OnboardingRow); 24] = [
            |row| row.cryptos = texts(&["btc", "btc"]),
            |row| row.cryptos = texts(&["doge"]),
            |row| row.stock_interest = Some("maybe".to_owned()),
            |row| row.institutions = texts(&["Nu"]),
            |row| row.income_currency = None,
            |row| row.income_currency = Some("cop".to_owned()),
            |row| row.net_income = None,
            |row| row.net_income = Some(Decimal::ZERO),
            |row| row.gross_income = Some(Decimal::ONE),
            |row| row.fixed_expense_kinds = None,
            |row| row.fixed_expense_kinds = texts(&["housing", "housing"]),
            |row| row.fixed_expense_kinds = texts(&["rent"]),
            |row| row.fixed_expenses_currency = None,
            |row| row.fixed_expenses_currency = Some("COPS".to_owned()),
            |row| row.fixed_expenses_total = None,
            |row| row.fixed_expenses_total = Some(Decimal::ZERO),
            |row| row.budget_plan = Some("fancy".to_owned()),
            |row| row.budget_plan = None,
            |row| row.spending_percent = None,
            |row| row.spending_percent = Some(45),
            |row| row.spending_percent = Some(-40),
            |row| row.goals = Some(Vec::new()),
            |row| row.goals = texts(&["grow_money", "grow_money"]),
            |row| {
                row.goals = texts(&[
                    "control_spending",
                    "save_for_goal",
                    "grow_money",
                    "get_out_of_debt",
                    "grow_money",
                ]);
            },
        ];
        let tables = [
            ("user_settings", settings.as_slice()),
            ("financial_profiles", profiles.as_slice()),
        ];
        for (table, broken) in tables {
            for breaks in broken {
                let mut row = OnboardingRow::from(every_answer());
                breaks(&mut row);
                let error = Onboarding::try_from(row).unwrap_err();
                assert_eq!(error.code(), "SETTINGS_UNAVAILABLE");
                let cause = std::error::Error::source(&error).map(ToString::to_string);
                assert_eq!(
                    cause,
                    Some(format!("a row of barras.{table} cannot be read"))
                );
            }
        }
    }
}
