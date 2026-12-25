//! The currency of a receipt: the one it names, or pesos when it is a Colombian one.

use barras_kernel::Currency;

use super::rows::Row;
use super::token::Token;
use super::total::Total;

/// What only a Colombian receipt is taken to print: the shop's tax number. Other countries print the
/// name of its tax on sales, `IVA`, too.
const COLOMBIAN: [&str; 1] = ["NIT"];

/// A name that other countries give their currency too.
const PESOS: &str = "PESOS";

/// The codes of the currencies called so.
const IN_PESOS: [&str; 4] = ["COP", "MXN", "CLP", "ARS"];

/// The currency a word names, taking Colombian ones for `PESOS`.
pub(super) fn named(word: &str) -> Option<Currency> {
    let code = match word {
        PESOS => "COP",
        "DOLARES" | "DOLLARS" => "USD",
        "EUROS" => "EUR",
        "COP" | "USD" | "EUR" | "MXN" | "GBP" | "CLP" | "ARS" | "BRL" => word,
        _ => return None,
    };
    Currency::new(code).ok()
}

/// What some words say of the currency.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Named {
    Nothing,
    One(Currency),
    /// Two of them, or pesos of no known country.
    Unsure,
}

/// The currency of the receipt. The words beside the total say it, unless they name another than
/// pesos and the receipt names two. Elsewhere, a currency other than pesos may be the one of an
/// exchange rate or one the shop takes, so it says nothing of a total that was read, nor on a
/// Colombian receipt: that leaves it empty. When none is named, a Colombian receipt is in pesos.
///
/// A `$` alone says nothing. A `€` is what a phone may read in a `%`: it says euros only on a receipt
/// with no `$`, and nothing on a Colombian one or one that names pesos.
pub(super) fn currency_of(rows: &[Row], total: Option<&Total<'_>>) -> Option<Currency> {
    let is_colombian = rows.iter().any(|row| row.has_any(&COLOMBIAN));
    let beside = total.iter().flat_map(|total| &total.currencies).copied();
    let beside = named_by(beside.filter(|word| named(word).is_some()), is_colombian);
    let anywhere = rows.iter().flat_map(|row| {
        let words = row.words().filter(|word| named(word).is_some());
        words.chain(dollars(&row.tokens))
    });
    let anywhere = named_by(anywhere, is_colombian);
    let has_sign = |sign| {
        let mut tokens = rows.iter().flat_map(|row| &row.tokens);
        tokens.any(|token| token.symbol() == Some(sign))
    };
    let is_in_euros = has_sign('€') && !has_sign('$');
    match (beside, anywhere) {
        (Named::One(Currency::COP), _) => Some(Currency::COP),
        (Named::One(currency), anywhere) => (anywhere == beside).then_some(currency),
        (Named::Unsure, _) | (Named::Nothing, Named::Unsure) => None,
        (Named::Nothing, Named::One(Currency::COP)) => (!is_in_euros).then_some(Currency::COP),
        (Named::Nothing, Named::One(currency)) => {
            (!is_colombian && total.is_none()).then_some(currency)
        }
        (Named::Nothing, Named::Nothing) => match (is_colombian, is_in_euros) {
            (true, false) => Some(Currency::COP),
            (false, true) => Some(Currency::EUR),
            _ => None,
        },
    }
}

/// What `words`, each the name of a currency, say together.
fn named_by<'a>(words: impl Iterator<Item = &'a str>, is_colombian: bool) -> Named {
    let mut one = None;
    let mut has_pesos = false;
    for word in words {
        if word == PESOS && !is_colombian {
            has_pesos = true;
            continue;
        }
        let currency = named(word);
        if one.is_some() && one != currency {
            return Named::Unsure;
        }
        one = currency;
    }
    match one {
        Some(currency) if has_pesos && !IN_PESOS.contains(&currency.as_str()) => Named::Unsure,
        Some(currency) => Named::One(currency),
        None if has_pesos => Named::Unsure,
        None => Named::Nothing,
    }
}

