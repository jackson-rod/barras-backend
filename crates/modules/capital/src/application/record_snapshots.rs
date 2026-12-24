//! `RecordSnapshots`: everyone's capital at the end of a day (BAR-22 spec §3.9).

use std::sync::Arc;

use time::{Date, Duration};

use crate::domain::errors::CapitalError;
use crate::ports::{DayCloses, SnapshotStore};

/// What a run recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordedSnapshots {
    /// The day whose capital it recorded.
    pub day: Date,
    /// The rows it wrote, one per class and currency of a person.
    pub rows: u64,
    /// The people it left out, for a sum past what an amount holds (BAR-25 plan R1).
    pub left_out: u64,
}

/// Records the capital that everyone holds now as that of the day before: it runs just after that
/// day ended. It walks the people batch by batch until none is left, so a failure keeps the
/// batches before it, and a run after it adds only who has no row yet (BAR-25 plan S3, S5).
///
/// What the instruments closed that day at is read once, before the first batch, so that everyone's
/// day is worth the same prices. When it cannot be read nothing is written, and the run is retried:
/// a day is written once, and one at stale values would stay (ADR-0049).
pub struct RecordSnapshots {
    pub closes: Arc<dyn DayCloses>,
    pub snapshots: Arc<dyn SnapshotStore>,
}

