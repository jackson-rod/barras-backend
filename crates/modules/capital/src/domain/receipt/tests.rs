//! Whole receipts, all of them invented: the shops, their tax numbers and the people.

use barras_kernel::{BOGOTA, Currency};
use time::OffsetDateTime;
use time::macros::datetime;

use super::*;

mod photos;

use photos::PHOTOS;

const LINE: i32 = 40;

fn line(text: String, corners: [(i32, i32); 4]) -> ReceiptLine {
    let text = LineText::new(text).ok().unwrap();
    ReceiptLine::new(text, Corners::new(corners).unwrap())
}

/// The corners of an upright text.
fn upright(x: i32, y: i32, width: i32, height: i32) -> [(i32, i32); 4] {
    let (right, bottom) = (x + width, y + height);
    [(x, y), (right, y), (right, bottom), (x, bottom)]
}

/// A line of the receipt at the row `row`, `column` hundredths from its left.
fn piece(text: &str, column: i32, row: i32) -> ReceiptLine {
    let width = i32::try_from(text.chars().count()).unwrap() * 8;
    let place = upright(column * 10, row * LINE, width.max(1), 28);
    line(text.to_owned(), place)
}

/// The lines of a receipt written as it looks: a row a line, its pieces apart by ` | `.
fn receipt(text: &str) -> Vec<ReceiptLine> {
    let rows = text.lines().map(str::trim).zip(0..);
    rows.flat_map(|(row, at)| {
        let pieces = row.split(" | ").zip(0..);
        pieces
            .filter(|(text, _)| !text.is_empty())
            .map(move |(text, column)| piece(text, column * 45, at))
    })
    .collect()
}

/// The parts apart, since a `ReadParts` shows none.
fn told(
    lines: &[ReceiptLine],
) -> (
    Option<String>,
    Option<Currency>,
    Option<OffsetDateTime>,
    Option<String>,
) {
    let parts = read_receipt(lines).expect("the receipt is readable");
    assert_eq!(parts.kind, Some(ReadKind::Kind(TransactionKind::Expense)));
    (
        parts.amount.map(|amount| amount.amount().to_string()),
        parts.currency,
        parts.occurred_at,
        parts.merchant.map(|merchant| merchant.as_str().to_owned()),
    )
}

#[track_caller]
fn assert_told(
    text: &str,
    amount: &str,
    currency: Option<Currency>,
    at: OffsetDateTime,
    merchant: &str,
) {
    let mut lines = receipt(text);
    let expected = (
        Some(amount.to_owned()),
        currency,
        Some(at),
        Some(merchant.to_owned()),
    );
    assert_eq!(told(&lines), expected);
    // The order the phone finds them in says nothing.
    lines.reverse();
    assert_eq!(told(&lines), expected);
}

#[test]
fn a_supermarket() {
    assert_told(
        "MERCADO LUNA NUEVA S.A.S.
         NIT 900.000.001-1
         CALLE 12 # 34-56 BOGOTA D.C.
         FACTURA ELECTRONICA DE VENTA
         No. LN-10025
         RESOLUCION DIAN 18760000001 DE
         2026-01-15 VIGENCIA 24 MESES
         FECHA: 05/12/2026 | HORA: 18:42
         CLIENTE: PERSONA INVENTADA
         CC 1.000.000.001
         CANT DESCRIPCION | VALOR
         2 LECHE ENTERA | 9.800
         1 ARROZ 1 KG | 5.200
         SUBTOTAL | 15.000
         IVA 5% | 750
         TOTAL ARTICULOS | 3
         TOTAL | $ 15.750
         EFECTIVO | $ 20.000
         CAMBIO | $ 4.250",
        "15750.00",
        Some(Currency::COP),
        datetime!(2026-12-05 18:42 -5),
        "MERCADO LUNA NUEVA S.A.S.",
    );
}

#[test]
fn a_restaurant_with_a_tip() {
    assert_told(
        "Fogón de Marte
         NIT: 900000002-2
         Mesa 4 | 05-dic-2026 08:15 p. m.
         2 Ajiaco | 58.000
         Subtotal | 58.000
         Impoconsumo 8% | 4.640
         Total | 62.640
         Propina | 5.800
         Total con propina | 68.440",
        "68440.00",
        Some(Currency::COP),
        datetime!(2026-12-05 20:15 -5),
        "Fogón de Marte",
    );
}

