//! When a receipt says that the purchase was.

use barras_kernel::{BOGOTA, bogota_midnight};
use time::{OffsetDateTime, Time, UtcOffset};

use super::rows::Row;
use super::time_of_day::times_of;
use super::written_date::{Order, WrittenDate, date_at};

/// Words of a date that is not the purchase's: that of the authorization to invoice, a due date or
/// an offer's.
const OTHER_DATES: [&str; 32] = [
    "RESOLUCION",
    "RES",
    "AUTORIZACION",
    "AUTORIZADA",
    "AUTORIZADO",
    "AUTORIZA",
    "HABILITACION",
    "HABILITA",
    "NUMERACION",
    "DIAN",
    "VALIDACION",
    "VIGENCIA",
    "VIGENTE",
    "VALIDO",
    "VALIDA",
    "DESDE",
    "HASTA",
    "VENCE",
    "VENCIMIENTO",
    "VCTO",
    "VTO",
    "EXPIRA",
    "NACIMIENTO",
    "LIMITE",
    "CADUCIDAD",
    "CADUCA",
    "EXPIRACION",
    "OPORTUNO",
    "PROXIMO",
    "PROXIMA",
    "SUSPENSION",
    "HABILITADA",
];

/// How many rows the text of another date may take before the row of the date.
const ROWS_OF_OTHER: usize = 3;

const DATE_LABELS: [&str; 2] = ["FECHA", "DATE"];

/// Words that say a date is the purchase's, whatever its row says after it.
const PURCHASE: [&str; 10] = [
    "FECHA",
    "DATE",
    "HORA",
    "TIME",
    "COMPRA",
    "VENTA",
    "EMISION",
    "EXPEDICION",
    "GENERACION",
    "TRANSACCION",
];

const TIME_LABELS: [&str; 2] = ["HORA", "TIME"];

/// A date that may be the purchase's.
struct Candidate {
    date: WrittenDate,
    /// Whether it is labelled as a date or has a time beside it, which makes it firmer than one
    /// that has neither.
    is_firm: bool,
    /// Two at most, which already say that the time is in doubt: a row may hold thousands of dates
    /// and as many times.
    times: Vec<Time>,
}

/// The purchase's moment: its date with its time, by Bogotá's clock, or the start of the day when no
/// time is told. A receipt of today is so never in the future. None when there is no date, or when
/// two could be it.
pub(super) fn occurred_at(rows: &[Row]) -> Option<OffsetDateTime> {
    let mut candidates = Vec::new();
    let mut orders = Vec::new();
    // How many more rows the text of another date, still without it, may take.
    let mut other_left = 0;
    for row in rows {
        let dates = dates_of(row);
        orders.extend(dates.said.iter().filter_map(|(_, date)| date.order()));
        other_left = if !dates.said.is_empty() {
            candidates.extend(candidates_of(row, dates, other_left > 0));
            0
        } else if row.has_any(&OTHER_DATES) {
            ROWS_OF_OTHER
        } else {
            other_left.saturating_sub(1)
        };
    }

    let is_month_first = orders.contains(&Order::MonthFirst) && !orders.contains(&Order::DayFirst);
    let order = if is_month_first {
        Order::MonthFirst
    } else {
        Order::DayFirst
    };
    let is_any_firm = candidates.iter().any(|candidate| candidate.is_firm);
    candidates.retain(|candidate| candidate.is_firm == is_any_firm);
    let date = agreed(
        candidates
            .iter()
            .map(|candidate| candidate.date.read(order)),
    )??;
    let beside: Vec<Time> = candidates
        .into_iter()
        .flat_map(|candidate| candidate.times)
        .collect();
    let time = if beside.is_empty() {
        agreed(labelled_times(rows))
    } else {
        agreed(beside.into_iter())
    };
    Some(time.map_or_else(
        || bogota_midnight(date),
        |time| {
            date.with_time(time)
                .assume_offset(BOGOTA)
                .to_offset(UtcOffset::UTC)
        },
    ))
}

/// The dates of a row.
struct Dates<'a> {
    /// Each with the words between it and the one before.
    said: Vec<(Vec<&'a str>, WrittenDate)>,
    /// The words after the last.
    after: Vec<&'a str>,
}

fn dates_of(row: &Row) -> Dates<'_> {
    let mut said = Vec::new();
    let mut words = Vec::new();
    let mut at = 0;
    while let Some(token) = row.tokens.get(at) {
        if let Some((date, end)) = date_at(&row.tokens, at) {
            said.push((std::mem::take(&mut words), date));
            at = end;
            continue;
        }
        words.extend(token.word());
        at += 1;
    }
    Dates { said, after: words }
}