impl RecordSnapshots {
    /// `today` is the day of the run, in Bogotá.
    pub async fn execute(&self, today: Date) -> Result<RecordedSnapshots, CapitalError> {
        let mut recorded = RecordedSnapshots {
            day: today.saturating_sub(Duration::DAY),
            rows: 0,
            left_out: 0,
        };
        let closes = self.closes.closes_of(recorded.day).await?;
        let mut after = None;
        loop {
            let batch = self.snapshots.record(recorded.day, &closes, after).await?;
            if batch.last.is_none() {
                return Ok(recorded);
            }
            recorded.rows += batch.rows;
            recorded.left_out += batch.left_out;
            after = batch.last;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use async_trait::async_trait;
    use barras_kernel::{Currency, UserId};
    use rust_decimal::Decimal;
    use time::macros::date;

    use super::*;

    use crate::application::tests::{
        ago, assert_unavailable, balance, bank, buy, cash, cdt, coins, crypto, invest, money, open,
        record,
    };
    use crate::application::{ArchiveAccountInput, ArchiveInvestmentInput, CreateAccountInput};
    use crate::domain::asset_class::AssetClass;
    use crate::domain::balance::{Balance, EnteredBalance};
    use crate::domain::movement_kind::MovementKind;
    use crate::domain::valuation::InstrumentClose;
    use crate::ports::SnapshotBatch;
    use crate::testing::{FakeSnapshotStore, Fakes};

    const TODAY: Date = date!(2026 - 12 - 19);
    const YESTERDAY: Date = date!(2026 - 12 - 18);

    /// The class, currency and amount, in cents, of each row the person has, whatever its day.
    fn rows_of(fakes: &Fakes, user: UserId) -> Vec<(AssetClass, Currency, Decimal)> {
        fakes
            .snapshots
            .rows()
            .iter()
            .filter(|row| row.user == user)
            .map(|row| (row.class, row.currency, row.amount))
            .collect()
    }

    fn pesos(cents: i64) -> (AssetClass, Currency, Decimal) {
        (AssetClass::Bank, Currency::COP, Decimal::new(cents, 2))
    }

    /// A bank account holding the most a balance can: two of them fit no amount.
    fn fortune(user: UserId) -> CreateAccountInput {
        CreateAccountInput {
            balance: EnteredBalance::new("999999999999999999.99".parse().unwrap()).unwrap(),
            ..bank(user, 0)
        }
    }

    /// So many people, each with a peso in the bank.
    async fn people(fakes: &Fakes, count: usize) -> Vec<UserId> {
        let people: Vec<UserId> = (0..count).map(|_| UserId::generate()).collect();
        for user in &people {
            open(fakes, bank(*user, 100)).await;
        }
        people
    }

    /// The fake, with the person each batch started after, and down from its `fails_at`th call.
    struct Watched {
        store: Arc<FakeSnapshotStore>,
        asked: Mutex<Vec<Option<UserId>>>,
        fails_at: usize,
    }

    impl Watched {
        fn new(fakes: &Fakes, fails_at: usize) -> Arc<Self> {
            Arc::new(Self {
                store: fakes.snapshots.clone(),
                asked: Mutex::default(),
                fails_at,
            })
        }

        fn asked(&self) -> Vec<Option<UserId>> {
            self.asked.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl SnapshotStore for Watched {
        async fn record(
            &self,
            day: Date,
            closes: &[InstrumentClose],
            after: Option<UserId>,
        ) -> Result<SnapshotBatch, CapitalError> {
            let calls = {
                let mut asked = self.asked.lock().unwrap();
                asked.push(after);
                asked.len()
            };
            self.store.outage.set(calls >= self.fails_at);
            self.store.record(day, closes, after).await
        }
    }

    #[tokio::test]
    async fn the_day_recorded_is_the_one_before_the_run_s() {
        for (today, day) in [
            (TODAY, YESTERDAY),
            (date!(2026 - 03 - 01), date!(2026 - 02 - 28)),
            (date!(2028 - 03 - 01), date!(2028 - 02 - 29)),
            (date!(2027 - 01 - 01), date!(2026 - 12 - 31)),
        ] {
            let fakes = Fakes::default();
            people(&fakes, 1).await;

            let recorded = fakes.record_snapshots().execute(today).await.unwrap();

            assert_eq!(recorded.day, day);
            assert_eq!(fakes.snapshots.rows()[0].day, day);
        }
    }

    #[tokio::test]
    async fn a_person_has_a_row_per_class_and_currency_with_accounts_in_bank() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        open(&fakes, bank(user, 1_050)).await;
        open(&fakes, bank(user, 2_000)).await;
        open(&fakes, cash(user, 300)).await;
        let saved = invest(&fakes, cdt(user)).await.id;
        record(
            &fakes,
            user,
            saved,
            money(MovementKind::Deposit, "5.25", ago(1)),
        )
        .await;
        let coins = invest(&fakes, crypto(user)).await.id;
        record(&fakes, user, coins, buy("2", "10.50", ago(1))).await;

        let recorded = fakes.record_snapshots().execute(TODAY).await.unwrap();

        assert_eq!((recorded.rows, recorded.left_out), (3, 0));
        let usd = Currency::USD;
        assert_eq!(
            rows_of(&fakes, user),
            [
                pesos(3_575),
                (AssetClass::Bank, usd, Decimal::new(300, 2)),
                (AssetClass::Crypto, usd, Decimal::new(2_100, 2)),
            ]
        );
    }

    #[tokio::test]
    async fn what_is_worth_0_has_a_row_of_0_and_what_is_archived_has_none() {
        let fakes = Fakes::default();
        let [empty, gone] = [UserId::generate(), UserId::generate()];
        open(&fakes, bank(empty, 0)).await;
        let account = open(&fakes, bank(gone, 0)).await.id;
        let archive = ArchiveAccountInput {
            user: gone,
            id: account,
        };
        fakes.archive_account().execute(archive).await.unwrap();
        let investment = invest(&fakes, crypto(gone)).await.id;
        let archive = ArchiveInvestmentInput {
            user: gone,
            id: investment,
        };
        fakes.archive_investment().execute(archive).await.unwrap();

        let recorded = fakes.record_snapshots().execute(TODAY).await.unwrap();

        assert_eq!(recorded.rows, 1);
        assert_eq!(rows_of(&fakes, empty), [pesos(0)]);
        assert_eq!(rows_of(&fakes, gone), []);
    }

    #[tokio::test]
    async fn it_walks_everyone_batch_by_batch_until_one_has_no_one() {
        let fakes = Fakes::default();
        let mut people = people(&fakes, 5).await;
        people.sort();
        let watched = Watched::new(&fakes, usize::MAX);
        let use_case = RecordSnapshots {
            closes: fakes.closes.clone(),
            snapshots: watched.clone(),
        };

        let recorded = use_case.execute(TODAY).await.unwrap();

        assert_eq!((recorded.rows, recorded.left_out), (5, 0));
        for user in &people {
            assert_eq!(rows_of(&fakes, *user), [pesos(100)]);
        }
        let after_each = [None, Some(people[1]), Some(people[3]), Some(people[4])];
        assert_eq!(watched.asked(), after_each);
    }

    #[tokio::test]
    async fn with_no_one_it_asks_once_and_writes_nothing() {
        let fakes = Fakes::default();
        let watched = Watched::new(&fakes, usize::MAX);
        let use_case = RecordSnapshots {
            closes: fakes.closes.clone(),
            snapshots: watched.clone(),
        };

        let recorded = use_case.execute(TODAY).await.unwrap();

        assert_eq!((recorded.rows, recorded.left_out), (0, 0));
        assert_eq!(watched.asked(), [None]);
    }

    #[tokio::test]
    async fn a_second_run_of_a_day_adds_nothing_to_who_has_a_row() {
        let fakes = Fakes::default();
        let user = people(&fakes, 1).await[0];
        fakes.record_snapshots().execute(TODAY).await.unwrap();
        open(&fakes, cash(user, 700)).await;

        let again = fakes.record_snapshots().execute(TODAY).await.unwrap();

        assert_eq!((again.rows, again.left_out), (0, 0));
        assert_eq!(rows_of(&fakes, user), [pesos(100)]);
    }

    #[tokio::test]
    async fn a_person_whose_sum_fits_no_amount_is_left_out_whole_and_the_others_are_written() {
        let fakes = Fakes::default();
        let rich = UserId::generate();
        open(&fakes, fortune(rich)).await;
        open(&fakes, fortune(rich)).await;
        open(&fakes, cash(rich, 100)).await;
        let others = people(&fakes, 3).await;

        let recorded = fakes.record_snapshots().execute(TODAY).await.unwrap();

        assert_eq!((recorded.rows, recorded.left_out), (3, 1));
        assert_eq!(rows_of(&fakes, rich), []);
        for user in others {
            assert_eq!(rows_of(&fakes, user), [pesos(100)]);
        }
    }

    #[tokio::test]
    async fn a_sum_below_zero_is_written_and_one_past_the_lower_bound_leaves_its_person_out() {
        let fakes = Fakes::default();
        let [owing, lost] = [(); 2].map(|()| UserId::generate());
        let overdrawn = open(&fakes, bank(owing, 0)).await.id;
        fakes.accounts.hold(overdrawn, None, balance(-250));
        let lowest = Balance::new("-999999999999999999.99".parse().unwrap()).unwrap();
        for _ in 0..2 {
            let account = open(&fakes, bank(lost, 0)).await.id;
            fakes.accounts.hold(account, None, lowest);
        }

        let recorded = fakes.record_snapshots().execute(TODAY).await.unwrap();

        assert_eq!((recorded.rows, recorded.left_out), (1, 1));
        assert_eq!(rows_of(&fakes, owing), [pesos(-250)]);
        assert_eq!(rows_of(&fakes, lost), []);
    }

    // After a failure at the second batch, the next run's first batch writes nothing and the walk
    // goes on: only a batch with no one ends it.
    #[tokio::test]
    async fn a_batch_that_fails_ends_the_run_and_the_next_run_writes_the_rest() {
        for (fails_at, written) in [(1, 0), (2, 2)] {
            let fakes = Fakes::default();
            let people = people(&fakes, 3).await;
            let snapshots = Watched::new(&fakes, fails_at);

            let use_case = RecordSnapshots {
                closes: fakes.closes.clone(),
                snapshots,
            };
            assert_unavailable(use_case.execute(TODAY).await);

            assert_eq!(fakes.snapshots.rows().len(), written);

            fakes.snapshots.outage.set(false);
            let retried = fakes.record_snapshots().execute(TODAY).await.unwrap();

            assert_eq!(retried.rows, 3 - written as u64);
            for user in people {
                assert_eq!(rows_of(&fakes, user), [pesos(100)]);
            }
        }
    }

    /// The amounts, as text, of the person's rows.
    fn amounts(fakes: &Fakes, user: UserId) -> Vec<String> {
        let rows = rows_of(fakes, user);
        rows.iter().map(|row| row.2.to_string()).collect()
    }

    #[tokio::test]
    async fn a_linked_investment_counts_at_the_day_s_close_and_without_one_at_its_stored_value() {
        let fakes = Fakes::default();
        let [closed, other_day, beyond] = [(); 3].map(|()| fakes.list_coin());
        fakes.closes.close(closed, YESTERDAY, "88250.55");
        fakes.closes.close(other_day, TODAY, "7");
        fakes.closes.close(beyond, YESTERDAY, "500000000000000000");
        let people = [closed, other_day, beyond].map(|coin| (UserId::generate(), coin));
        for (user, coin) in people {
            let held = invest(&fakes, coins(user, coin)).await.id;
            record(&fakes, user, held, buy("2", "10", ago(1))).await;
        }
        // Beside the linked one, one that follows nothing.
        let unlinked = invest(&fakes, crypto(people[0].0)).await.id;
        record(&fakes, people[0].0, unlinked, buy("1", "0.05", ago(1))).await;

        fakes.record_snapshots().execute(TODAY).await.unwrap();

        let written = people.map(|(user, _)| amounts(&fakes, user));
        assert_eq!(written, [["176501.15"], ["20.00"], ["20.00"]]);

        // A day written keeps its prices.
        fakes.closes.close(other_day, YESTERDAY, "9");
        let again = fakes.record_snapshots().execute(TODAY).await.unwrap();
        assert_eq!(again.rows, 0);
        assert_eq!(amounts(&fakes, people[1].0), ["20.00"]);
    }

    #[tokio::test]
    async fn closes_that_cannot_be_read_fail_the_run_before_any_row() {
        let fakes = Fakes::default();
        people(&fakes, 1).await;
        let snapshots = Watched::new(&fakes, usize::MAX);
        fakes.closes.outage.set(true);
        let use_case = RecordSnapshots {
            closes: fakes.closes.clone(),
            snapshots: snapshots.clone(),
        };

        assert_unavailable(use_case.execute(TODAY).await);
        assert_eq!(snapshots.asked(), []);

        fakes.closes.outage.set(false);
        assert_eq!(use_case.execute(TODAY).await.unwrap().rows, 1);
    }
}
