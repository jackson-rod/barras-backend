//! Goals' `Places`, bridged to capital, which keeps a person's accounts and investments (BAR-50 spec
//! §3.8; BAR-51 plan R5): a module depends on no other, so the composition root hands each call of
//! the port to capital's use case.

use std::collections::BTreeMap;

use async_trait::async_trait;
use barras_capital::application::{GetPlaceCurrencies, GetPlaces};
use barras_capital::domain::account_kind::AccountKind;
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::{account, investment, place};
use barras_goals::domain::errors::GoalsError;
use barras_goals::domain::place::{AccountId, InvestmentId, Place, PlaceId};
use barras_goals::ports::Places;
use barras_kernel::{Currency, UserId};

/// The accounts and the investments of capital.
pub(crate) struct PlacesInCapital {
    pub(crate) places: GetPlaces,
    pub(crate) currencies: GetPlaceCurrencies,
}

#[async_trait]
impl Places for PlacesInCapital {
    async fn of(&self, user: UserId, ids: &[PlaceId]) -> Result<Vec<Place>, GoalsError> {
        let ids: Vec<place::PlaceId> = ids.iter().copied().map(in_capital).collect();
        let places = self.places.execute(user, &ids).await.map_err(unavailable)?;
        Ok(places.into_iter().map(in_goals).collect())
    }

    async fn currencies(
        &self,
        user: UserId,
        ids: &[PlaceId],
    ) -> Result<BTreeMap<PlaceId, Currency>, GoalsError> {
        let ids: Vec<place::PlaceId> = ids.iter().copied().map(in_capital).collect();
        let found = self.currencies.execute(user, &ids).await;
        let found = found.map_err(unavailable)?.into_iter();
        Ok(found
            .map(|(id, currency)| (of_capital(id), currency))
            .collect())
    }
}

fn unavailable(cause: CapitalError) -> GoalsError {
    GoalsError::Unavailable(Box::new(cause))
}

fn in_capital(id: PlaceId) -> place::PlaceId {
    match id {
        PlaceId::Account(id) => {
            place::PlaceId::Account(account::AccountId::from_uuid(id.as_uuid()))
        }
        PlaceId::Investment(id) => {
            place::PlaceId::Investment(investment::InvestmentId::from_uuid(id.as_uuid()))
        }
    }
}

fn of_capital(id: place::PlaceId) -> PlaceId {
    match id {
        place::PlaceId::Account(id) => PlaceId::Account(AccountId::from_uuid(id.as_uuid())),
        place::PlaceId::Investment(id) => {
            PlaceId::Investment(InvestmentId::from_uuid(id.as_uuid()))
        }
    }
}

fn in_goals(place: place::Place) -> Place {
    // What a credit card holds is owed, so no money of a goal is in one (BAR-50 spec §3.3).
    let takes_goals = place.kind != place::PlaceKind::Account(AccountKind::CreditCard);
    Place {
        id: of_capital(place.id),
        currency: place.currency,
        takes_goals,
        holds: place.holds,
        is_archived: place.is_archived,
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use barras_capital::application::{
        ArchiveAccountInput, CreateAccountInput, CreateInvestmentInput,
    };
    use barras_capital::domain::asset_class::AssetClass;
    use barras_capital::domain::balance::Balance;
    use barras_capital::domain::name::Name;
    use barras_capital::testing::Fakes;
    use barras_kernel::{AppError as _, Clock as _, Figure, Institution, Money, uuid_at};

    use super::*;

    fn bridge(fakes: &Fakes) -> PlacesInCapital {
        PlacesInCapital {
            places: fakes.get_places(),
            currencies: fakes.get_place_currencies(),
        }
    }

    async fn account(fakes: &Fakes, user: UserId, kind: AccountKind, balance: &str) -> PlaceId {
        let institution = (kind != AccountKind::Cash).then_some(Institution::Bancolombia);
        let input = CreateAccountInput {
            user,
            id: account::AccountId::from_uuid(uuid_at(fakes.clock.now())),
            name: Name::parse("Ahorros").unwrap(),
            kind,
            institution,
            currency: Currency::COP,
            balance: Balance::new(Money::parse_amount(balance).unwrap()).unwrap(),
        };
        let made = fakes.create_account().execute(input).await;
        of_capital(place::PlaceId::Account(made.unwrap().into_record().id))
    }

    /// Crypto in dollars, which follows an instrument and holds nothing.
    async fn coins(fakes: &Fakes, user: UserId) -> PlaceId {
        let input = CreateInvestmentInput {
            user,
            id: investment::InvestmentId::from_uuid(uuid_at(fakes.clock.now())),
            name: Name::parse("BTC").unwrap(),
            class: AssetClass::Crypto,
            institution: Institution::Binance,
            currency: Currency::USD,
            instrument: Some(fakes.list_coin()),
        };
        let made = fakes.create_investment().execute(input).await;
        of_capital(place::PlaceId::Investment(made.unwrap().into_record().id))
    }

    fn figure(units: &str) -> Figure {
        Figure::of_sum(Money::parse_amount(units).unwrap()).unwrap()
    }

    #[tokio::test]
    async fn every_kind_of_place_but_a_credit_card_takes_goals() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        for kind in [
            AccountKind::Bank,
            AccountKind::Cash,
            AccountKind::CreditCard,
        ] {
            let id = account(&fakes, user, kind, "5").await;
            let found = bridge(&fakes).of(user, &[id]).await.unwrap();
            let expected = Place {
                id,
                currency: Currency::COP,
                takes_goals: kind != AccountKind::CreditCard,
                holds: figure("5"),
                is_archived: false,
            };
            assert_eq!(found, [expected]);
        }
        let id = coins(&fakes, user).await;
        let found = bridge(&fakes).of(user, &[id]).await.unwrap();
        assert_eq!((found[0].id, found[0].takes_goals), (id, true));
        assert_eq!(found[0].currency, Currency::USD);
    }

    #[tokio::test]
    async fn an_archived_place_says_so_and_another_person_s_is_left_out() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = account(&fakes, user, AccountKind::Cash, "0").await;
        let place::PlaceId::Account(account) = in_capital(id) else {
            panic!("it is an account")
        };
        let archive = ArchiveAccountInput { user, id: account };
        fakes.archive_account().execute(archive).await.unwrap();
        let places = bridge(&fakes);
        assert!(places.of(user, &[id]).await.unwrap()[0].is_archived);
        let another = UserId::generate();
        assert_eq!(places.of(another, &[id]).await.unwrap(), []);
        assert_eq!(
            places.currencies(another, &[id]).await.unwrap(),
            BTreeMap::new()
        );
    }

    #[tokio::test]
    async fn an_outage_of_the_prices_stops_the_places_and_not_their_currencies() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = coins(&fakes, user).await;
        let places = bridge(&fakes);
        fakes.prices.outage.set(true);
        let error = places.of(user, &[id]).await.unwrap_err();
        assert_eq!(error.code(), GoalsError::UNAVAILABLE);
        assert!(error.source().is_some());
        let found = places.currencies(user, &[id]).await.unwrap();
        assert_eq!(found, BTreeMap::from([(id, Currency::USD)]));

        fakes.investments.outage.set(true);
        let error = places.currencies(user, &[id]).await.unwrap_err();
        assert_eq!(error.code(), GoalsError::UNAVAILABLE);
        assert!(error.source().is_some());
    }
}
