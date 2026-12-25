//! The total of a receipt: the amount of the row that says what is to be paid.

use std::collections::HashSet;

use rust_decimal::Decimal;

use super::currency;
use super::money::{Part, SUBTOTAL_AND_TOTAL, is_letter, parts_of};
use super::rows::Row;
use super::token::Token;
use crate::domain::amount::Amount;

/// Labels of a total, without their spaces.
const TOTALS: [&str; 21] = [
    "TOTAL",
    SUBTOTAL_AND_TOTAL,
    "TOTALCOMPRA",
    "TOTALCOMPRAS",
    "TOTALCUENTA",
    "TOTALDOCUMENTO",
    "TOTALFACTURA",
    "TOTALGENERAL",
    "TOTALNETO",
    "TOTALOPERACION",
    "TOTALPEDIDO",
    "TOTALRECIBO",
    "TOTALTIQUETE",
    "TOTALVENTA",
    "TOTALAMOUNT",
    "MONTOTOTAL",
    "IMPORTETOTAL",
    "VALORTOTAL",
    "VLRTOTAL",
    "VRTOTAL",
    "VENTATOTAL",
];

/// Labels that say outright that the amount is the one to pay, which a plain total may not be: a
/// discount or a tip can follow it.
const TO_PAY: [&str; 14] = [
    "APAGAR",
    "NETOAPAGAR",
    "NETOPAGAR",
    "TOTALAPAGAR",
    "TOTALPAGAR",
    "TOTALNETOAPAGAR",
    "TOTALFACTURAAPAGAR",
    "VALORAPAGAR",
    "VALORNETOAPAGAR",
    "VALORTOTALAPAGAR",
    "GRANTOTAL",
    "GRANDTOTAL",
    "TOTALDUE",
    "AMOUNTDUE",
];

/// What may end a label of a total and change nothing of it.
const TAX_INCLUDED: [&str; 6] = [
    "IVAINCLUIDO",
    "INCLUIDOIVA",
    "INCLUYEIVA",
    "CONIVA",
    "IMPUESTOSINCLUIDOS",
    "CONIMPUESTOS",
];

/// What ends the label of a total that holds the tip.
const TIP_INCLUDED: [&str; 7] = [
    "CONPROPINA",
    "MASPROPINA",
    "INCLUYEPROPINA",
    "INCLUIDAPROPINA",
    "PROPINAINCLUIDA",
    "CONSERVICIO",
    "SERVICIOINCLUIDO",
];

/// What ends the label of a total with a tip the shop only proposes.
const SUGGESTED: [&str; 4] = ["SUGERIDA", "VOLUNTARIA", "SUGERIDO", "VOLUNTARIO"];

const TIPS: [&str; 2] = ["PROPINA", "TIP"];

/// Words of a row that says how the receipt was paid.
const PAID_WITH: [&str; 7] = [
    "TARJETA",
    "VISA",
    "MASTERCARD",
    "DEBITO",
    "CREDITO",
    "EFECTIVO",
    "PAGO",
];

/// Words that say nothing in a label.
const FILLERS: [&str; 9] = ["DE", "DEL", "LA", "EL", "SU", "ES", "M", "CTE", "MCTE"];

/// Words that may follow the amount of a total. Any other makes the figure a count or a measure, as in
/// `TOTAL 3 PRENDAS`, unless it names a currency or a way to pay.
const AFTER_AMOUNT: [&str; 14] = [
    "M",
    "CTE",
    "MCTE",
    "IVA",
    "INC",
    "INCLUYE",
    "INCLUIDO",
    "IMPUESTOS",
    "SUBTOTAL",
    "TOTAL",
    "PROPINA",
    "CAMBIO",
    "VUELTO",
    "VUELTAS",
];

/// How firmly a label says that its amount is what was paid, from the least.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Label {
    /// Its tip is a proposal: nothing says whether it was paid.
    Suggested,
    Total,
    ToPay,
    WithTip,
}

/// The words before the figures of a row, and those figures.
#[derive(Default)]
struct Segment<'a> {
    words: Vec<&'a str>,
    figures: Vec<Option<Decimal>>,
    /// Its words that name a currency, before its figures or after.
    currencies: Vec<&'a str>,
}

