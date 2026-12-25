//! Who was paid: the first row near the top of a receipt that reads as a name.

use super::money::{Part, parts_of};
use super::rows::Row;
use super::token::{Token, tokens_of};
use super::total;
use super::written_date::date_at;
use crate::domain::merchant::Merchant;

/// How many rows from the top a name may be in.
const NEAR_THE_TOP: usize = 10;

/// An amount from which a row is taken for a thing bought, not for a name with a number.
const A_PRICE: u32 = 1_000;

/// Words that begin what follows the heading: the customer, whose name is never kept, or the things
/// bought.
const ENDS: [&str; 20] = [
    "CLIENTE",
    "ADQUIRIENTE",
    "ADQUIRENTE",
    "COMPRADOR",
    "PACIENTE",
    "USUARIO",
    "NOMBRE",
    "NOMBRES",
    "CC",
    "CEDULA",
    "IDENTIFICACION",
    "CAJERO",
    "CAJERA",
    "VENDEDOR",
    "MESERO",
    "ATENDIDO",
    "ATENDIO",
    "DESCRIPCION",
    "CANT",
    "SUBTOTAL",
];

/// Words that do the same when they begin a row alone, since a name may hold them.
const FIRST_ENDS: [&str; 6] = ["SENOR", "SENORES", "SENORA", "SR", "SRA", "PRODUCTO"];

/// Words of a heading that names no one.
const HEADINGS: [&str; 45] = [
    "FACTURA",
    "DOCUMENTO",
    "TIQUETE",
    "TICKET",
    "RECIBO",
    "COMPROBANTE",
    "PREFACTURA",
    "INVOICE",
    "RECEIPT",
    "BIENVENIDO",
    "BIENVENIDOS",
    "BIENVENIDA",
    "WELCOME",
    "GRACIAS",
    "REGIMEN",
    "RESPONSABLE",
    "RESPONSABLES",
    "CONTRIBUYENTE",
    "CONTRIBUYENTES",
    "AUTORRETENEDOR",
    "AUTORRETENEDORES",
    "RETENEDOR",
    "RETENEDORES",
    "IVA",
    "RESOLUCION",
    "AUTORIZACION",
    "DIAN",
    "FECHA",
    "HORA",
    "DATE",
    "TEL",
    "TELS",
    "TELEFONO",
    "TELEFONOS",
    "CEL",
    "CELULAR",
    "PBX",
    "WHATSAPP",
    "DIRECCION",
    "WWW",
    "HTTP",
    "HTTPS",
    "APROBADA",
    "REDEBAN",
    "CREDIBANCO",
];

/// Words that make a heading when they begin a row alone, since a name may hold them.
const FIRST_HEADINGS: [&str; 20] = [
    "ORIGINAL",
    "COPIA",
    "COPY",
    "VENTA",
    "COMPRA",
    "PUNTO",
    "CAJA",
    "TURNO",
    "MESA",
    "PEDIDO",
    "ORDEN",
    "SUCURSAL",
    "SEDE",
    "BARRIO",
    "DIR",
    "CUENTA",
    "PAGO",
    "VISA",
    "MASTERCARD",
    "NO",
];

/// Words of an address, when the row has a number too.
const ADDRESS: [&str; 24] = [
    "CALLE",
    "CLL",
    "CL",
    "CRA",
    "CR",
    "KR",
    "KRA",
    "CARRERA",
    "AV",
    "AVENIDA",
    "AK",
    "AC",
    "DG",
    "DIAGONAL",
    "TV",
    "TRANSVERSAL",
    "KM",
    "AUTOPISTA",
    "LOCAL",
    "LC",
    "PISO",
    "BOGOTA",
    "OFICINA",
    "MANZANA",
];

/// Rows that are a city alone.
const CITIES: [&str; 18] = [
    "BOGOTA",
    "BOGOTADC",
    "MEDELLIN",
    "CALI",
    "BARRANQUILLA",
    "CARTAGENA",
    "BUCARAMANGA",
    "CUCUTA",
    "PEREIRA",
    "MANIZALES",
    "ARMENIA",
    "IBAGUE",
    "NEIVA",
    "VILLAVICENCIO",
    "SANTAMARTA",
    "PASTO",
    "TUNJA",
    "COLOMBIA",
];