/// A `USD` for each of the signs `US$` and `U$S`.
fn dollars(tokens: &[Token]) -> impl Iterator<Item = &str> {
    let nexts = tokens.iter().skip(1);
    tokens.iter().zip(nexts).filter_map(|(token, next)| {
        let is_dollar = matches!(token.word(), Some("US" | "U")) && next.symbol() == Some('$');
        is_dollar.then_some("USD")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::receipt::total::total_of;

    fn read(rows: &[&str]) -> Option<Currency> {
        let rows: Vec<Row> = rows
            .iter()
            .map(|text| Row::new((*text).to_owned()))
            .collect();
        currency_of(&rows, total_of(&rows).as_ref())
    }

    #[test]
    fn a_code_a_name_or_a_sign_says_which_it_is() {
        for (text, currency) in [
            ("TOTAL COP 5.000", Currency::COP),
            ("NIT 900 SON CINCO MIL PESOS", Currency::COP),
            ("TOTAL USD 5.00", Currency::USD),
            ("TOTAL US$5.00", Currency::USD),
            ("TOTAL U$S 5.00", Currency::USD),
            ("5 dólares", Currency::USD),
            ("TOTAL 5,00 €", Currency::EUR),
            ("5 EUROS", Currency::EUR),
        ] {
            assert_eq!(read(&[text]), Some(currency), "{text}");
        }
        assert_eq!(read(&["MXN 5"]).unwrap().as_str(), "MXN");
    }

    #[test]
    fn what_it_names_wins_over_a_colombian_mark_and_two_names_say_nothing() {
        assert_eq!(read(&["NIT 900", "TOTAL USD 5.00"]), Some(Currency::USD));
        assert_eq!(read(&["USD 5.00", "COP 20.000"]), None);
        assert_eq!(read(&["US$ 5.00", "USD 5.00"]), Some(Currency::USD));
    }

    #[test]
    fn a_euro_sign_is_doubted_beside_a_peso_sign_or_a_colombian_mark() {
        let misread = ["NIT 900", "20€ DESCUENTO", "TOTAL $ 5.000"];
        assert_eq!(read(&misread), Some(Currency::COP));
        assert_eq!(read(&["20€ DESCUENTO", "TOTAL $ 5.000"]), None);
        assert_eq!(read(&["NIT 900", "TOTAL 5,00 €"]), None);
        assert_eq!(read(&["NIT 900", "TOTAL 5,00 EUR €"]), Some(Currency::EUR));
    }

    #[test]
    fn a_colombian_mark_is_pesos_and_a_bare_sign_nothing() {
        assert_eq!(read(&["N.I.T. 900", "$ 5.000"]), Some(Currency::COP));
        // Mexico and Spain print the tax too, and other countries count in pesos.
        assert_eq!(read(&["IVA 19%"]), None);
        assert_eq!(read(&["TOTAL 5.000 PESOS"]), None);
        assert_eq!(read(&["TOTAL 5.000 PESOS", "TRM USD 4.100"]), None);
        assert_eq!(read(&["TOTAL 500 PESOS MXN"]).unwrap().as_str(), "MXN");
        assert_eq!(read(&["TOTAL $ 5.000"]), None);
        assert_eq!(read(&["US 5.000"]), None);
    }

    #[test]
    fn another_currency_counts_only_beside_the_total() {
        for other in [
            "TRM USD 4.100",
            "ACEPTAMOS DOLARES",
            "TOTAL EN DOLARES 12.50",
            "TOTAL USD 12.50",
            "PAGUE EN US$ 12.50",
        ] {
            for total in ["TOTAL A PAGAR 50.000", "TOTAL A PAGAR $ 50.000"] {
                assert_eq!(read(&["NIT 900", total, other]), None, "{other}");
                assert_eq!(read(&[total, other]), None, "{other}");
            }
            let pesos = ["NIT 900", "TOTAL A PAGAR COP 50.000", other];
            assert_eq!(read(&pesos), Some(Currency::COP), "{other}");
        }
        assert_eq!(read(&["NIT 900", "TOTAL 50.000 TRM USD 4.100"]), None);
        assert_eq!(read(&["NIT 900", "USD 5.00"]), None);
        assert_eq!(read(&["NIT 900", "TOTAL", "USD 5.00"]), Some(Currency::USD));
        assert_eq!(read(&["TOTAL USD 5.00", "COP 20.000"]), None);
        assert_eq!(read(&["TOTAL 5,00 €", "TRM COP 4.500"]), None);
    }

    #[test]
    fn pesos_of_no_known_country_and_another_currency_say_nothing() {
        assert_eq!(read(&["SON 5.000 PESOS", "TRM USD 4.100"]), None);
    }
}