/// What a label says.
struct Said<'a> {
    label: Label,
    /// `None` when it cannot be read or may be another's.
    amount: Option<Decimal>,
    currencies: Vec<&'a str>,
}

/// What was paid, with the words beside it that name a currency.
pub(super) struct Total<'a> {
    pub amount: Amount,
    pub currencies: Vec<&'a str>,
}

/// The one amount the firmest label says, or the starred one when there is no label. None when two
/// amounts are said as firmly, or when a tip leaves it in doubt.
pub(super) fn total_of(rows: &[Row]) -> Option<Total<'_>> {
    let said = totals_said(rows);
    let Some(firmest) = said.iter().map(|said| said.label).max() else {
        return starred(rows);
    };
    let (same, others): (Vec<_>, Vec<_>) = said
        .into_iter()
        .partition(|said| said.label == firmest || said.label == Label::Suggested);
    let total = agreed(same.iter().map(|said| said.amount))?;

    let differs = others.iter().any(|said| said.amount != Some(total));
    let is_exceeded = others.iter().any(|said| said.amount > Some(total));
    let has_tip = rows.iter().any(|row| row.has_any(&TIPS));
    let is_unsure_of_tip =
        has_tip && firmest != Label::WithTip && (is_exceeded || is_paid_with_tip(rows, total));
    if is_unsure_of_tip || (differs && proposes_a_tip(rows)) {
        return None;
    }
    Some(Total {
        amount: Amount::new(total).ok()?,
        currencies: same.into_iter().flat_map(|said| said.currencies).collect(),
    })
}

/// Whether a row says that its tip is only proposed: nothing tells whether it was paid.
fn proposes_a_tip(rows: &[Row]) -> bool {
    rows.iter()
        .any(|row| row.has_any(&TIPS) && row.has_any(&SUGGESTED))
}

/// Whether a row of how it was paid says `total` and a tip together.
fn is_paid_with_tip(rows: &[Row], total: Decimal) -> bool {
    let tips: HashSet<Decimal> = figures_of(rows, &TIPS).collect();
    figures_of(rows, &PAID_WITH)
        .filter_map(|paid| paid.checked_sub(total))
        .any(|tip| !tip.is_zero() && tips.contains(&tip))
}

/// The amounts of the rows that hold any of `words`.
fn figures_of(rows: &[Row], words: &[&str]) -> impl Iterator<Item = Decimal> {
    let rows = rows.iter().filter(|row| row.has_any(words));
    rows.flat_map(|row| parts_of(&row.tokens))
        .filter_map(|part| match part {
            Part::Figure(figure) => figure,
            Part::Word(_) => None,
        })
}

/// The one amount printed alone between stars, `**** $ 45.900 ****`, as some shops print the total
/// with no label. Stars alone say too little: a row of how it was paid has to say the same amount.
fn starred(rows: &[Row]) -> Option<Total<'_>> {
    let is_starred = |row: &&Row| {
        let symbols: Vec<char> = row.tokens.iter().filter_map(Token::symbol).collect();
        let is_silent = row.words().all(|word| currency::named(word).is_some());
        is_silent && symbols.starts_with(&['*', '*']) && symbols.contains(&'$') && !row.is_doubtful
    };
    let starred = || rows.iter().filter(is_starred);
    let total = agreed(starred().map(amount_alone))?;
    let is_paid = figures_of(rows, &PAID_WITH).any(|paid| paid == total);
    if !is_paid {
        return None;
    }
    Some(Total {
        amount: Amount::new(total).ok()?,
        currencies: starred().flat_map(Row::words).collect(),
    })
}

/// What every label of a total says.
fn totals_said(rows: &[Row]) -> Vec<Said<'_>> {
    let mut all = Vec::new();
    for (at, row) in rows.iter().enumerate() {
        let parts = parts_of(&row.tokens);
        let has_figures = parts.iter().any(|part| matches!(part, Part::Figure(_)));
        for segment in segments_of(&parts) {
            let Some((label, is_spoiled)) = label_at(&segment.words) else {
                continue;
            };
            let mut currencies = segment.currencies;
            let amount = if row.is_doubtful || is_spoiled {
                None
            } else if has_figures {
                agreed(segment.figures.into_iter())
            } else {
                amount_below(rows, at).map(|(amount, below)| {
                    currencies.extend(below.words());
                    amount
                })
            };
            // A plain total may count the articles; the one to pay is an amount, read or not.
            if amount.is_some() || row.is_doubtful || label >= Label::ToPay {
                all.push(Said {
                    label,
                    amount,
                    currencies,
                });
            }
        }
    }
    all
}

