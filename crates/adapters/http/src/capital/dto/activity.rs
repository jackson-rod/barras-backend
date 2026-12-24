//! `Activity`: a movement with the investment it belongs to, a transaction with its account, or a
//! transfer with both of its accounts, as Home's route answers it.

use barras_capital::domain::activity;
use barras_kernel::fixed_code::FixedCode;
use serde::Serialize;
use utoipa::ToSchema;

use super::transaction_details::TransactionCategory;
use crate::timestamp::Timestamp;

/// One of the latest things the person did with their money, told apart by `item`: a `movement` of
/// an investment, a `transaction`, an income or an expense, or a `transfer` between two accounts.
// No `Debug`: it holds what a person bought, sold, saved, earned, spent or moved.
#[derive(Serialize, ToSchema)]
#[serde(tag = "item", rename_all = "camelCase")]
pub(crate) enum Activity {
    Movement(MovementActivity),
    Transaction(TransactionActivity),
    Transfer(TransferActivity),
}

/// A movement of the person's latest activity, and the investment it belongs to.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MovementActivity {
    /// The id of the movement.
    #[schema(format = "uuid")]
    id: String,
    /// The id of its investment, which may be archived.
    #[schema(format = "uuid")]
    investment_id: String,
    /// The name of the investment.
    name: String,
    /// The class of the investment: `crypto`, `stocks` or `bank`.
    class: String,
    /// `buy`, `sell`, `dividend`, `deposit`, `withdrawal` or `interest`.
    kind: String,
    /// When it happened, in UTC, to the millisecond.
    #[schema(value_type = String, format = DateTime)]
    occurred_at: Timestamp,
    /// The currency of the investment, and so of `amount`.
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: String,
    /// The money moved, 0 or more, as a decimal string with two places: of a `buy` or a `sell`,
    /// the quantity at its unit price. `null` when that is 10^18 or more.
    #[schema(pattern = r"^[0-9]{1,18}\.[0-9]{2}$")]
    amount: Option<String>,
    /// How much was bought or sold, above zero. `null` for any other kind.
    #[schema(pattern = r"^[0-9]{1,18}(\.[0-9]{1,18})?$")]
    quantity: Option<String>,
}

/// An income or an expense of the person's latest activity, and the account it belongs to. Its note
/// is not here: `GET /api/v1/transactions` gives it.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TransactionActivity {
    /// The id of the transaction.
    #[schema(format = "uuid")]
    id: String,
    /// The id of its account, which may be archived.
    #[schema(format = "uuid")]
    account_id: String,
    /// The name of the account.
    account_name: String,
    /// `income` or `expense`.
    kind: &'static str,
    /// Its category, which may be archived.
    category: TransactionCategory,
    /// When it happened, in UTC, to the millisecond.
    #[schema(value_type = String, format = DateTime)]
    occurred_at: Timestamp,
    /// The currency of the account, and so of `amount`.
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: String,
    /// How much, above zero, as a decimal string with two places.
    #[schema(pattern = r"^[0-9]{1,18}\.[0-9]{2}$")]
    amount: String,
}

/// A transfer of the person's latest activity, and the accounts it went between. Its note is not
/// here: `GET /api/v1/transfers` gives it.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TransferActivity {
    /// The id of the transfer.
    #[schema(format = "uuid")]
    id: String,
    /// The id of the account the money left, which may be archived.
    #[schema(format = "uuid")]
    from_account_id: String,
    /// The name of the account the money left.
    from_account_name: String,
    /// The id of the account the money reached, which may be archived.
    #[schema(format = "uuid")]
    to_account_id: String,
    /// The name of the account the money reached.
    to_account_name: String,
    /// What left, above zero, as a decimal string with two places.
    #[schema(pattern = r"^[0-9]{1,18}\.[0-9]{2}$")]
    sent: String,
    /// The currency of the account the money left, and so of `sent`.
    #[schema(pattern = "^[A-Z]{3}$")]
    sent_currency: String,
    /// What arrived, above zero, as a decimal string with two places: `sent` itself within one
    /// currency.
    #[schema(pattern = r"^[0-9]{1,18}\.[0-9]{2}$")]
    received: String,
    /// The currency of the account the money reached, and so of `received`.
    #[schema(pattern = "^[A-Z]{3}$")]
    received_currency: String,
    /// When it happened, in UTC, to the millisecond.
    #[schema(value_type = String, format = DateTime)]
    occurred_at: Timestamp,
}

impl From<activity::Activity> for Activity {
    fn from(activity: activity::Activity) -> Self {
        match activity {
            activity::Activity::Movement(moved) => Self::Movement(moved.into()),
            activity::Activity::Transaction(done) => Self::Transaction(done.into()),
            activity::Activity::Transfer(done) => Self::Transfer(done.into()),
        }
    }
}

impl From<activity::MovementActivity> for MovementActivity {
    fn from(activity: activity::MovementActivity) -> Self {
        let movement = activity.movement;
        Self {
            id: movement.id().to_string(),
            investment_id: activity.investment.to_string(),
            name: activity.name.as_str().to_owned(),
            class: activity.class.code().to_owned(),
            kind: movement.kind().code().to_owned(),
            occurred_at: movement.occurred_at().into(),
            currency: activity.currency.as_str().to_owned(),
            amount: activity.amount().map(|amount| amount.amount().to_string()),
            quantity: activity.quantity().map(|sold| sold.decimal().to_string()),
        }
    }
}

impl From<activity::TransactionActivity> for TransactionActivity {
    fn from(activity: activity::TransactionActivity) -> Self {
        Self {
            id: activity.id.to_string(),
            account_id: activity.account.to_string(),
            account_name: activity.account_name.as_str().to_owned(),
            kind: activity.category.kind().code(),
            category: TransactionCategory::of(activity.category),
            occurred_at: activity.occurred_at.into(),
            currency: activity.currency.as_str().to_owned(),
            amount: activity.amount.amount().to_string(),
        }
    }
}

impl From<activity::TransferActivity> for TransferActivity {
    fn from(activity: activity::TransferActivity) -> Self {
        let money = activity.money;
        Self {
            id: activity.id.to_string(),
            from_account_id: money.accounts.from().to_string(),
            from_account_name: activity.from_name.as_str().to_owned(),
            to_account_id: money.accounts.to().to_string(),
            to_account_name: activity.to_name.as_str().to_owned(),
            sent: money.sent.amount().to_string(),
            sent_currency: activity.sent_currency.as_str().to_owned(),
            received: money.received.amount().to_string(),
            received_currency: activity.received_currency.as_str().to_owned(),
            occurred_at: activity.occurred_at.into(),
        }
    }
}
