//! The accounts and the investments that ids name, for the two reads of a person's places (BAR-51
//! plan R5).

use barras_kernel::{UserId, both};

use crate::domain::account::{Account, AccountId};
use crate::domain::errors::CapitalError;
use crate::domain::investment::{Investment, InvestmentId};
use crate::domain::place::{Kept, PlaceId};
use crate::ports::{AccountStore, InvestmentStore};

/// The person's accounts and investments among `ids`, archived or not, in one query each, and none
/// for the kind that no id is of.
pub(in crate::application) async fn kept_places(
    accounts: &dyn AccountStore,
    investments: &dyn InvestmentStore,
    user: UserId,
    ids: &[PlaceId],
) -> Result<(Vec<Kept<Account>>, Vec<Kept<Investment>>), CapitalError> {
    let account_ids: Vec<AccountId> = ids
        .iter()
        .filter_map(|id| match id {
            PlaceId::Account(id) => Some(*id),
            PlaceId::Investment(_) => None,
        })
        .collect();
    let investment_ids: Vec<InvestmentId> = ids
        .iter()
        .filter_map(|id| match id {
            PlaceId::Investment(id) => Some(*id),
            PlaceId::Account(_) => None,
        })
        .collect();
    let read_accounts = async {
        if account_ids.is_empty() {
            return Ok(Vec::new());
        }
        accounts.among(user, &account_ids).await
    };
    let read_investments = async {
        if investment_ids.is_empty() {
            return Ok(Vec::new());
        }
        investments.among(user, &investment_ids).await
    };
    let (accounts, investments) = both(read_accounts, read_investments).await;
    Ok((accounts?, investments?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::tests::assert_unavailable;
    use crate::testing::Fakes;

    #[tokio::test]
    async fn a_kind_that_no_id_is_of_is_not_read() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = [PlaceId::Account(AccountId::generate())];
        let investment = [PlaceId::Investment(InvestmentId::generate())];
        let read = |ids| kept_places(&*fakes.accounts, &*fakes.investments, user, ids);

        fakes.investments.outage.set(true);
        assert_eq!(read(&account).await.unwrap(), (vec![], vec![]));
        assert_unavailable(read(&investment).await);

        fakes.investments.outage.set(false);
        fakes.accounts.outage.set(true);
        assert_eq!(read(&investment).await.unwrap(), (vec![], vec![]));
        assert_unavailable(read(&account).await);
    }
}
