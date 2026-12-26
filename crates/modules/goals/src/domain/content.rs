//! What the app sent to make each of goals' records, as the kernel's `Content` (BAR-50 spec §3.7;
//! ADR-0056). Every text here is pinned by a test: one written another way would refuse the honest
//! repeat of a record that was made before.

use barras_kernel::claim::instant;
use barras_kernel::fixed_code::FixedCode;

use crate::domain::amount::Amount;
use crate::domain::claim::{Content, RecordKind};
use crate::domain::contribution::{ContributionDetails, MoveDetails, MoveIds};
use crate::domain::goal::{GoalId, NewGoal};
use crate::domain::place::PlaceId;

/// A goal as sent.
pub fn of_goal(new: &NewGoal) -> Content {
    Content::of(RecordKind::Goal)
        .field("name", new.name.as_str())
        .field("target", new.target.amount())
        .field("currency", new.currency.as_str())
        .optional("due_on", new.due_on)
}

/// A contribution as sent, its date not yet cut to the clock, and the goal its path named.
pub fn of_contribution(goal: GoalId, details: &ContributionDetails) -> Content {
    let sent = Content::of(RecordKind::Contribution)
        .field("goal", goal)
        .field("kind", details.kind.code())
        .field("amount", details.amount.amount());
    let sent = match details.place {
        PlaceId::Account(id) => sent.field("account", id),
        PlaceId::Investment(id) => sent.field("investment", id),
    };
    sent.optional("place_amount", details.place_amount.map(Amount::amount))
        .field("occurred_at", instant(details.occurred_at))
}

/// A move as sent, and the goal its path named. It is what each of its two ids is claimed with, so it
/// names both.
pub fn of_move(goal: GoalId, ids: MoveIds, details: &MoveDetails) -> Content {
    let sent = Content::of(RecordKind::Contribution)
        .field("goal", goal)
        .field("from_id", ids.from())
        .field("to_id", ids.to())
        .field("amount", details.amount.amount());
    let sent = match details.places.from() {
        PlaceId::Account(id) => sent.field("from_account", id),
        PlaceId::Investment(id) => sent.field("from_investment", id),
    };
    let sent = match details.places.to() {
        PlaceId::Account(id) => sent.field("to_account", id),
        PlaceId::Investment(id) => sent.field("to_investment", id),
    };
    sent.optional("from_amount", details.from_amount.map(Amount::amount))
        .optional("to_amount", details.to_amount.map(Amount::amount))
        .field("occurred_at", instant(details.occurred_at))
}

#[cfg(test)]
mod tests {
    use time::macros::{date, datetime};

    use super::*;
    use crate::domain::amount::tests::amount;
    use crate::domain::contribution::{ContributionId, ContributionKind, MovePlaces};
    use crate::domain::goal::tests::new_goal;
    use crate::domain::place::{AccountId, InvestmentId};

    const ONE: &str = "01a28818-3aaf-72c3-88d2-bee735a927e1";
    const TWO: &str = "01a28818-3aaf-72c3-88d2-bee735a927e2";
    const THREE: &str = "01a28818-3aaf-72c3-88d2-bee735a927e3";

    fn account() -> PlaceId {
        PlaceId::Account(AccountId::parse(TWO).unwrap())
    }

    fn investment() -> PlaceId {
        PlaceId::Investment(InvestmentId::parse(THREE).unwrap())
    }

    #[test]
    fn a_goal_is_written_with_every_field_sent() {
        let mut new = new_goal("1500.5");
        let without_date =
            "record:4=goal\nname:12=Viaje a Cali\ntarget:7=1500.50\ncurrency:3=COP\n";
        assert_eq!(of_goal(&new).as_str(), without_date);
        new.due_on = Some(date!(2027 - 02 - 08));
        let with_date = format!("{without_date}due_on:10=2027-02-08\n");
        assert_eq!(of_goal(&new).as_str(), with_date);
    }

    #[test]
    fn a_contribution_is_written_with_its_goal_and_every_field_sent() {
        let goal = GoalId::parse(ONE).unwrap();
        let add = ContributionDetails {
            kind: ContributionKind::Add,
            amount: amount("5"),
            place: account(),
            place_amount: None,
            occurred_at: datetime!(1970-01-01 00:00:01 UTC),
        };
        assert_eq!(
            of_contribution(goal, &add).as_str(),
            format!(
                "record:12=contribution\ngoal:36={ONE}\nkind:3=add\namount:4=5.00\n\
                 account:36={TWO}\noccurred_at:7=1000000\n"
            )
        );
        let take_back = ContributionDetails {
            kind: ContributionKind::TakeBack,
            place: investment(),
            place_amount: Some(amount("0.25")),
            ..add
        };
        assert_eq!(
            of_contribution(goal, &take_back).as_str(),
            format!(
                "record:12=contribution\ngoal:36={ONE}\nkind:9=take_back\namount:4=5.00\n\
                 investment:36={THREE}\nplace_amount:4=0.25\noccurred_at:7=1000000\n"
            )
        );
    }

    #[test]
    fn a_move_is_written_with_its_goal_both_ids_and_every_field_sent() {
        let goal = GoalId::parse(ONE).unwrap();
        let [from, to] = [TWO, THREE].map(|id| ContributionId::parse(id).unwrap());
        let ids = MoveIds::new(from, to).unwrap();
        let start = format!(
            "record:12=contribution\ngoal:36={ONE}\nfrom_id:36={TWO}\nto_id:36={THREE}\n\
             amount:4=5.00\n"
        );
        let out = MoveDetails {
            places: MovePlaces::new(account(), investment()).unwrap(),
            amount: amount("5"),
            from_amount: None,
            to_amount: None,
            occurred_at: datetime!(1970-01-01 00:00:01 UTC),
        };
        assert_eq!(
            of_move(goal, ids, &out).as_str(),
            format!(
                "{start}from_account:36={TWO}\nto_investment:36={THREE}\noccurred_at:7=1000000\n"
            )
        );
        let back = MoveDetails {
            places: MovePlaces::new(investment(), account()).unwrap(),
            from_amount: Some(amount("1")),
            to_amount: Some(amount("2")),
            ..out
        };
        assert_eq!(
            of_move(goal, ids, &back).as_str(),
            format!(
                "{start}from_investment:36={THREE}\nto_account:36={TWO}\nfrom_amount:4=1.00\n\
                 to_amount:4=2.00\noccurred_at:7=1000000\n"
            )
        );
    }
}
