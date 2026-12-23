//! The instruments a title names (BAR-32 spec §3.10).

use std::collections::BTreeSet;

use barras_kernel::InstrumentId;

/// A name of an instrument: words of `a-z 0-9` joined by one space, as markets keeps them. Two
/// instruments may go by one alias, as a share and its preferred share go by their issuer's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstrumentAlias {
    pub instrument: InstrumentId,
    pub alias: String,
}

/// The instruments one of whose aliases the title holds as whole words, each once, by id. A phrase
/// is found across the punctuation between its words.
pub fn instruments_in(title: &str, aliases: &[InstrumentAlias]) -> Vec<InstrumentId> {
    let words = words_of(title);
    // A space on each side keeps the match to whole words. An empty alias looks for two spaces,
    // which no title has.
    let is_named = |one: &&InstrumentAlias| words.contains(&format!(" {} ", one.alias));
    let named: BTreeSet<_> = aliases
        .iter()
        .filter(is_named)
        .map(|one| one.instrument)
        .collect();
    named.into_iter().collect()
}

/// The words of the text, folded, with one space before each and one after the last. What is
/// neither a letter nor a digit parts two words.
fn words_of(text: &str) -> String {
    let folded: String = text.to_lowercase().chars().filter_map(fold).collect();
    let mut words = String::from(" ");
    for word in folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
    {
        words.push_str(word);
        words.push(' ');
    }
    words
}

/// The lower-case character without the accent Spanish gives it, by a fixed table; none for the
/// accent alone, which a text may write as a character of its own after the letter's. Any other
/// letter stays as it is, a part of its word.
fn fold(c: char) -> Option<char> {
    match c {
        'á' => Some('a'),
        'é' => Some('e'),
        'í' => Some('i'),
        'ó' => Some('o'),
        'ú' | 'ü' => Some('u'),
        'ñ' => Some('n'),
        // The acute accent, the diaeresis and the tilde.
        '\u{301}' | '\u{308}' | '\u{303}' => None,
        other => Some(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::alias;

    /// Whether the title names an instrument that goes by the alias.
    fn names(title: &str, text: &str) -> bool {
        !instruments_in(title, &[alias(InstrumentId::generate(), text)]).is_empty()
    }

    #[test]
    fn a_word_is_found_in_any_case_with_or_without_its_accents() {
        for title in [
            "¿Bitcóin?",
            "BITCÓIN",
            "bitcoin",
            "El bitcoin, a la baja",
            "«Bitcoin»: qué es",
            "Bitcoin/dólar",
            "bitcoin\u{a0}hoy",
            "Bitco\u{301}in",
        ] {
            assert!(names(title, "bitcoin"), "{title:?}");
        }
    }

    #[test]
    fn a_part_of_a_word_is_not_the_word() {
        for title in [
            "Los bitcoins suben",
            "Criptobitcoin",
            "bitcoin2",
            "bit coin",
            // Letters out of the table, which part no word.
            "bitcoinö",
            "çbitcoin",
            "",
            "¡!",
        ] {
            assert!(!names(title, "bitcoin"), "{title:?}");
        }
    }

    #[test]
    fn every_accent_of_spanish_is_folded() {
        assert!(names("ÁÉÍÓÚÜÑ", "aeiouun"));
        assert!(names("áéíóúüñ", "aeiouun"));
        assert!(names("u\u{308}n\u{303}", "un"));
    }

    #[test]
    fn a_phrase_is_found_whole_and_in_order_across_punctuation() {
        for title in [
            "Grupo Éxito vende",
            "El grupo «Éxito»",
            "grupo - éxito",
            "Ventas del Grupo\u{2009}Éxito",
        ] {
            assert!(names(title, "grupo exito"), "{title:?}");
        }
        for title in [
            "El éxito del grupo",
            "Grupo de Éxito",
            "Subgrupo Éxito",
            "Grupo exitoso",
        ] {
            assert!(!names(title, "grupo exito"), "{title:?}");
        }
    }

    #[test]
    fn an_empty_alias_names_nothing() {
        for title in ["", "¡!", "Bitcoin - hoy"] {
            assert!(!names(title, ""), "{title:?}");
        }
    }

    #[test]
    fn each_instrument_named_comes_once_by_id_and_two_may_share_an_alias() {
        let mut ids = [(); 4].map(|()| InstrumentId::generate());
        ids.sort();
        let [share, preferred, bitcoin, ether] = ids;
        let aliases = [
            alias(bitcoin, "btc"),
            alias(bitcoin, "bitcoin"),
            alias(preferred, "bancolombia"),
            alias(ether, "ethereum"),
            alias(share, "bancolombia"),
        ];
        let named = instruments_in("Bancolombia ofrece bitcoin (BTC)", &aliases);
        assert_eq!(named, [share, preferred, bitcoin]);
        assert_eq!(instruments_in("El dólar baja", &aliases), []);
    }
}
