//! `TransferPage`: the query of `GET /api/v1/transfers`.

use barras_capital::application::ListTransfersInput;
use barras_capital::domain::account::AccountId;
use barras_capital::domain::transfer::TransferKey;
use barras_kernel::{PageLimit, UserId};
use garde::Validate;
use serde::Deserialize;

use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// Which of the person's transfers to read, and which page. The handler documents each parameter.
#[derive(Deserialize, Validate)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TransferPage {
    // Judged all together, not by garde rules, which would answer before the others.
    #[garde(skip)]
    account: Option<String>,
    #[garde(skip)]
    limit: Option<u32>,
    #[garde(skip)]
    after: Option<String>,
}

impl TransferPage {
    pub(crate) fn into_input(self, user: UserId) -> Result<ListTransfersInput, ApiError> {
        let mut refusals = Refusals::default();
        let account = refusals.optional(self.account, |refusals, account| {
            refusals.read("account", AccountId::parse(account), IS_NOT_VALID)
        });
        let limit = refusals.optional(self.limit, |refusals, limit| {
            refusals.read("limit", PageLimit::new(*limit), IS_NOT_VALID)
        });
        let after = refusals.optional(self.after, |refusals, after| {
            refusals.read("after", TransferKey::decode(after), IS_NOT_VALID)
        });
        let input = account
            .zip(limit)
            .zip(after)
            .map(|((account, limit), after)| ListTransfersInput {
                user,
                account,
                limit: limit.unwrap_or(PageLimit::DEFAULT),
                after,
            });
        refusals.finish(input)
    }
}
