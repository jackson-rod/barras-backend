//! Random writes of one goal, after each of which what it says is what its rows add up to.

use std::collections::BTreeMap;

use super::*;

/// Numbers that look random and are the same on every run (SplitMix64), so that a failure comes back
/// under its seed.
struct Numbers(u64);

impl Numbers {
    fn below(&mut self, limit: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((mixed ^ (mixed >> 31)) % limit as u64) as usize
    }

    /// Of a few cents often, so that places empty in one currency before the other.
    fn money(&mut self) -> String {
        let most = [5, 500, 20_000][self.below(3)];
        Decimal::new(1 + self.below(most) as i64, 2).to_string()
    }

    /// What is written for a place, in its currency.
    fn in_place(&mut self, at: At) -> Option<String> {
        (at.1 != Currency::COP).then(|| self.money())
    }
}

/// One random write, refused or not.
fn step(book: &mut Book, places: &[At], numbers: &mut Numbers) -> Result<(), &'static str> {
    let first = numbers.below(places.len());
    let at = places[first];
    let mut money = numbers.money();
    if numbers.below(4) == 0 {
        money = book.there(at).map_or(money, |(all, _)| all);
    }
    let there = numbers.in_place(at);
    match numbers.below(12) {
        0..4 => {
            let add = new(ContributionKind::Add, at, &money, there.as_deref());
            book.contribute(&add).map(|_| ())
        }
        4..7 => {
            let take = new(ContributionKind::TakeBack, at, &money, there.as_deref());
            book.contribute(&take).map(|_| ())
        }
        7 | 8 => {
            let to = places[(first + 1 + numbers.below(places.len() - 1)) % places.len()];
            let to_amount = numbers.in_place(to);
            let sides = [there.as_deref(), to_amount.as_deref()];
            book.relocate(&moving(at, to, &money, sides)).map(|_| ())
        }
        9 | 10 if !book.rows.is_empty() => {
            let id = book.rows[numbers.below(book.rows.len())].id;
            book.delete(id)
        }
        _ => book.edit(&change(&money, None)),
    }
}

/// What the rows add up to, by place: in the goal's currency and in the place's.
fn sums(rows: &[Contribution]) -> BTreeMap<PlaceId, (Decimal, Decimal)> {
    let mut sums = BTreeMap::new();
    for row in rows {
        let (amount, in_place): &mut (Decimal, Decimal) = sums.entry(row.place).or_default();
        match row.kind {
            ContributionKind::Add => {
                *amount += row.amount.amount();
                *in_place += row.in_place().amount();
            }
            ContributionKind::TakeBack => {
                *amount -= row.amount.amount();
                *in_place -= row.in_place().amount();
            }
        }
    }
    sums
}

fn assert_adds_up(book: &Book, seed: u64) {
    let mut sums = sums(&book.rows);
    for (amount, in_place) in sums.values() {
        assert!(
            *amount >= Decimal::ZERO && *in_place >= Decimal::ZERO,
            "seed {seed}: a place below 0"
        );
        assert_eq!(amount.is_zero(), in_place.is_zero(), "seed {seed}");
    }
    let saved: Decimal = sums.values().map(|(amount, _)| amount).sum();
    assert_eq!(book.saved.saved().amount(), saved, "seed {seed}");
    sums.retain(|_, (amount, _)| !amount.is_zero());
    let held = book.saved.held.iter();
    let held = held.map(|held| (held.place, (held.amount.amount(), held.in_place.amount())));
    assert_eq!(held.collect::<BTreeMap<_, _>>(), sums, "seed {seed}");
    if book.state() == GoalState::Active {
        assert!(saved < book.saved.goal.target.amount(), "seed {seed}");
    }
}

#[test]
fn what_is_saved_is_what_the_places_hold_and_none_is_below_0_whatever_is_written() {
    let mut refusals = BTreeMap::new();
    for seed in 0..200 {
        let mut numbers = Numbers(seed);
        let places = [
            account(Currency::COP),
            account(Currency::USD),
            investment(Currency::USD),
            investment(Currency::COP),
        ];
        let mut book = Book::of("500");
        for _ in 0..60 {
            let before = book.clone();
            if let Err(code) = step(&mut book, &places, &mut numbers) {
                *refusals.entry(code).or_insert(0) += 1;
                assert_eq!((&book.saved, &book.rows), (&before.saved, &before.rows));
            }
            assert_adds_up(&book, seed);
        }
    }
    // The run meets both, or it would prove little.
    for code in ["GOAL_MONEY_NOT_THERE", "GOAL_ACHIEVED"] {
        assert!(refusals.get(code).is_some_and(|met| *met > 100), "{code}");
    }
}
