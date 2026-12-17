//! `SetAccountDetails`: a signed-in user's name and phone number, which onboarding's first step
//! saves (BAR-96 spec §3.4).

use std::sync::Arc;

use barras_kernel::{PersonName, PhoneNumber, UserId};

use crate::domain::errors::IdentityError;
use crate::ports::AccountStore;

/// What `SetAccountDetails` takes: the user, their name, and their phone number if they gave one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetAccountDetailsInput {
    pub user: UserId,
    pub name: PersonName,
    pub phone: Option<PhoneNumber>,
}

/// Sets the name and the phone number together, whole: a phone number left out clears the one
/// kept, so the app sends both every time.
pub struct SetAccountDetails {
    pub accounts: Arc<dyn AccountStore>,
}

impl SetAccountDetails {
    pub async fn execute(&self, input: SetAccountDetailsInput) -> Result<(), IdentityError> {
        self.accounts
            .set_details(input.user, &input.name, input.phone.as_ref())
            .await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;
    use crate::domain::email_address::EmailAddress;
    use crate::testing::Fakes;

    fn name(text: &str) -> PersonName {
        PersonName::parse(text).unwrap()
    }

    fn phone(text: &str) -> PhoneNumber {
        PhoneNumber::parse(text).unwrap()
    }

    async fn signed_in(fakes: &Fakes) -> UserId {
        fakes
            .sign_in(&EmailAddress::parse("ana@example.com").unwrap())
            .await
            .unwrap()
            .user
            .id
    }

    #[tokio::test]
    async fn the_name_and_the_phone_number_are_kept_and_me_answers_them() {
        let fakes = Fakes::default();
        let user = signed_in(&fakes).await;

        fakes
            .set_account_details()
            .execute(SetAccountDetailsInput {
                user,
                name: name("Ana María"),
                phone: Some(phone("+573001234567")),
            })
            .await
            .unwrap();

        let me = fakes.get_me().execute(user).await.unwrap();
        assert_eq!(me.name, Some(name("Ana María")));
        assert_eq!(me.phone, Some(phone("+573001234567")));
    }

    #[tokio::test]
    async fn a_later_call_without_the_phone_number_clears_it() {
        let fakes = Fakes::default();
        let user = signed_in(&fakes).await;
        let set = fakes.set_account_details();

        set.execute(SetAccountDetailsInput {
            user,
            name: name("Ana"),
            phone: Some(phone("+573001234567")),
        })
        .await
        .unwrap();
        set.execute(SetAccountDetailsInput {
            user,
            name: name("Ana María"),
            phone: None,
        })
        .await
        .unwrap();

        let me = fakes.get_me().execute(user).await.unwrap();
        assert_eq!(me.name, Some(name("Ana María")));
        assert_eq!(me.phone, None);
    }

    #[tokio::test]
    async fn a_new_person_has_neither() {
        let fakes = Fakes::default();
        let user = signed_in(&fakes).await;

        let me = fakes.get_me().execute(user).await.unwrap();

        assert_eq!((me.name, me.phone), (None, None));
    }

    #[tokio::test]
    async fn a_store_that_is_down_or_a_user_without_an_account_is_unavailable() {
        let fakes = Fakes::default();
        let user = signed_in(&fakes).await;
        let input = |user| SetAccountDetailsInput {
            user,
            name: name("Ana"),
            phone: None,
        };

        let missing = fakes
            .set_account_details()
            .execute(input(UserId::generate()))
            .await;
        fakes.database.outage.set(true);
        let down = fakes.set_account_details().execute(input(user)).await;
        fakes.database.outage.set(false);

        assert_eq!(missing.unwrap_err().code(), "IDENTITY_UNAVAILABLE");
        assert_eq!(down.unwrap_err().code(), "IDENTITY_UNAVAILABLE");
        assert_eq!(fakes.get_me().execute(user).await.unwrap().name, None);
    }
}