/// The label that `words` are, and whether a letter alone comes after it: `S 45.900` may be
/// `$ 45.900`, or `545.900`.
fn label_at(words: &[&str]) -> Option<(Label, bool)> {
    if let Some(label) = label_of(words) {
        return Some((label, false));
    }
    let (last, words) = words.split_last()?;
    let label = label_of(words).filter(|_| is_letter(last))?;
    Some((label, true))
}

fn segments_of<'a>(parts: &[Part<'a>]) -> Vec<Segment<'a>> {
    let mut segments = Vec::new();
    let mut current = Segment::default();
    for part in parts {
        match *part {
            Part::Figure(figure) => current.figures.push(figure),
            Part::Word(word) => {
                let is_currency = currency::named(word).is_some();
                if !current.figures.is_empty() && !is_currency {
                    if !AFTER_AMOUNT.contains(&word) && !PAID_WITH.contains(&word) {
                        current.figures.push(None);
                    }
                    segments.push(std::mem::take(&mut current));
                }
                if is_currency {
                    current.currencies.push(word);
                }
                current.words.push(word);
            }
        }
    }
    segments.push(current);
    segments
}

/// The one amount all of `figures` are.
fn agreed(mut figures: impl Iterator<Item = Option<Decimal>>) -> Option<Decimal> {
    let first = figures.next()??;
    figures.all(|figure| figure == Some(first)).then_some(first)
}

/// The amount of the row under the label at `at`, when it says nothing else, and that row. None when the row over the
/// label is an amount alone too: it may be the label's, and the one below the next label's.
fn amount_below(rows: &[Row], at: usize) -> Option<(Decimal, &Row)> {
    let above = at.checked_sub(1).and_then(|above| rows.get(above));
    if above.and_then(amount_alone).is_some() {
        return None;
    }
    let below = rows.get(at + 1).filter(|below| !below.is_doubtful)?;
    // Clearly nearer to the row after it, by a fifth, since rows are not evenly apart to the pixel.
    let from_label = below.middle - rows.get(at)?.middle;
    let is_nearer = |next: &Row| 5 * (next.middle - below.middle) < 4 * from_label;
    if rows.get(at + 2).is_some_and(is_nearer) {
        return None;
    }
    Some((amount_alone(below)?, below))
}

/// The amount of a row that says nothing else.
fn amount_alone(row: &Row) -> Option<Decimal> {
    let parts = parts_of(&row.tokens);
    let is_silent = parts.iter().all(|part| match part {
        Part::Word(word) => currency::named(word).is_some(),
        Part::Figure(_) => true,
    });
    if !is_silent {
        return None;
    }
    agreed(parts.into_iter().filter_map(|part| match part {
        Part::Figure(figure) => Some(figure),
        Part::Word(_) => None,
    }))
}

/// What the words before an amount say of it, their spaces aside: `T O T A L` is a label too. All of
/// them have to be the label, so that neither `SUBTOTAL` nor `TOTAL IVA` nor `TOTAL ARTICULOS` is.
fn label_of(words: &[&str]) -> Option<Label> {
    let said: String = words
        .iter()
        .filter(|word| !FILLERS.contains(word) && currency::named(word).is_none())
        .copied()
        .collect();
    let said = without_end(&said, &TAX_INCLUDED).unwrap_or(&said);
    let proposed = without_end(said, &SUGGESTED);
    if let Some(total) = without_end(proposed.unwrap_or(said), &TIP_INCLUDED) {
        let is_total = plain_label(total).is_some();
        let label = if proposed.is_some() {
            Label::Suggested
        } else {
            Label::WithTip
        };
        return is_total.then_some(label);
    }
    plain_label(said)
}

