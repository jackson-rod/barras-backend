//! The currency of a receipt: the one it names, or pesos when it is a Colombian one.

use barras_kernel::Currency;

use super::rows::Row;
use super::token::Token;

/// What only a Colombian receipt is taken to print: the shop's tax number, or the tax on sales.
const COLOMBIAN: [&str; 2] = ["NIT", "IVA"];

/// The currency a word names.
pub(super) fn named(word: &str) -> Option<Currency> {
    let code = match word {
        "PESOS" => "COP",
        "DOLARES" | "DOLLARS" => "USD",
        "EUROS" => "EUR",
        "COP" | "USD" | "EUR" | "MXN" | "GBP" | "CLP" | "ARS" | "BRL" => word,
        _ => return None,
    };
    Currency::new(code).ok()
}

/// The one currency the receipt names. Two of them say nothing, and neither does a `$` alone.
pub(super) fn currency_of(rows: &[Row]) -> Option<Currency> {
    let mut found = rows.iter().flat_map(|row| {
        let words = row.words().filter_map(named);
        words.chain(signs(&row.tokens))
    });
    if let Some(first) = found.next() {
        return found.all(|other| other == first).then_some(first);
    }
    let is_colombian = rows.iter().any(|row| row.has_any(&COLOMBIAN));
    is_colombian.then_some(Currency::COP)
}

/// The currencies of the signs `€`, `US$` and `U$S`.
fn signs(tokens: &[Token]) -> impl Iterator<Item = Currency> {
    let nexts = tokens.iter().skip(1).map(Some).chain([None]);
    tokens.iter().zip(nexts).filter_map(|(token, next)| {
        if token.symbol() == Some('€') {
            return Some(Currency::EUR);
        }
        let is_dollar =
            matches!(token.word(), Some("US" | "U")) && next.and_then(Token::symbol) == Some('$');
        is_dollar.then_some(Currency::USD)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(rows: &[&str]) -> Option<Currency> {
        let rows: Vec<Row> = rows
            .iter()
            .map(|text| Row::new((*text).to_owned()))
            .collect();
        currency_of(&rows)
    }

    #[test]
    fn a_code_a_name_or_a_sign_says_which_it_is() {
        for (text, currency) in [
            ("TOTAL COP 5.000", Currency::COP),
            ("SON CINCO MIL PESOS", Currency::COP),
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
        assert_eq!(read(&["NIT 900", "USD 5.00"]), Some(Currency::USD));
        assert_eq!(read(&["USD 5.00", "COP 20.000"]), None);
        assert_eq!(read(&["US$ 5.00", "USD 5.00"]), Some(Currency::USD));
    }

    #[test]
    fn a_colombian_mark_is_pesos_and_a_bare_sign_nothing() {
        assert_eq!(read(&["N.I.T. 900", "$ 5.000"]), Some(Currency::COP));
        assert_eq!(read(&["IVA 19%"]), Some(Currency::COP));
        assert_eq!(read(&["TOTAL $ 5.000"]), None);
        assert_eq!(read(&["US 5.000"]), None);
    }
}
