//! `Goal`: something a person saves for (BAR-50 spec §3.2, §3.5).

use barras_kernel::fixed_code::FixedCode;
use barras_kernel::record_key::{Keyed, RecordId, RecordKey};
use barras_kernel::{Currency, define_id};
use time::{Date, Duration, OffsetDateTime};

use crate::domain::amount::Amount;
use crate::domain::errors::GoalsError;
use crate::domain::name::GoalName;

define_id!(
    /// Identifies a goal.
    GoalId
);

impl RecordId for GoalId {
    fn read(text: &str) -> Option<Self> {
        Self::parse(text).ok()
    }
}

/// How a goal stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GoalState {
    /// The person saves for it.
    Active,
    /// It reached its target, or the person said so.
    Achieved,
    /// The person stopped following it, for good.
    Closed,
}

impl FixedCode for GoalState {
    const ALL: &'static [Self] = &[Self::Active, Self::Achieved, Self::Closed];

    fn code(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Achieved => "achieved",
            Self::Closed => "closed",
        }
    }
}

/// When a goal was achieved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Achievement {
    /// The server's time of the step that achieved it, never the date of a contribution.
    pub at: OffsetDateTime,
    /// Whether the person said so, short of the target.
    pub by_hand: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Goal {
    pub id: GoalId,
    pub name: GoalName,
    pub target: Amount,
    /// It never changes.
    pub currency: Currency,
    /// The day the person wants it by, in their time zone.
    pub due_on: Option<Date>,
    pub achieved: Option<Achievement>,
    pub closed_at: Option<OffsetDateTime>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

/// A goal to make, as the person says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewGoal {
    pub name: GoalName,
    pub target: Amount,
    /// One of those the kernel's `currencies::listed` reads.
    pub currency: Currency,
    pub due_on: Option<Date>,
}

/// What an edit makes of a goal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalChange {
    pub name: GoalName,
    pub target: Amount,
    pub due_on: Option<Date>,
}

/// Where a goal stands among those of its person, by when it was made.
pub type GoalKey = RecordKey<GoalId>;

impl Keyed<GoalId> for Goal {
    fn key(&self) -> GoalKey {
        RecordKey::new(self.created_at, self.id)
    }
}

/// Whether a date may be given to a goal on `today`, in the person's time zone.
pub fn may_be_due(due_on: Option<Date>, today: Date) -> Result<(), GoalsError> {
    if due_on.is_none_or(|due_on| due_on > today) {
        Ok(())
    } else {
        Err(GoalsError::GoalDateNotValid)
    }
}

impl NewGoal {
    /// The goal as it is made at `at`, active.
    pub fn open(self, id: GoalId, at: OffsetDateTime) -> Goal {
        Goal {
            id,
            name: self.name,
            target: self.target,
            currency: self.currency,
            due_on: self.due_on,
            achieved: None,
            closed_at: None,
            created_at: at,
            updated_at: at,
        }
    }
}

impl Goal {
    pub fn state(&self) -> GoalState {
        match (self.closed_at, self.achieved) {
            (Some(_), _) => GoalState::Closed,
            (None, Some(_)) => GoalState::Achieved,
            (None, None) => GoalState::Active,
        }
    }

    /// How long it took to achieve, from when it was made. A goal closed since keeps it.
    pub fn took(&self) -> Option<Duration> {
        self.achieved.map(|achieved| achieved.at - self.created_at)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use barras_kernel::fixed_code::assert_catalog;
    use time::macros::{date, datetime};

    use super::*;
    use crate::domain::amount::tests::amount;

    pub(crate) const MADE: OffsetDateTime = datetime!(2026-12-01 12:00 UTC);

    /// A goal in pesos, with no date.
    pub(crate) fn new_goal(target: &str) -> NewGoal {
        NewGoal {
            name: GoalName::parse("Viaje a Cali").unwrap(),
            target: amount(target),
            currency: Currency::COP,
            due_on: None,
        }
    }

    pub(crate) fn goal(target: &str) -> Goal {
        new_goal(target).open(GoalId::generate(), MADE)
    }

    #[test]
    fn the_codes_of_the_states_are_these() {
        assert_catalog::<GoalState>(&["active", "achieved", "closed"], "paused");
    }

    #[test]
    fn a_goal_opens_active_and_closed_outlives_achieved() {
        let mut goal = goal("100");
        assert_eq!((goal.state(), goal.took()), (GoalState::Active, None));
        goal.achieved = Some(Achievement {
            at: MADE + Duration::days(3),
            by_hand: false,
        });
        assert_eq!(goal.state(), GoalState::Achieved);
        goal.closed_at = Some(MADE + Duration::days(9));
        assert_eq!(goal.state(), GoalState::Closed);
        assert_eq!(goal.took(), Some(Duration::days(3)));
    }

    #[test]
    fn a_new_date_is_after_today() {
        let today = date!(2026 - 12 - 25);
        assert!(may_be_due(None, today).is_ok());
        assert!(may_be_due(Some(date!(2026 - 12 - 26)), today).is_ok());
        for day in [today, date!(2026 - 12 - 24)] {
            let refused = may_be_due(Some(day), today);
            assert!(matches!(refused, Err(GoalsError::GoalDateNotValid)));
        }
    }

    #[test]
    fn a_goal_s_place_in_the_list_reads_back_and_debug_hides_what_it_says() {
        let goal = goal("7654321.98");
        let key = GoalKey::of(&goal);
        let cursor = key.encode().unwrap();
        assert_eq!(GoalKey::decode(cursor.as_str()), Ok(key));
        let shown = format!("{goal:?}");
        assert!(!shown.contains("Viaje") && !shown.contains("7654321.98"));
    }
}