/// The dates of a row that may be the purchase's. `is_other_above` says that a row above spoke of
/// another date that has not come yet.
fn candidates_of(row: &Row, dates: Dates<'_>, is_other_above: bool) -> Vec<Candidate> {
    let is_other_after = dates.after.iter().any(|word| OTHER_DATES.contains(word));
    let mut before = dates.said.iter().flat_map(|(words, _)| words);
    if is_other_after && !before.any(|word| PURCHASE.contains(word)) {
        return Vec::new();
    }
    let times = two_of(times_of(&row.tokens));
    let mut candidates = Vec::new();
    let mut is_other = is_other_above;
    for (words, date) in dates.said {
        // A second date with no word of its own, or with an `A` before it, is what the first is.
        if words.iter().any(|word| word.chars().nth(2).is_some()) {
            is_other = words.iter().any(|word| OTHER_DATES.contains(word));
        }
        if is_other {
            continue;
        }
        let is_labelled = words.iter().any(|word| DATE_LABELS.contains(word));
        candidates.push(Candidate {
            date,
            is_firm: !times.is_empty() || (is_labelled && !is_other_above),
            times: times.clone(),
        });
    }
    candidates
}

/// The first of `times`, and the first that differs from it.
fn two_of(times: Vec<Time>) -> Vec<Time> {
    let first = times.first().copied();
    let other = times.into_iter().find(|time| Some(*time) != first);
    first.into_iter().chain(other).collect()
}

/// The times of the rows labelled as one.
fn labelled_times(rows: &[Row]) -> impl Iterator<Item = Time> {
    rows.iter()
        .filter(|row| row.has_any(&TIME_LABELS) && !row.has_any(&OTHER_DATES))
        .flat_map(|row| times_of(&row.tokens))
}

/// The one value all of `values` are.
fn agreed<T: PartialEq>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.all(|value| value == first).then_some(first)
}

#[cfg(test)]
mod tests {
    use time::format_description::well_known::Rfc3339;
    use time::macros::datetime;

    use super::*;

    /// The moment the rows say, by Bogotá's clock.
    fn read(rows: &[&str]) -> Option<String> {
        let rows: Vec<Row> = rows
            .iter()
            .map(|text| Row::new((*text).to_owned()))
            .collect();
        let at = occurred_at(&rows)?;
        assert_eq!(at.offset(), UtcOffset::UTC);
        Some(at.to_offset(BOGOTA).format(&Rfc3339).unwrap())
    }

    #[track_caller]
    fn assert_read(rows: &[&str], expected: &str) {
        let expected = format!("{expected}-05:00");
        assert_eq!(read(rows).as_deref(), Some(expected.as_str()), "{rows:?}");
    }

    #[test]
    fn a_date_has_the_time_beside_it_or_the_one_labelled_or_starts_its_day() {
        assert_read(&["FECHA: 05/12/2026 02:30 PM"], "2026-12-05T14:30:00");
        assert_read(&["05/12/2026", "HORA: 14:30:15"], "2026-12-05T14:30:00");
        assert_read(&["05/12/2026 HORA 14:30"], "2026-12-05T14:30:00");
        assert_read(&["05/12/2026"], "2026-12-05T00:00:00");
        // Neither says which it was.
        assert_read(&["05/12/2026 14:30 15:40"], "2026-12-05T00:00:00");
        assert_read(&["05/12/2026", "MESA 4 14:30"], "2026-12-05T00:00:00");
    }

    #[test]
    fn a_receipt_of_today_is_never_in_the_future() {
        // The first minutes of a day in Bogotá, and its last.
        for now in [
            datetime!(2026-12-05 05:00 UTC),
            datetime!(2026-12-06 04:59:59 UTC),
        ] {
            let rows = [Row::new("FECHA 05/12/2026".to_owned())];
            assert!(occurred_at(&rows).unwrap() <= now);
        }
    }

    #[test]
    fn a_date_that_reads_two_ways_is_day_first_unless_another_shows_the_month_first() {
        assert_read(&["05/12/2026"], "2026-12-05T00:00:00");
        assert_read(&["12/25/2026"], "2026-12-25T00:00:00");
        assert_read(
            &["FECHA 05/12/2026", "VENCE 06/25/2026"],
            "2026-05-12T00:00:00",
        );
        assert_read(
            &["FECHA 05/12/2026", "VENCE 25/06/2026", "HASTA 06/25/2026"],
            "2026-12-05T00:00:00",
        );
    }