/// What a row says of who was paid.
enum Reading {
    Name(Merchant),
    /// Not a name: the next row may be.
    Other,
    /// No name comes from here on.
    End,
}

/// The merchant, or `None` when no row near the top reads as a name.
pub(super) fn merchant_of(rows: &[Row]) -> Option<Merchant> {
    for row in rows.iter().take(NEAR_THE_TOP) {
        match reading_of(row) {
            Reading::Name(merchant) => return Some(merchant),
            Reading::Other => {}
            Reading::End => return None,
        }
    }
    None
}

fn reading_of(row: &Row) -> Reading {
    let first = row.words().next();
    let begins = |words: &[&str]| first.is_some_and(|first| words.contains(&first));
    if row.has_any(&ENDS) || begins(&FIRST_ENDS) || total::is_total(row) {
        return Reading::End;
    }
    let is_heading = row.has_any(&HEADINGS) || begins(&FIRST_HEADINGS);
    if is_heading || is_address(row) || is_city(row) || is_link(row) || has_date(row) {
        return Reading::Other;
    }
    if has_price(row) {
        return Reading::End;
    }
    name_of(&row.text).map_or(Reading::Other, Reading::Name)
}

/// Whether the row has words and a price. Digits alone may be a telephone.
fn has_price(row: &Row) -> bool {
    let prices = parts_of(&row.tokens).into_iter().any(|part| match part {
        Part::Figure(amount) => amount.is_some_and(|amount| amount >= A_PRICE.into()),
        Part::Word(_) => false,
    });
    // The tax number beside a name may read as a price.
    prices && row.words().next().is_some() && !row.has_any(&["NIT"])
}

fn is_address(row: &Row) -> bool {
    row.has_any(&ADDRESS) && row.tokens.iter().any(|token| token.number().is_some())
}

fn is_city(row: &Row) -> bool {
    let words: String = row.words().collect();
    CITIES.contains(&words.as_str())
}

fn is_link(row: &Row) -> bool {
    row.tokens.iter().any(|token| token.symbol() == Some('@'))
}

fn has_date(row: &Row) -> bool {
    (0..row.tokens.len()).any(|start| date_at(&row.tokens, start).is_some())
}

/// The name a row holds, up to the tax number: mostly letters, and at least three.
fn name_of(text: &str) -> Option<Merchant> {
    let seen: String = text.chars().filter(|c| !is_invisible(*c)).collect();
    let name: Vec<&str> = seen
        .split_whitespace()
        .take_while(|written| !is_tax_label(written))
        .collect();
    let name = name.join(" ");
    let name = name.trim_matches(|c: char| !c.is_alphanumeric() && !matches!(c, '.' | ')' | '!'));
    let letters = name.chars().filter(|c| c.is_alphabetic()).count();
    let others = name
        .chars()
        .filter(|c| !c.is_alphabetic() && !c.is_whitespace())
        .count();
    if letters < 3 || others >= letters {
        return None;
    }
    Merchant::parse(name).ok()
}

/// Whether `c` shows nothing, though one of them counts as a letter.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{61C}' | '\u{2060}' | '\u{FEFF}' | '\u{3164}'
    )
}