#[test]
fn a_large_supermarket_whose_label_names_the_subtotal_and_the_total() {
    for arrow in ["**SUBTOTAL/TOTAL --->", "SUBTOTAL/TOTAL >>>>"] {
        assert_told(
            &format!(
                "HIPERMERCADO VIA LACTEA
                 NIT 900.000.004-4
                 05/12/2026 17:20
                 CAFE MOLIDO | 23.801
                 PAN TAJADO | 12.400
                 {arrow} | 36.200
                 TARJETA DEBITO | 36.200
                 CAMBIO | 0
                 TARIFA | COMPRA | BASE | IMPUESTO
                 19% | 36.201 | 30.421 | 5.780
                 TOTAL | 36.201 | 30.421 | 5.780"
            ),
            "36200.00",
            Some(Currency::COP),
            datetime!(2026-12-05 17:20 -5),
            "HIPERMERCADO VIA LACTEA",
        );
    }
}

#[test]
fn a_receipt_printed_some_seconds_after_the_purchase_keeps_its_time() {
    assert_told(
        "FERRETERIA PLUTON
         NIT 900.000.005-5
         Fecha: 05/12/2026 Hora: 16:42:07
         TOTAL | 8.300
         Impresa el 05/12/2026 Hora: 16:42:31",
        "8300.00",
        Some(Currency::COP),
        datetime!(2026-12-05 16:42 -5),
        "FERRETERIA PLUTON",
    );
}

#[test]
fn a_petrol_station() {
    assert_told(
        "BIENVENIDOS
         ESTACION COMETA AZUL
         NIT 900.000.003-3
         KM 5 VIA AL PUERTO
         2026/12/05 06:10:22
         PRODUCTO | CORRIENTE
         GALONES | 6,250
         PRECIO | $ 16.000
         TOTAL A PAGAR
         $ 100 000",
        "100000.00",
        Some(Currency::COP),
        datetime!(2026-12-05 06:10 -5),
        "ESTACION COMETA AZUL",
    );
}

#[test]
fn a_pharmacy_whose_things_expire() {
    assert_told(
        "DROGUERIA SATURNO
         TEL 601 000 0000
         Fecha 5 de diciembre de 2026
         ACETAMINOFEN | 8.900
         LOTE A1 VENCE 05/01/2028
         DESCUENTO | -900
         NETO A PAGAR | 8,000.00
         IVA INCLUIDO",
        "8000.00",
        None,
        datetime!(2026-12-05 00:00 -5),
        "DROGUERIA SATURNO",
    );
}

#[test]
fn a_card_voucher() {
    assert_told(
        "CREDIBANCO
         CAFE NEBULOSA
         DIC 05 2026 | 09:31
         VENTA CREDITO **** 0000
         COMPRA NETA | $ 11.111
         IVA | $ 889
         TOTAL | $ 12.000
         APROBADA 000001",
        "12000.00",
        None,
        datetime!(2026-12-05 09:31 -5),
        "CAFE NEBULOSA",
    );
}

#[test]
fn one_in_another_currency() {
    assert_told(
        "Orbit Diner
         12/05/2026 1:05 PM
         Card valid 12/25/2026
         Subtotal | 20.00
         Tax | 1.60
         Total USD | $21.60",
        "21.60",
        Some(Currency::USD),
        datetime!(2026-12-05 13:05 -5),
        "Orbit Diner",
    );
}

#[test]
fn what_it_cannot_tell_stays_empty() {
    let only_date = receipt("05/12/2026\n12 | 34");
    let at = datetime!(2026-12-05 00:00 -5);
    assert_eq!(told(&only_date), (None, None, Some(at), None));
    let only_total = receipt("TOTAL | 5.000");
    let amount = Some("5000.00".to_owned());
    assert_eq!(told(&only_total), (amount, None, None, None));
}

#[test]
fn one_with_neither_a_total_nor_a_date_is_unreadable() {
    for text in [
        "",
        "MERCADO LUNA\nNIT 900.000.001-1",
        "TOTAL 5.000\nTOTAL 6.000",
        "TOTAL",
        "SUBTOTAL 5.000",
    ] {
        assert!(read_receipt(&receipt(text)).is_none(), "{text}");
    }
}

#[test]
fn whatever_a_moment_says_it_is_told_in_bogota() {
    let (.., at, _) = told(&receipt("05/12/2026 23:59"));
    let at = at.unwrap();
    assert_eq!(at.to_offset(BOGOTA).hour(), 23);
    assert_eq!(at, datetime!(2026-12-06 04:59 UTC));
}

