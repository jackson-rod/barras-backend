//! What an investment's movements give it: how much it holds, its last price and its value
//! (BAR-22 spec §3.7; BAR-24 plan S4, S5). The sums and the product are exact, in whole units of
//! a figure's last decimal, since `Decimal`'s own `+` and `*` round past 28 digits and say
//! nothing.

use barras_kernel::round_money;
use rust_decimal::Decimal;

use crate::domain::amount::Value;
use crate::domain::asset_class::AssetClass;
use crate::domain::errors::CapitalError;
use crate::domain::movement::{Movement, MovementFigures};
use crate::domain::movement_key::MovementKey;
use crate::domain::movement_kind::MovementKind;
use crate::domain::quantity::{HeldQuantity, UnitPrice};

/// The last decimal a figure has: the sums count in units of 10^-18.
const PLACES: u32 = 18;

/// 1 in those units.
const ONE: u128 = 10_u128.pow(PLACES);

/// What no quantity and no value reaches: 10^18, since the columns hold 18 digits before the
/// point.
const END: u128 = 10_u128.pow(18);

/// `END` in units of 10^-18.
const HOLDING_END: i128 = 10_i128.pow(18 + PLACES);

/// The figures an investment's movements give it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Figures {
    pub quantity: HeldQuantity,
    /// `None` while no movement carries a price.
    pub last_price: Option<UnitPrice>,
    pub value: Value,
}

/// Replays `movements`, whatever their order, from the earliest to the latest. The first failure
/// in that order is the answer, after that of a kind `class` does not take.
pub fn replay(class: AssetClass, movements: &[Movement]) -> Result<Figures, CapitalError> {
    if movements
        .iter()
        .any(|movement| !movement.kind().takes(class))
    {
        return Err(CapitalError::MovementKindNotAllowed);
    }
    let mut in_order: Vec<&Movement> = movements.iter().collect();
    in_order.sort_by_key(|movement| MovementKey::new(movement.occurred_at(), movement.id()));

    let (mut held, mut last_price) = (0, None);
    for movement in in_order {
        held = held_after(held, change(movement))?;
        last_price = price(movement).or(last_price);
    }
    let quantity = quantity(held)?;
    let value = last_price.map_or(Ok(Value::ZERO), |price| value(quantity, price))?;
    Ok(Figures {
        quantity,
        last_price,
        value,
    })
}

/// What a movement adds to the holding, below 0 when it takes away, in units of 10^-18.
fn change(movement: &Movement) -> i128 {
    let moved = match movement.figures() {
        MovementFigures::Trade { quantity, .. } => units(quantity.decimal()),
        MovementFigures::Cash { amount } => units(amount.amount()),
        MovementFigures::Price { .. } => 0,
    };
    match movement.kind() {
        MovementKind::Buy | MovementKind::Deposit | MovementKind::Interest => moved,
        MovementKind::Sell | MovementKind::Withdrawal => -moved,
        MovementKind::PriceUpdate | MovementKind::Dividend => 0,
    }
}

/// The unit price a movement carries. A bank product is counted in its own money, so each of its
/// movements carries 1; a dividend is money that leaves the investment, and carries none.
fn price(movement: &Movement) -> Option<UnitPrice> {
    match movement.figures() {
        MovementFigures::Trade { unit_price, .. } | MovementFigures::Price { unit_price } => {
            Some(unit_price)
        }
        MovementFigures::Cash { .. } => {
            (movement.kind() != MovementKind::Dividend).then_some(UnitPrice::ONE)
        }
    }
}

/// The holding after one movement, in units of 10^-18.
fn held_after(held: i128, change: i128) -> Result<i128, CapitalError> {
    match held.checked_add(change) {
        Some(..0) => Err(CapitalError::HoldingWouldBeNegative),
        Some(after @ 0..HOLDING_END) => Ok(after),
        Some(HOLDING_END..) | None => Err(CapitalError::HoldingOutOfRange),
    }
}

/// The holding as the quantity that is kept.
fn quantity(held: i128) -> Result<HeldQuantity, CapitalError> {
    // Zeros that say nothing would take the place of digits that do in `Decimal`'s 96 bits.
    let (mut digits, mut scale) = (held, PLACES);
    while scale > 0 && digits % 10 == 0 {
        digits /= 10;
        scale -= 1;
    }
    Decimal::try_from_i128_with_scale(digits, scale)
        .ok()
        .and_then(|number| HeldQuantity::new(number).ok())
        .ok_or(CapitalError::HoldingOutOfRange)
}