/// Whether `written` begins with `NIT`, its number behind it or not.
fn is_tax_label(written: &str) -> bool {
    let tokens = tokens_of(written);
    let first = tokens.iter().find(|token| token.symbol().is_none());
    first.and_then(Token::word) == Some("NIT")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(rows: &[&str]) -> Option<String> {
        let rows: Vec<Row> = rows
            .iter()
            .map(|text| Row::new((*text).to_owned()))
            .collect();
        merchant_of(&rows).map(|merchant| merchant.as_str().to_owned())
    }

    #[test]
    fn the_first_row_that_reads_as_a_name_is_the_merchant_as_it_was_printed() {
        for (row, name) in [
            ("Tienda La Ñapa S.A.S.", "Tienda La Ñapa S.A.S."),
            ("*** Panadería Trigal ***", "Panadería Trigal"),
            ("MERCADO LUNA 24", "MERCADO LUNA 24"),
            ("MERCADO LUNA NIT 900.000.001-1", "MERCADO LUNA"),
            ("MERCADO LUNA - N.I.T.:900000001", "MERCADO LUNA"),
            ("ORDEN Y ASEO LUNA", "MERCADO SOL"),
            ("LA ORDEN DEL CAFE", "LA ORDEN DEL CAFE"),
        ] {
            assert_eq!(read(&[row, "MERCADO SOL"]).as_deref(), Some(name), "{row}");
        }
    }

    #[test]
    fn a_heading_an_address_or_a_number_is_passed_over() {
        for row in [
            "FACTURA ELECTRÓNICA DE VENTA",
            "DOCUMENTO EQUIVALENTE POS",
            "TIQUETE DE CAJA",
            "¡BIENVENIDOS!",
            "NIT 900.000.001-1",
            "NIT: 900000001",
            "CALLE 12 # 34-56",
            "Cra. 7 No 12-34 Local 5",
            "BOGOTÁ D.C.",
            "TEL: 601 000 0000",
            "WWW.EJEMPLO.CO",
            "HOLA@EJEMPLO.CO",
            "05/12/2026",
            "FECHA 05 DIC 2026",
            "RESPONSABLE DE IVA",
            "601-000-0000",
            "6010000000",
            "****",
            "AB",
        ] {
            assert_eq!(
                read(&[row, "MERCADO LUNA"]).as_deref(),
                Some("MERCADO LUNA"),
                "{row}"
            );
        }
    }

    #[test]
    fn nothing_from_the_customer_the_things_bought_or_the_total_on_is_the_merchant() {
        for row in [
            "CLIENTE: PERSONA INVENTADA",
            "CLIENTE",
            "C.C. 1.000.000.001",
            "CEDULA 1000000001",
            "SEÑOR(ES): PERSONA INVENTADA",
            "NOMBRE PERSONA INVENTADA",
            "CANT DESCRIPCION VALOR",
            "LECHE 4.500",
            "TOTAL",
            "SUBTOTAL 5.000",
        ] {
            assert_eq!(read(&[row, "PERSONA INVENTADA"]), None, "{row}");
        }
    }

    #[test]
    fn a_name_far_from_the_top_or_that_no_merchant_may_have_is_none() {
        let mut rows = ["NIT 900"; NEAR_THE_TOP].to_vec();
        rows.push("MERCADO LUNA");
        assert_eq!(read(&rows), None);
        assert_eq!(read(&["A".repeat(65).as_str()]), None);
        assert_eq!(read(&["MERCADO\u{7}LUNA"]), None);
        assert_eq!(read(&["MERCADO \u{202E}LUNA"]), None);
        assert_eq!(read(&[]), None);
    }

    #[test]
    fn what_no_one_sees_is_not_part_of_a_name() {
        for hidden in [
            '\u{200B}', '\u{200E}', '\u{200F}', '\u{61C}', '\u{2060}', '\u{FEFF}', '\u{3164}',
        ] {
            let blank = hidden.to_string().repeat(5);
            assert_eq!(read(&[&blank]), None);
            assert_eq!(read(&[&format!("AB{blank}")]), None);
            let row = format!("{hidden}MERCADO {hidden}LU{hidden}NA{hidden}");
            assert_eq!(read(&[&row]).as_deref(), Some("MERCADO LUNA"));
        }
    }

    #[test]
    fn a_thing_bought_ends_the_heading_from_a_price_of_1000() {
        assert_eq!(read(&["PAN 1.000", "MERCADO SOL"]), None);
        assert_eq!(
            read(&["MERCADO LUNA 999"]).as_deref(),
            Some("MERCADO LUNA 999")
        );
    }

    #[test]
    fn a_name_has_three_letters_and_more_letters_than_the_rest() {
        assert_eq!(read(&["SOL"]).as_deref(), Some("SOL"));
        for other in ["LUNA 1-23", "LUNA 12-34-56", "05 DIC 2026 ABIERTO LUNES"] {
            assert_eq!(
                read(&[other, "MERCADO SOL"]).as_deref(),
                Some("MERCADO SOL"),
                "{other}"
            );
        }
    }
}