#[test]
fn a_row_of_300_pieces_half_dates_and_half_times_is_read() {
    let most = i32::try_from(MOST_LINES).unwrap();
    let lines: Vec<ReceiptLine> = (0..most)
        .map(|at| {
            let text = if at % 2 == 0 {
                "05/12/2026 "
            } else {
                "12:30 13:45 "
            };
            let text: String = text.chars().cycle().take(200).collect();
            line(text, upright(at * 300, 0, 200, 20))
        })
        .collect();
    let (_, _, at, _) = told(&lines);
    assert_eq!(at, Some(datetime!(2026-12-05 00:00 -5)));
}

/// The fragments of receipts, of dates and of amounts, and what no receipt should hold.
const FRAGMENTS: [&str; 40] = [
    "TOTAL",
    "A PAGAR",
    "FECHA",
    "HORA",
    "NIT",
    "PROPINA",
    "DIC",
    "DE",
    "$",
    "€",
    "US$",
    ".",
    ",",
    "-",
    ":",
    "/",
    "'",
    "+",
    "(",
    "%",
    " ",
    "\t",
    "\u{0}",
    "\u{301}",
    "\u{202E}",
    "ñ",
    "ß",
    "漢字",
    "👩‍👩‍👧",
    "٤",
    "0",
    "9",
    "12",
    "31",
    "900",
    "2026",
    "9999",
    "99999999999999999999",
    "a.m.",
    "N.I.T.",
];

/// A generator of the same numbers on every run.
struct Dice(u64);

impl Dice {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % u64::try_from(limit).unwrap()).unwrap()
    }

    fn corner(&mut self, most: usize) -> (i32, i32) {
        let mut at =
            || i32::try_from(self.below(2 * most + 1)).unwrap() - i32::try_from(most).unwrap();
        (at(), at())
    }
}

#[test]
fn no_text_and_no_box_makes_it_panic() {
    let mut dice = Dice(0x5EED);
    for round in 0..300 {
        let most = if round % 2 == 0 { 100_000 } else { 200 };
        let lines: Vec<ReceiptLine> = (0..dice.below(40))
            .map(|_| {
                let fragments = 1 + dice.below(12);
                let text: String = (0..fragments)
                    .map(|_| FRAGMENTS[dice.below(FRAGMENTS.len())])
                    .collect();
                let text: String = text.chars().take(200).collect();
                let corners = if dice.below(2) == 0 {
                    [(); 4].map(|()| dice.corner(most))
                } else {
                    let (x, y) = dice.corner(most / 2);
                    let (width, height) = dice.corner(most / 2);
                    upright(x, y, width, height)
                };
                line(text, corners)
            })
            .collect();
        read_receipt(&lines);
    }
}

#[test]
fn the_longest_receipts_are_read_whatever_they_hold() {
    let most = i32::try_from(MOST_LINES).unwrap();
    for fragment in [
        "9", "9.", "123 ", "1:", "1/", "ñ", "A.", " ", "* ", "$1 ", "TOTAL ", "DIC ",
    ] {
        let text: String = fragment.repeat(200).chars().take(200).collect();
        // Each on a row of its own, all on one row, and all in one place.
        for (across, down) in [(0, 30), (300, 0), (0, 0)] {
            let lines: Vec<ReceiptLine> = (0..most)
                .map(|at| line(text.clone(), upright(at * across, at * down, 200, 20)))
                .collect();
            read_receipt(&lines);
        }
    }
}

type Turn = fn((i32, i32)) -> (i32, i32);

/// The lines of a photo, each corner moved by `turn`.
fn photographed(lines: &[(&str, [(i32, i32); 4])], turn: Turn) -> Vec<ReceiptLine> {
    let lines = lines.iter();
    lines
        .map(|(text, corners)| line((*text).to_owned(), corners.map(turn)))
        .collect()
}

fn total(lines: &[ReceiptLine]) -> Option<String> {
    let amount = read_receipt(lines)?.amount?;
    Some(amount.amount().to_string())
}

/// At one degree the recognizer glued letters to the amount, `20.800ęŚš`. Elsewhere it puts such letters
/// in the place of a digit, `1.20ęł`, so nothing tells whether the amount is whole.
fn expected(degrees: i32) -> Option<&'static str> {
    (degrees != 1).then_some("20800.00")
}

const QUARTERS: [Turn; 4] = [
    |(x, y)| (x, y),
    |(x, y)| (1_000 - y, x),
    |(x, y)| (1_000 - x, 1_000 - y),
    |(x, y)| (y, 1_000 - x),
];

