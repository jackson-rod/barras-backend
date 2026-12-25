//! Whole receipts, all of them invented: the shops, their tax numbers and the people.

use barras_kernel::{BOGOTA, Currency};
use time::OffsetDateTime;
use time::macros::datetime;

use super::*;

const LINE: u32 = 40;

fn line(text: String, place: TextBox) -> ReceiptLine {
    ReceiptLine::new(LineText::new(text).ok().unwrap(), place)
}

/// A line of the receipt at the row `row`, `column` hundredths from its left.
fn piece(text: &str, column: u32, row: u32) -> ReceiptLine {
    let width = u32::try_from(text.chars().count()).unwrap() * 8;
    let place = TextBox::new(column * 10, row * LINE, width.max(1), 28).unwrap();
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
        datetime!(2026-12-05 06:10:22 -5),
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
        Some(Currency::COP),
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
        Some(Currency::COP),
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

    fn pixels(&mut self, most: usize) -> u32 {
        u32::try_from(self.below(most)).unwrap()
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
                let place = TextBox::new(
                    dice.pixels(most),
                    dice.pixels(most),
                    1 + dice.pixels(most),
                    1 + dice.pixels(most),
                );
                line(text, place.unwrap())
            })
            .collect();
        read_receipt(&lines);
    }
}

#[test]
fn the_longest_receipts_are_read_whatever_they_hold() {
    let most = u32::try_from(MOST_LINES).unwrap();
    for fragment in [
        "9", "9.", "123 ", "1:", "1/", "ñ", "A.", " ", "* ", "$1 ", "TOTAL ", "DIC ",
    ] {
        let text: String = fragment.repeat(200).chars().take(200).collect();
        // Each on a row of its own, all on one row, and all in one place.
        for (across, down) in [(0, 30), (300, 0), (0, 0)] {
            let lines: Vec<ReceiptLine> = (0..most)
                .map(|at| {
                    let place = TextBox::new(at * across, at * down, 200, 20).unwrap();
                    line(text.clone(), place)
                })
                .collect();
            read_receipt(&lines);
        }
    }
}