/// A number of at most 18 decimals, in units of 10^-18.
fn units(number: Decimal) -> i128 {
    number.mantissa() * 10_i128.pow(PLACES - number.scale())
}

/// What `quantity` is worth at `price`: their exact product, rounded once, to the cent.
pub fn value(quantity: HeldQuantity, price: UnitPrice) -> Result<Value, CapitalError> {
    product(quantity.decimal(), price.decimal())
        .and_then(|digits| Decimal::try_from_i128_with_scale(digits, PRODUCT_PLACES).ok())
        .and_then(|product| Value::new(round_money(product)).ok())
        .ok_or(CapitalError::HoldingOutOfRange)
}

/// The decimals `product` keeps: past the cent's, so that cutting the rest moves no rounding, and
/// few enough that every product under 10^18 fits a `Decimal`.
const PRODUCT_PLACES: u32 = 8;

/// The product of two figures of 0 or more, cut to units of 10^-8; `None` once it is far past
/// 10^18. Its 72 digits fit no integer here, so each figure is split at its point and the four
/// products are added by their place.
fn product(quantity: Decimal, price: Decimal) -> Option<i128> {
    let (whole_quantity, quantity_fraction) = split(quantity);
    let (whole_price, price_fraction) = split(price);

    let whole = whole_quantity
        .checked_mul(whole_price)
        .filter(|whole| *whole < END)?
        .checked_mul(10_u128.pow(PRODUCT_PLACES))?;
    // In units of 10^-18, as each fraction is.
    let cross = sum_of_products(
        [whole_quantity, price_fraction],
        [quantity_fraction, whole_price],
    )?;
    let cross_unit = 10_u128.pow(PLACES - PRODUCT_PLACES);
    // In units of 10^-36. What the cross terms leave joins it before the cut: the two can make a
    // whole unit of 10^-8 that neither makes alone.
    let rest = sum_of_products(
        [cross % cross_unit, ONE],
        [quantity_fraction, price_fraction],
    )?;
    let units = whole
        .checked_add(cross / cross_unit)?
        .checked_add(rest / 10_u128.pow(2 * PLACES - PRODUCT_PLACES))?;
    i128::try_from(units).ok()
}

/// `a·b + c·d`, or `None` past what 128 bits hold.
fn sum_of_products([a, b]: [u128; 2], [c, d]: [u128; 2]) -> Option<u128> {
    a.checked_mul(b)?.checked_add(c.checked_mul(d)?)
}