fn plain_label(said: &str) -> Option<Label> {
    if TO_PAY.contains(&said) {
        return Some(Label::ToPay);
    }
    TOTALS.contains(&said).then_some(Label::Total)
}

fn without_end<'a>(text: &'a str, ends: &[&str]) -> Option<&'a str> {
    ends.iter().find_map(|end| text.strip_suffix(end))
}

/// Whether the row holds the label of a total, whatever its amount.
pub(super) fn is_total(row: &Row) -> bool {
    let parts = parts_of(&row.tokens);
    segments_of(&parts)
        .iter()
        .any(|segment| label_at(&segment.words).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(rows: &[&str]) -> Option<String> {
        let rows: Vec<Row> = rows
            .iter()
            .map(|text| Row::new((*text).to_owned()))
            .collect();
        total_of(&rows).map(|total| total.amount.amount().to_string())
    }

    #[track_caller]
    fn assert_total(rows: &[&str], total: &str) {
        assert_eq!(read(rows).as_deref(), Some(total), "{rows:?}");
    }

    #[test]
    fn each_label_of_what_is_to_be_paid_says_the_total() {
        for label in [
            "TOTAL",
            "Total:",
            "T O T A L",
            "TOTAL A PAGAR",
            "TOTALAPAGAR",
            "Total a pagar $",
            "VALOR TOTAL",
            "NETO A PAGAR",
            "TOTAL COMPRA",
            "TOTAL DE LA COMPRA",
            "GRAN TOTAL",
            "TOTAL IVA INCLUIDO",
            "TOTAL COP",
            "TOTAL FACTURA M/CTE",
        ] {
            assert_total(&[&format!("{label} 45.900")], "45900.00");
        }
    }

    #[test]
    fn no_other_row_says_it() {
        for label in [
            "SUBTOTAL",
            "SUB TOTAL",
            "Sub-total",
            "TOTAL IVA",
            "TOTAL INC",
            "TOTAL IMPUESTOS",
            "TOTAL DESCUENTOS",
            "TOTAL ARTICULOS",
            "TOTAL ITEMS",
            "TOTAL PROPINA",
            "EFECTIVO",
            "RECIBIDO",
            "TOTAL RECIBIDO",
            "TARJETA",
            "TOTAL TARJETA",
            "CAMBIO",
            "VUELTO",
            "PROPINA",
            "AHORRO TOTAL",
            "",
        ] {
            assert_eq!(read(&[&format!("{label} 45.900")]), None, "{label}");
        }
        for count in [
            "12 ARTICULOS",
            "3 UNID",
            "3 PRENDAS",
            "3 ART",
            "3 PZA",
            "8 GL",
            "8 LT",
            "8 LTS",
            "3 COSAS",
        ] {
            assert_eq!(read(&[&format!("TOTAL {count}")]), None, "{count}");
        }
        assert_eq!(read(&["TOTAL 8.500 GAL"]), None);
        assert_eq!(read(&[]), None);
    }

    #[test]
    fn it_is_told_from_the_subtotal_the_tax_the_cash_and_the_change() {
        let rows = [
            "SUBTOTAL 42.000",
            "IVA 19% 7.980",
            "TOTAL 49.980",
            "EFECTIVO 50.000",
            "CAMBIO 20",
        ];
        assert_total(&rows, "49980.00");
        assert_total(&["TOTAL 49.980 EFECTIVO 50.000"], "49980.00");
    }

    #[test]
    fn a_label_alone_takes_the_amount_right_below() {
        assert_total(&["TOTAL", "$ 45.900 COP"], "45900.00");
        assert_eq!(read(&["TOTAL", "EFECTIVO 50.000"]), None);
        assert_eq!(read(&["TOTAL", "GRACIAS", "45.900"]), None);
        assert_eq!(read(&["TOTAL", "45.900 12.000"]), None);
        // The row has figures, though it says no amount.
        assert_eq!(read(&["TOTAL 45.9O0", "12.000"]), None);
        assert_eq!(read(&["TOTAL"]), None);
    }

    #[test]
    fn an_amount_alone_between_stars_is_the_total_when_the_payment_says_it_too() {
        let starred = "**** $84.700 ****";
        assert_total(&[starred, "TARJETA 84.700"], "84700.00");
        assert_total(&[starred, starred, "EFECTIVO $ 84.700"], "84700.00");
        assert_eq!(read(&[starred]), None);
        assert_eq!(read(&[starred, "EFECTIVO 200.000"]), None);
        assert_eq!(read(&[starred, "BILLETERA 84.700"]), None);
        assert_eq!(read(&["$84.700", "TARJETA 84.700"]), None);
        assert_eq!(read(&["**** 8470", "TARJETA 8470"]), None);
        assert_eq!(read(&["** AHORRO $5.000 **", "TARJETA 5.000"]), None);
        assert_eq!(read(&[starred, "** $5.000 **", "TARJETA 84.700"]), None);
        // A label says more than stars.
        assert_total(&[starred, "TARJETA 84.700", "TOTAL 90.000"], "90000.00");
    }

    #[test]
    fn a_doubtful_starred_row_says_nothing() {
        let mut rows = ["** $5.000 **", "TARJETA 5.000"].map(|row| Row::new(row.to_owned()));
        assert!(total_of(&rows).is_some());
        rows[0].is_doubtful = true;
        assert!(total_of(&rows).is_none());
    }

    #[test]
    fn a_firmer_label_whose_amount_is_not_read_leaves_no_total() {
        assert_eq!(read(&["TOTAL 50.000", "TOTAL A PAGAR 55.000ęł"]), None);
        assert_eq!(read(&["TOTAL 50.000", "TOTAL A PAGAR", "EFECTIVO"]), None);
        // A plain label may count the articles.
        assert_total(
            &["TOTAL ARTICULOS 5", "TOTAL 50.000", "TOTAL 5 UND"],
            "50000.00",
        );
    }

    #[test]
    fn a_label_whose_row_may_hold_another_amount_leaves_no_total() {
        let mut rows = ["TOTAL 50.000", "TOTAL 50.000"].map(|row| Row::new(row.to_owned()));
        assert!(total_of(&rows).is_some());
        rows[0].is_doubtful = true;
        assert!(total_of(&rows).is_none());
    }

    #[test]
    fn a_label_between_two_amounts_alone_says_neither() {
        // On curled paper the amounts may climb over their labels, and the cash is the one below.
        let climbed = [
            "42.000", "SUBTOTAL", "49.980", "TOTAL", "50.000", "EFECTIVO",
        ];
        assert_eq!(read(&climbed), None);
    }

    #[test]
    fn two_amounts_said_as_firmly_are_no_total_and_the_firmer_wins() {
        assert_eq!(read(&["TOTAL 45.900", "TOTAL 54.900"]), None);
        assert_eq!(read(&["TOTAL 45.900 54.900"]), None);
        assert_total(&["TOTAL 45.900", "TOTAL 45,900.00"], "45900.00");
        assert_total(&["TOTAL 50.000", "TOTAL A PAGAR 45.900"], "45900.00");
    }

    #[test]
    fn a_total_that_holds_the_tip_is_what_was_paid() {
        let bill = ["TOTAL 50.000", "PROPINA 5.000"];
        assert_total(&bill, "50000.00");
        for label in ["TOTAL CON PROPINA", "TOTAL + PROPINA", "TOTAL A PAGAR"] {
            let paid = format!("{label} 55.000");
            assert_total(&[bill[0], bill[1], &paid], "55000.00");
        }
        let same = ["TOTAL A PAGAR 50.000", "PROPINA 5.000", "TOTAL 50.000"];
        assert_total(&same, "50000.00");
        // A plain total that a tip may have raised past the one to pay.
        assert_eq!(
            read(&["TOTAL A PAGAR 50.000", "PROPINA 5.000", "TOTAL 55.000"]),
            None
        );
    }

    #[test]
    fn a_total_with_a_tip_the_shop_proposes_leaves_it_in_doubt() {
        let proposed = "TOTAL CON PROPINA SUGERIDA 55.000";
        assert_eq!(read(&["TOTAL 50.000", proposed]), None);
        assert_total(&[proposed], "55000.00");
    }

    #[test]
    fn an_amount_out_of_range_is_no_total() {
        assert_eq!(read(&["TOTAL 0"]), None);
        assert_eq!(read(&["TOTAL 9999999999999999999"]), None);
    }

    #[test]
    fn what_follows_a_total_on_its_row_and_makes_no_count_of_it() {
        for rest in [
            "COP",
            "M/CTE",
            "TARJETA",
            "EFECTIVO 50.000",
            "IVA INCLUIDO",
            "CAMBIO 20",
        ] {
            assert_total(&[&format!("TOTAL 49.980 {rest}")], "49980.00");
        }
    }

    #[test]
    fn a_tip_proposed_on_its_own_row_leaves_totals_that_differ_in_doubt() {
        for label in ["TOTAL CON PROPINA", "TOTAL A PAGAR", "TOTAL"] {
            let raised = format!("{label} 55.000");
            for tip in ["PROPINA SUGERIDA 10% 5.000", "PROPINA VOLUNTARIA 5.000"] {
                assert_eq!(read(&["TOTAL 50.000", tip, &raised]), None, "{label} {tip}");
                assert_total(&[tip, &raised], "55000.00");
            }
        }
    }

    #[test]
    fn a_payment_of_the_total_and_the_tip_leaves_the_total_in_doubt() {
        let bill = ["TOTAL 50.000", "PROPINA 5.000"];
        assert_eq!(read(&[bill[0], bill[1], "TARJETA 55.000"]), None);
        assert_total(&[bill[0], bill[1], "TARJETA 50.000"], "50000.00");
        assert_total(&[bill[0], bill[1], "EFECTIVO 60.000"], "50000.00");
        assert_total(&[bill[0], "PROPINA 0", "TARJETA 50.000"], "50000.00");
        let with_tip = "TOTAL CON PROPINA 55.000";
        assert_total(&[bill[0], bill[1], with_tip, "TARJETA 55.000"], "55000.00");
    }

    #[test]
    fn a_letter_glued_to_the_amount_does_not_hide_a_firm_label() {
        for spoiled in ["S45.900", "M45.900", "S 45.900", "$S45.900", "B 45.900"] {
            let to_pay = format!("TOTAL A PAGAR {spoiled}");
            assert_eq!(read(&["TOTAL 50.000", &to_pay]), None, "{spoiled}");
            assert_eq!(read(&[&to_pay]), None, "{spoiled}");
        }
        assert_total(&["TOTAL45.900"], "45900.00");
        assert_total(&["TOTAL COP$45.900"], "45900.00");
        assert_total(&["T O T A L 45.900"], "45900.00");
    }

    #[test]
    fn one_label_that_names_the_subtotal_and_the_total_is_a_plain_total() {
        for label in [
            "SUBTOTAL/TOTAL",
            "**SUBTOTAL/TOTAL --->",
            "SUBTOTAL/TOTAL >>>>",
            "Subtotal / Total ->",
            "SUBTOTAL/TOTAL ----",
            "SUBTOTAL/TOTAL \u{2192} $",
        ] {
            let said = format!("{label}  45.900");
            assert_total(&[&said], "45900.00");
            assert_total(&[&said, "TOTAL 45.901 38.572 7.329"], "45900.00");
            assert_total(&[&said, "TOTAL A PAGAR 44.000"], "44000.00");
            assert_eq!(read(&[&said, "TOTAL 44.000"]), None, "{label}");
        }
        for other in [
            "SUBTOTAL 45.900",
            "SUBTOTAL TOTAL 45.900",
            "SUBTOTAL/IVA 45.900",
            "SUBTOTAL/TOTAL IVA 45.900",
            "SUBTOTAL/TOTAL - 45.900",
            "SUBTOTAL/TOTAL -$ 45.900",
        ] {
            assert_eq!(read(&[other]), None, "{other}");
        }
    }

    #[test]
    fn a_minus_apart_from_the_amount_spoils_it() {
        for amount in [
            "- 45.900",
            "-$45.900",
            "- $ 45.900",
            "$ - 45.900",
            "\u{2212} 45.900",
        ] {
            assert_eq!(read(&[&format!("TOTAL {amount}")]), None, "{amount}");
        }
    }
}
