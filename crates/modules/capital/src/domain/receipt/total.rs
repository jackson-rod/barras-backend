//! The total of a receipt: the amount of the row that says what is to be paid.

use rust_decimal::Decimal;

use super::currency;
use super::money::{Part, parts_of};
use super::rows::Row;
use super::token::Token;
use crate::domain::amount::Amount;

/// Labels of a total, without their spaces.
const TOTALS: [&str; 20] = [
    "TOTAL",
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
const SUGGESTED: [&str; 3] = ["SUGERIDA", "VOLUNTARIA", "SUGERIDO"];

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

/// Words after a figure that make it a count or a measure, not money.
const COUNTED: [&str; 17] = [
    "ARTICULO",
    "ARTICULOS",
    "ITEM",
    "ITEMS",
    "PRODUCTO",
    "PRODUCTOS",
    "UNIDAD",
    "UNIDADES",
    "UND",
    "UNDS",
    "PIEZAS",
    "PUNTOS",
    "PTS",
    "KG",
    "GAL",
    "GALONES",
    "LITROS",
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
}

/// The one amount the firmest label says, or the starred one when there is no label. None when two
/// amounts are said as firmly, or when a tip leaves it in doubt.
pub(super) fn total_of(rows: &[Row]) -> Option<Amount> {
    let said = totals_said(rows);
    let Some(firmest) = said.iter().map(|(label, _)| *label).max() else {
        return Amount::new(starred(rows)?).ok();
    };
    let same = said
        .iter()
        .filter(|(label, _)| *label == firmest || *label == Label::Suggested);
    let total = agreed(same.map(|(_, amount)| *amount))?;

    let has_tip = rows.iter().any(|row| row.has_any(&TIPS));
    let is_exceeded = said.iter().any(|(_, amount)| *amount > Some(total));
    if has_tip && firmest != Label::WithTip && is_exceeded {
        return None;
    }
    Amount::new(total).ok()
}

/// The one amount printed alone between stars, `**** $ 45.900 ****`, as some shops print the total
/// with no label. Stars alone say too little: a row of how it was paid has to say the same amount.
fn starred(rows: &[Row]) -> Option<Decimal> {
    let is_starred = |row: &&Row| {
        let symbols: Vec<char> = row.tokens.iter().filter_map(Token::symbol).collect();
        symbols.starts_with(&['*', '*']) && symbols.contains(&'$') && !row.is_doubtful
    };
    let total = agreed(rows.iter().filter(is_starred).filter_map(|row| {
        let is_silent = row.words().all(|word| currency::named(word).is_some());
        is_silent.then(|| amount_alone(row))
    }))?;
    let is_paid = rows.iter().any(|row| {
        let says_it = |part: &Part<'_>| *part == Part::Figure(Some(total));
        row.has_any(&PAID_WITH) && parts_of(&row.tokens).iter().any(says_it)
    });
    is_paid.then_some(total)
}

/// Every label of a total with the amount it says, `None` when it cannot be read or may be
/// another's.
fn totals_said(rows: &[Row]) -> Vec<(Label, Option<Decimal>)> {
    let mut said = Vec::new();
    for (at, row) in rows.iter().enumerate() {
        let parts = parts_of(&row.tokens);
        let has_figures = parts.iter().any(|part| matches!(part, Part::Figure(_)));
        for segment in segments_of(&parts) {
            let Some(label) = label_of(&segment.words) else {
                continue;
            };
            if row.is_doubtful {
                said.push((label, None));
                continue;
            }
            let amount = if has_figures {
                agreed(segment.figures.into_iter())
            } else {
                amount_below(rows, at)
            };
            // A plain total may count the articles; the one to pay is an amount, read or not.
            if amount.is_some() || label >= Label::ToPay {
                said.push((label, amount));
            }
        }
    }
    said
}

fn segments_of<'a>(parts: &[Part<'a>]) -> Vec<Segment<'a>> {
    let mut segments = Vec::new();
    let mut current = Segment::default();
    for part in parts {
        match *part {
            Part::Figure(figure) => current.figures.push(figure),
            Part::Word(word) => {
                if !current.figures.is_empty() && currency::named(word).is_none() {
                    if COUNTED.contains(&word) {
                        current.figures.push(None);
                    }
                    segments.push(std::mem::take(&mut current));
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

/// The amount of the row under the label at `at`, when it says nothing else. None when the row over the
/// label is an amount alone too: it may be the label's, and the one below the next label's.
fn amount_below(rows: &[Row], at: usize) -> Option<Decimal> {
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
    amount_alone(below)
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
        .any(|segment| label_of(&segment.words).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(rows: &[&str]) -> Option<String> {
        let rows: Vec<Row> = rows
            .iter()
            .map(|text| Row::new((*text).to_owned()))
            .collect();
        total_of(&rows).map(|total| total.amount().to_string())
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
        assert_eq!(read(&["TOTAL 12 ARTICULOS"]), None);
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
}