/// A figure of 0 or more as its whole part and its fraction, the fraction in units of 10^-18.
fn split(number: Decimal) -> (u128, u128) {
    let units = units(number).unsigned_abs();
    (units / ONE, units % ONE)
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use time::{Duration, OffsetDateTime};

    use super::*;
    use crate::domain::amount::Amount;
    use crate::domain::movement::MovementId;
    use crate::domain::quantity::Quantity;

    use AssetClass::{Bank, Crypto, Stocks};
    use MovementKind::{Buy, Deposit, Dividend, Interest, PriceUpdate, Sell, Withdrawal};

    /// The figures as the wire writes them: the quantity, the last price and the value.
    type Written = (String, Option<String>, String);

    fn at(minute: i64) -> OffsetDateTime {
        OffsetDateTime::UNIX_EPOCH + Duration::minutes(minute)
    }

    fn movement(kind: MovementKind, minute: i64, figures: MovementFigures) -> Movement {
        Movement::new(MovementId::generate(), kind, at(minute), figures).unwrap()
    }

    fn trade(kind: MovementKind, minute: i64, quantity: &str, unit_price: &str) -> Movement {
        let figures = MovementFigures::Trade {
            quantity: Quantity::parse(quantity).unwrap(),
            unit_price: UnitPrice::parse(unit_price).unwrap(),
        };
        movement(kind, minute, figures)
    }

    fn price_update(minute: i64, unit_price: &str) -> Movement {
        let unit_price = UnitPrice::parse(unit_price).unwrap();
        movement(PriceUpdate, minute, MovementFigures::Price { unit_price })
    }

    fn cash(kind: MovementKind, minute: i64, amount: &str) -> Movement {
        let amount = Amount::new(Decimal::from_str_exact(amount).unwrap()).unwrap();
        movement(kind, minute, MovementFigures::Cash { amount })
    }

    fn written(figures: Figures) -> Written {
        (
            figures.quantity.decimal().to_string(),
            figures.last_price.map(|price| price.decimal().to_string()),
            figures.value.amount().to_string(),
        )
    }

    #[track_caller]
    fn assert_gives(
        class: AssetClass,
        movements: &[Movement],
        (quantity, last_price, value): (&str, &str, &str),
    ) {
        let figures = replay(class, movements).unwrap();
        let expected = (quantity.into(), Some(last_price.into()), value.into());
        assert_eq!(written(figures), expected);
    }

    #[track_caller]
    fn assert_refused(class: AssetClass, movements: &[Movement], code: &str) {
        assert_eq!(replay(class, movements).unwrap_err().code(), code);
    }

    #[test]
    fn a_buy_adds_its_quantity_and_a_sell_takes_it_away_each_at_its_price() {
        for class in [Crypto, Stocks] {
            let bought = trade(Buy, 1, "1.5", "100");
            assert_gives(class, &[bought], ("1.5", "100", "150.00"));
            let sold = trade(Sell, 2, "0.5", "120.1");
            assert_gives(class, &[bought, sold], ("1", "120.1", "120.10"));
        }
    }

    #[test]
    fn a_price_update_changes_the_price_and_the_value_alone() {
        let movements = [trade(Buy, 1, "2", "100"), price_update(2, "0")];
        assert_gives(Crypto, &movements, ("2", "0", "0.00"));
        let movements = [trade(Buy, 1, "2", "100"), price_update(2, "130.25")];
        assert_gives(Stocks, &movements, ("2", "130.25", "260.50"));
        assert_gives(
            Stocks,
            &[price_update(1, "130.25")],
            ("0", "130.25", "0.00"),
        );
    }

    #[test]
    fn a_dividend_changes_no_figure() {
        let movements = [trade(Buy, 1, "2", "100"), cash(Dividend, 2, "35")];
        assert_gives(Stocks, &movements, ("2", "100", "200.00"));
    }

    #[test]
    fn a_bank_product_is_worth_its_deposits_and_interest_less_its_withdrawals() {
        let deposit = cash(Deposit, 1, "1000000");
        assert_gives(Bank, &[deposit], ("1000000", "1", "1000000.00"));
        let movements = [
            deposit,
            cash(Interest, 2, "1234.56"),
            cash(Withdrawal, 3, "500000.5"),
        ];
        assert_gives(Bank, &movements, ("501234.06", "1", "501234.06"));
    }

    #[test]
    fn a_sale_of_exactly_what_is_held_leaves_0() {
        let movements = [trade(Buy, 1, "0.3", "10"), trade(Sell, 2, "0.3", "12")];
        assert_gives(Crypto, &movements, ("0", "12", "0.00"));
    }

    #[test]
    fn a_sale_or_a_withdrawal_of_more_than_is_held_is_refused() {
        let movements = [
            trade(Buy, 1, "0.3", "10"),
            trade(Sell, 2, "0.300000000000000001", "12"),
        ];
        assert_refused(Crypto, &movements, CapitalError::HOLDING_WOULD_BE_NEGATIVE);
        let movements = [cash(Deposit, 1, "10"), cash(Withdrawal, 2, "10.01")];
        assert_refused(Bank, &movements, CapitalError::HOLDING_WOULD_BE_NEGATIVE);
    }

    #[test]
    fn a_sale_dated_before_the_buy_that_covers_it_is_refused() {
        let movements = [trade(Buy, 2, "1", "10"), trade(Sell, 1, "1", "10")];
        assert_refused(Stocks, &movements, CapitalError::HOLDING_WOULD_BE_NEGATIVE);
    }

    /// The sale recorded last is dated between two buys: it counts from its date on.
    #[test]
    fn a_back_dated_sale_is_judged_at_every_later_date() {
        let (early, later) = (trade(Buy, 1, "3", "10"), trade(Buy, 5, "1", "11"));
        let sold = trade(Sell, 6, "3", "12");
        let fits = trade(Sell, 3, "1", "9");
        assert_gives(Crypto, &[early, later, sold, fits], ("0", "12", "0.00"));
        let too_much = trade(Sell, 3, "1.1", "9");
        assert_refused(
            Crypto,
            &[early, later, sold, too_much],
            CapitalError::HOLDING_WOULD_BE_NEGATIVE,
        );
    }

    #[test]
    fn an_earlier_buy_that_a_sale_needs_cannot_be_deleted() {
        let (bought, again) = (trade(Buy, 1, "1", "10"), trade(Buy, 3, "1", "10"));
        let sold = trade(Sell, 2, "1", "10");
        assert!(replay(Crypto, &[bought, sold, again]).is_ok());
        assert_refused(
            Crypto,
            &[sold, again],
            CapitalError::HOLDING_WOULD_BE_NEGATIVE,
        );
    }

    #[test]
    fn two_movements_at_one_instant_are_taken_in_order_of_their_ids() {
        let [first, second] = [
            "01a28818-3aaf-72c3-88d2-bee735a927e3",
            "01a28818-3aaf-72c3-88d2-bee735a927e4",
        ]
        .map(|id| MovementId::parse(id).unwrap());
        let (bought, sold) = (trade(Buy, 1, "1", "10"), trade(Sell, 1, "1", "12"));
        let under = |movement: Movement, id| {
            Movement::new(
                id,
                movement.kind(),
                movement.occurred_at(),
                movement.figures(),
            )
            .unwrap()
        };
        let movements = [under(sold, second), under(bought, first)];
        assert_gives(Crypto, &movements, ("0", "12", "0.00"));
        let movements = [under(bought, second), under(sold, first)];
        assert_refused(Crypto, &movements, CapitalError::HOLDING_WOULD_BE_NEGATIVE);
    }

    #[test]
    fn the_last_price_is_the_latest_dated_whatever_was_recorded_last() {
        let latest = price_update(9, "20");
        let movements = [trade(Buy, 1, "1", "10"), latest, price_update(5, "15")];
        assert_gives(Crypto, &movements, ("1", "20", "20.00"));
    }

    #[test]
    fn the_last_price_after_a_deletion_is_that_of_the_movement_before_it() {
        let (bought, updated) = (trade(Buy, 1, "1", "10"), price_update(5, "15"));
        let deleted = price_update(9, "20");
        assert_gives(Crypto, &[bought, updated, deleted], ("1", "20", "20.00"));
        assert_gives(Crypto, &[bought, updated], ("1", "15", "15.00"));
    }

    /// What is left of an investment once its only movement is deleted, a bank product's too, and
    /// of one that only ever paid dividends.
    #[test]
    fn with_no_movement_that_carries_a_price_there_is_none_and_the_rest_is_0() {
        let nothing = ("0".to_owned(), None, "0.00".to_owned());
        for class in [Crypto, Stocks, Bank] {
            assert_eq!(written(replay(class, &[]).unwrap()), nothing);
        }
        let dividend = cash(Dividend, 1, "35");
        assert_eq!(written(replay(Stocks, &[dividend]).unwrap()), nothing);
    }

    #[test]
    fn a_kind_the_class_does_not_take_is_refused_before_any_figure() {
        let code = CapitalError::MOVEMENT_KIND_NOT_ALLOWED;
        assert_refused(Crypto, &[cash(Dividend, 1, "1")], code);
        assert_refused(Stocks, &[cash(Deposit, 1, "1")], code);
        assert_refused(Bank, &[trade(Buy, 1, "1", "1")], code);
        // The sale alone would be refused for what it takes away.
        let movements = [trade(Sell, 1, "1", "1"), cash(Interest, 2, "1")];
        assert_refused(Crypto, &movements, code);
    }

    #[test]
    fn a_holding_that_reaches_10_to_the_18_at_any_date_is_out_of_range() {
        let most = trade(Buy, 1, "999999999999999999", "0");
        let fits = trade(Buy, 2, "0.9999999999", "0");
        assert_gives(
            Crypto,
            &[most, fits],
            ("999999999999999999.9999999999", "0", "0.00"),
        );
        let one = trade(Buy, 2, "1", "0");
        assert_refused(Crypto, &[most, one], CapitalError::HOLDING_OUT_OF_RANGE);
        let sold = trade(Sell, 3, "999999999999999999", "0");
        assert_refused(
            Crypto,
            &[most, one, sold],
            CapitalError::HOLDING_OUT_OF_RANGE,
        );
    }

    #[test]
    fn a_final_quantity_of_29_significant_digits_is_out_of_range() {
        let (much, least) = ("10000000000", "0.000000000000000001");
        let bought = [trade(Buy, 1, much, "1"), trade(Buy, 2, least, "1")];
        assert_refused(Crypto, &bought, CapitalError::HOLDING_OUT_OF_RANGE);
        // On the way it may have them: what is kept is the quantity at the end.
        let sold = trade(Sell, 3, much, "1");
        assert_gives(Crypto, &[bought[0], bought[1], sold], (least, "1", "0.00"));
        // And 36 digits, which no `Decimal` holds.
        let movements = [
            trade(Buy, 1, "999999999999999999", "1"),
            trade(Buy, 2, "0.999999999999999999", "1"),
        ];
        assert_refused(Crypto, &movements, CapitalError::HOLDING_OUT_OF_RANGE);
    }

    #[test]
    fn a_value_that_reaches_10_to_the_18_is_out_of_range() {
        let movements = [
            trade(Buy, 1, "1000000000", "1"),
            price_update(2, "999999999"),
        ];
        assert!(replay(Crypto, &movements).is_ok());
        let movements = [movements[0], price_update(2, "1000000000")];
        assert_refused(Crypto, &movements, CapitalError::HOLDING_OUT_OF_RANGE);
    }

    #[test]
    fn of_two_failures_the_first_by_date_is_the_answer() {
        let sold = trade(Sell, 1, "1", "0");
        let most = trade(Buy, 2, "999999999999999999", "0");
        let one = trade(Buy, 3, "1", "0");
        assert_refused(
            Crypto,
            &[most, one, trade(Buy, 4, "1", "0"), sold],
            CapitalError::HOLDING_WOULD_BE_NEGATIVE,
        );
        let sold_later = trade(Sell, 5, "999999999999999999", "0");
        assert_refused(
            Crypto,
            &[sold_later, sold_later, most, one],
            CapitalError::HOLDING_OUT_OF_RANGE,
        );
    }

    /// The value as the wire writes it, `None` when it is out of range.
    fn valued(quantity: &str, price: &str) -> Option<String> {
        let quantity = HeldQuantity::new(Decimal::from_str_exact(quantity).unwrap()).unwrap();
        match value(quantity, UnitPrice::parse(price).unwrap()) {
            Ok(value) => Some(value.amount().to_string()),
            Err(error) => {
                assert_eq!(error.code(), CapitalError::HOLDING_OUT_OF_RANGE);
                None
            }
        }
    }

    /// Products worked out apart from this code, with integers of any size.
    #[test]
    fn a_value_is_the_exact_product_rounded_once() {
        for (quantity, price, expected) in [
            // Ties at the half cent go away from zero, so 0.025 is not 0.02.
            ("0.5", "0.01", "0.01"),
            ("1.5", "0.01", "0.02"),
            ("2.5", "0.01", "0.03"),
            // 0.004999999999999999999999999: rounded at any earlier place it would be 0.01.
            ("0.000000000000000001", "4999999999999999.999999999", "0.00"),
            // 12.193263113702179522374638011112635269 and 10^-36: all 36 decimals.
            ("1.234567890123456789", "9.876543210987654321", "12.19"),
            ("0.000000000000000001", "0.000000000000000001", "0.00"),
            // A factor of 0.
            ("0", "999999999999999999.9999999999", "0.00"),
            ("999999999999999999.9999999999", "0", "0.00"),
        ] {
            let context = format!("{quantity} at {price}");
            assert_eq!(
                valued(quantity, price).as_deref(),
                Some(expected),
                "{context}"
            );
            assert_eq!(
                valued(price, quantity).as_deref(),
                Some(expected),
                "{context}, swapped"
            );
        }
    }

    /// 1.0050000000000000002825: what the cross terms leave and the product of the fractions pass
    /// the half cent only together.
    #[test]
    fn what_the_cross_terms_leave_joins_the_product_of_the_fractions() {
        assert_eq!(
            valued("1.002493765586034913", "1.0025").as_deref(),
            Some("1.01")
        );
        assert_eq!(
            valued("1.002493765586034912", "1.0025").as_deref(),
            Some("1.00")
        );
    }

    #[test]
    fn a_value_under_10_to_the_18_once_rounded_is_kept_and_one_at_it_refused() {
        for (quantity, price, expected) in [
            (
                "999999999999999999.9949999999",
                "1",
                Some("999999999999999999.99"),
            ),
            ("999999999999999999.995", "1", None),
            ("999999999", "1000000001", Some("999999999999999999.00")),
            ("1000000000", "1000000000", None),
            // The whole parts alone stay under it.
            ("1.5", "700000000000000000", None),
            ("999999999.999999999999999999", "1000000000.5", None),
            // Past what 128 bits hold.
            ("999999999999999999", "999999999999999999", None),
        ] {
            assert_eq!(
                valued(quantity, price).as_deref(),
                expected,
                "{quantity} at {price}"
            );
        }
    }

    /// The product by long multiplication over decimal digits, rounded half up at the cent: the
    /// same answer by another road, with no integer wider than a digit's column.
    fn by_hand(quantity: &str, price: &str) -> Option<String> {
        let digits = |text: &str| -> Vec<u32> {
            let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
            let padded = format!("{whole:0>18}{fraction:0<18}");
            padded
                .chars()
                .rev()
                .map(|digit| digit.to_digit(10).unwrap())
                .collect()
        };
        // 36 decimals, the least first, and 37 places before the point, one spare for the carry.
        let mut columns = vec![0_u32; 73];
        for (i, left) in digits(quantity).into_iter().enumerate() {
            for (j, right) in digits(price).into_iter().enumerate() {
                columns[i + j] += left * right;
            }
        }
        // Half a cent more, then the places past the cent are dropped.
        columns[33] += 5;
        for place in 0..72 {
            columns[place + 1] += columns[place] / 10;
            columns[place] %= 10;
        }
        let text: String = columns[34..]
            .iter()
            .rev()
            .map(|&digit| char::from_digit(digit, 10).unwrap())
            .collect();
        let (whole, cents) = text.split_at(text.len() - 2);
        let whole = whole.trim_start_matches('0');
        let whole = if whole.is_empty() { "0" } else { whole };
        (whole.len() <= 18).then(|| format!("{whole}.{cents}"))
    }

    /// Digits that look random and are the same on every run: the minimal standard generator.
    struct Digits(u64);

    impl Digits {
        fn below(&mut self, end: u64) -> u64 {
            self.0 = self.0 * 48_271 % 2_147_483_647;
            self.0 % end
        }

        /// A figure with `whole` digits before its point and up to 18 after it, 28 in all.
        fn figure(&mut self, whole: u64) -> String {
            let decimals = 1 + self.below(18.min(28 - whole));
            let mut text: String = (0..whole + decimals)
                .map(|_| char::from_digit(self.below(10) as u32, 10).unwrap())
                .collect();
            text.insert(whole as usize, '.');
            text
        }
    }

    #[test]
    fn a_value_agrees_with_long_multiplication() {
        assert_eq!(by_hand("2.5", "0.01").as_deref(), Some("0.03"));
        assert_eq!(by_hand("1000000000", "1000000000"), None);

        let mut digits = Digits(20_261_219);
        let (mut kept, mut refused) = (0, 0);
        for _ in 0..20_000 {
            // At most 20 whole digits between them, so that products lie on both sides of 10^18.
            let whole = 1 + digits.below(18);
            let price_whole = 1 + digits.below(18.min(20 - whole));
            let (quantity, price) = (digits.figure(whole), digits.figure(price_whole));
            let expected = by_hand(&quantity, &price);
            assert_eq!(valued(&quantity, &price), expected, "{quantity} at {price}");
            match expected {
                Some(_) => kept += 1,
                None => refused += 1,
            }
        }
        assert!(
            kept > 1_000 && refused > 1_000,
            "{kept} kept, {refused} refused"
        );
    }
}