#[test]
fn a_photo_tilted_or_on_any_side_gives_its_total() {
    for (degrees, lines) in PHOTOS {
        for (quarter, turn) in QUARTERS.into_iter().enumerate() {
            let read = total(&photographed(lines, turn));
            assert_eq!(read.as_deref(), expected(degrees), "{degrees} {quarter}");
        }
    }
}

#[test]
fn the_amount_is_on_its_row_at_one_degree_too() {
    let (_, lines) = PHOTOS
        .into_iter()
        .find(|(degrees, _)| *degrees == 1)
        .unwrap();
    let whole = lines.iter().map(|(text, corners)| {
        let text = text.trim_end_matches(|letter: char| !letter.is_ascii());
        line(text.to_owned(), *corners)
    });
    let read = total(&whole.collect::<Vec<_>>());
    assert_eq!(read.as_deref(), Some("20800.00"));
}

#[test]
fn a_text_that_runs_up_the_margin_changes_nothing() {
    for (degrees, lines) in PHOTOS {
        let mut lines = photographed(lines, |at| at);
        for x in [900, 940] {
            let up = [(x, 700), (x, 100), (x + 25, 100), (x + 25, 700)];
            lines.push(line("TOTAL A PAGAR 99.999".to_owned(), up));
        }
        assert_eq!(total(&lines).as_deref(), expected(degrees), "{degrees}");
    }
}

#[test]
fn a_photo_taken_from_one_side_gives_its_total() {
    // The slope of the rows goes from one degree down to one degree up, over the 700 pixels of the
    // receipt: `y` moves by `x` times a slope of 1 in 57 at each end.
    let skewed: Turn = |(x, y)| (x, y + (x - 500) * (450 - y) / (57 * 260));
    for (degrees, lines) in PHOTOS {
        let read = total(&photographed(lines, skewed));
        assert_eq!(read.as_deref(), expected(degrees), "{degrees}");
    }
}

#[test]
fn amounts_that_slide_from_their_labels_give_the_total_or_none() {
    let (_, lines) = PHOTOS[6];
    let mut given = Vec::new();
    // Up to half a row: past it, nothing on the photo tells whose each amount is.
    for slide in -22..=22 {
        let slid = lines.iter().map(|(text, corners)| {
            let down = if corners[0].0 > 700 { slide } else { 0 };
            line((*text).to_owned(), corners.map(|(x, y)| (x, y + down)))
        });
        let total = total(&slid.collect::<Vec<_>>());
        assert!(
            total.is_none() || total.as_deref() == Some("20800.00"),
            "{slide} {total:?}"
        );
        given.extend(total.map(|_| slide));
    }
    assert!(given.len() > 20, "{given:?}");
}

#[test]
fn an_amount_under_its_label_is_read_unless_it_is_clearly_nearer_to_the_next_row() {
    let read = |next: i32| {
        let rows = [("TOTAL", 1_000), ("5.000", 1_050), ("GRACIAS", next)];
        let lines = rows.map(|(text, y)| line(text.to_owned(), upright(0, y, 100, 20)));
        total(&lines)
    };
    assert_eq!(read(1_100).as_deref(), Some("5000.00"));
    assert_eq!(read(1_090).as_deref(), Some("5000.00"));
    assert_eq!(read(1_089), None);
}

#[test]
fn an_amount_beside_the_next_label_is_not_the_one_under_the_total() {
    let read = |down: i32, next: i32| {
        let lines = [
            ("TOTAL", 0, 100),
            ("50.000", 600, 100 + down),
            ("EFECTIVO", 0, 100 + next),
        ];
        let lines = lines.map(|(text, x, y)| line(text.to_owned(), upright(x, y, 100, 28)));
        total(&lines)
    };
    // Nearer to `TOTAL` than that, it is on its row.
    for down in 15..=44 {
        assert_eq!(read(down, 44), None, "{down}");
    }
    for next in [56, 70, 100] {
        for down in next * 5 / 9 + 1..=next {
            assert_eq!(read(down, next), None, "{down} {next}");
        }
    }
}

#[test]
fn lines_of_no_area_are_left_out() {
    let mut lines = receipt("05/12/2026\nTOTAL | 5.000");
    lines.push(line("TOTAL 9.999".to_owned(), [(7, 7); 4]));
    assert_eq!(total(&lines).as_deref(), Some("5000.00"));
    let nowhere = [line("TOTAL 9.999".to_owned(), [(7, 7); 4])];
    assert!(read_receipt(&nowhere).is_none());
}