    #[test]
    fn the_dates_of_an_authorization_or_of_a_due_day_are_not_the_purchase_s() {
        let purchase = "FECHA 05/12/2026";
        for other in [
            "RESOLUCION DIAN 18760000001 DEL 2026-01-15",
            "AUTORIZACION 187 DESDE 15/01/2026 HASTA 15/01/2028",
            "VIGENCIA: 15/01/2026 - 15/01/2028",
            "VIGENCIA 15/01/2026 A 15/01/2028",
            "FECHA DE VENCIMIENTO: 05/01/2027",
            "VENCE 05/01/2027",
            "CADUCIDAD 05/01/2027",
            "CADUCA 05/01/2027",
            "EXPIRACION 05/01/2027",
            "PAGO OPORTUNO 05/01/2027",
            "PROXIMO PAGO 05/01/2027",
            "PROXIMA LECTURA 05/01/2027",
            "SUSPENSION 05/01/2027",
            "HABILITADA 05/01/2027",
        ] {
            assert_eq!(read(&[other]), None, "{other}");
            assert_read(&[purchase, other], "2026-12-05T00:00:00");
            assert_read(&[&format!("{purchase} {other}")], "2026-12-05T00:00:00");
        }
    }

    #[test]
    fn a_date_keeps_no_more_times_than_tell_that_they_differ() {
        let times: String = (0..600)
            .map(|at| format!("{}:{:02} ", at % 24, at % 60))
            .collect();
        let row = Row::new("05/12/2026 ".repeat(300) + &times);
        let candidates = candidates_of(&row, dates_of(&row), false);
        assert_eq!(candidates.len(), 300);
        assert!(
            candidates
                .iter()
                .all(|candidate| candidate.times.len() <= 2)
        );
        assert_read(&["05/12/2026 14:30 14:30 14:30"], "2026-12-05T14:30:00");
        assert_read(&["05/12/2026 14:30 14:30 15:40"], "2026-12-05T00:00:00");
    }

    #[test]
    fn the_text_of_an_authorization_spans_up_to_three_rows() {
        let text = ["RESOLUCION DIAN 18760000001", "PREFIJO LN 1 A 5000", "DE"];
        for rows in 1..=text.len() {
            let mut rows = text[..rows].to_vec();
            rows.push("2026-01-15");
            assert_eq!(read(&rows), None, "{rows:?}");
            rows.push("FECHA 05/12/2026");
            assert_read(&rows, "2026-12-05T00:00:00");
        }
        let far = [text[0], "MESA 4", "CAJA 1", "TURNO 2", "05/12/2026"];
        assert_read(&far, "2026-12-05T00:00:00");
    }

    #[test]
    fn a_date_that_its_row_goes_on_to_say_is_another_s_is_not_the_purchase_s() {
        for other in [
            "2026-01-15 VIGENCIA 24 MESES",
            "2026-01-15 A 2028-01-15 VIGENCIA",
            "2026-01-15 23:59 VENCE",
        ] {
            assert_eq!(read(&[other]), None, "{other}");
            assert_read(&[other, "05/12/2026"], "2026-12-05T00:00:00");
        }
        assert_read(
            &["FECHA 05/12/2026 RESOLUCION DIAN 187"],
            "2026-12-05T00:00:00",
        );
        assert_read(&["05/12/2026 VENCE 05/01/2027"], "2026-12-05T00:00:00");
    }

    #[test]
    fn an_authorization_goes_on_in_the_row_below() {
        let above = "RESOLUCION DIAN 18760000001 DE";
        assert_eq!(read(&[above, "2026-01-15 PREFIJO A"]), None);
        assert_read(
            &[above, "FECHA 2026-01-15 PREFIJO A", "FECHA 05/12/2026"],
            "2026-12-05T00:00:00",
        );
        // The purchase's, when there is no other.
        assert_read(&[above, "FECHA 05/12/2026"], "2026-12-05T00:00:00");
        assert_read(
            &["RESOLUCION DEL 2026-01-15", "05/12/2026"],
            "2026-12-05T00:00:00",
        );
    }

    #[test]
    fn a_labelled_date_or_one_with_a_time_is_firmer_than_a_bare_one() {
        assert_read(&["01/02/2026", "FECHA 05/12/2026"], "2026-12-05T00:00:00");
        assert_read(&["01/02/2026", "05/12/2026 14:30"], "2026-12-05T14:30:00");
        assert_eq!(read(&["01/02/2026", "05/12/2026"]), None);
        assert_eq!(read(&["FECHA 01/02/2026", "05/12/2026 14:30"]), None);
        assert_read(
            &["FECHA 05/12/2026", "2026-12-05 14:30"],
            "2026-12-05T14:30:00",
        );
        assert_eq!(read(&["FECHA", "HORA 14:30"]), None);
    }
}
