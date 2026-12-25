//! The tokens of a row: its words without case or accents, its digits, and what lies between.

/// The smallest piece the rules look at. No `Debug`: it holds a receipt's text.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum Token {
    /// Letters, in upper case and without accents.
    Word(String),
    /// ASCII digits.
    Number(String),
    /// White space, however much.
    Space,
    Symbol(char),
}

impl Token {
    pub(super) fn word(&self) -> Option<&str> {
        match self {
            Self::Word(word) => Some(word),
            _ => None,
        }
    }

    pub(super) fn number(&self) -> Option<&str> {
        match self {
            Self::Number(digits) => Some(digits),
            _ => None,
        }
    }

    pub(super) fn symbol(&self) -> Option<char> {
        match self {
            Self::Symbol(symbol) => Some(*symbol),
            _ => None,
        }
    }
}

/// The tokens of `text`. Initials are one word: `N.I.T.` is `NIT`, and `p.m.` is `PM`.
pub(super) fn tokens_of(text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    for character in text.chars() {
        if is_accent(character) {
            continue;
        }
        if character.is_whitespace() {
            if !matches!(tokens.last(), Some(Token::Space)) {
                tokens.push(Token::Space);
            }
        } else if character.is_ascii_digit() {
            match tokens.last_mut() {
                Some(Token::Number(digits)) => digits.push(character),
                _ => tokens.push(Token::Number(character.to_string())),
            }
        } else if character.is_alphanumeric() {
            match tokens.last_mut() {
                Some(Token::Word(word)) => word.extend(folded(character)),
                _ => tokens.push(Token::Word(folded(character).collect())),
            }
        } else {
            tokens.push(Token::Symbol(character));
        }
    }
    with_initials_joined(&tokens)
}

/// A combining accent, which some text recognition writes after its letter.
fn is_accent(character: char) -> bool {
    matches!(character, '\u{300}'..='\u{36F}')
}

fn folded(character: char) -> impl Iterator<Item = char> {
    character.to_uppercase().map(|upper| match upper {
        'Á' | 'À' | 'Â' | 'Ä' | 'Ã' => 'A',
        'É' | 'È' | 'Ê' | 'Ë' => 'E',
        'Í' | 'Ì' | 'Î' | 'Ï' => 'I',
        'Ó' | 'Ò' | 'Ô' | 'Ö' | 'Õ' => 'O',
        'Ú' | 'Ù' | 'Û' | 'Ü' => 'U',
        'Ñ' => 'N',
        'Ç' => 'C',
        other => other,
    })
}

fn with_initials_joined(tokens: &[Token]) -> Vec<Token> {
    let mut joined = Vec::with_capacity(tokens.len());
    let mut at = 0;
    while let Some(token) = tokens.get(at) {
        at += 1;
        let Some(first) = initial(Some(token)) else {
            joined.push(token.clone());
            continue;
        };
        let mut word = first.to_owned();
        while is_point(tokens.get(at))
            && let Some(next) = initial(tokens.get(at + 1))
        {
            word.push_str(next);
            at += 2;
        }
        let is_joined = word.chars().nth(1).is_some();
        if is_joined && is_point(tokens.get(at)) {
            at += 1;
        }
        joined.push(Token::Word(word));
    }
    joined
}

fn is_point(token: Option<&Token>) -> bool {
    token.and_then(Token::symbol) == Some('.')
}

/// The word of one letter that `token` is.
fn initial(token: Option<&Token>) -> Option<&str> {
    let word = token?.word()?;
    word.chars().nth(1).is_none().then_some(word)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tokens of `text` written apart, a space as `_`.
    fn written(text: &str) -> String {
        let written = tokens_of(text).into_iter().map(|token| match token {
            Token::Word(text) | Token::Number(text) => text,
            Token::Space => "_".to_owned(),
            Token::Symbol(symbol) => symbol.to_string(),
        });
        written.collect::<Vec<_>>().join("|")
    }

    #[test]
    fn a_word_loses_its_case_and_its_accents() {
        assert_eq!(written("Señor Résumen"), "SENOR|_|RESUMEN");
        assert_eq!(written("resolucio\u{301}n"), "RESOLUCION");
        assert_eq!(written("straße"), "STRASSE");
    }

    #[test]
    fn digits_letters_and_symbols_are_apart() {
        assert_eq!(written("TOTAL:$ 45.9O0"), "TOTAL|:|$|_|45|.|9|O|0");
        assert_eq!(written("a \t b"), "A|_|B");
        assert_eq!(written("٤5"), "٤|5");
    }

    #[test]
    fn initials_are_one_word() {
        assert_eq!(written("N.I.T. 9"), "NIT|_|9");
        assert_eq!(written("C.C"), "CC");
        assert_eq!(written("3 p.m."), "3|_|PM");
        assert_eq!(written("a. m."), "A|.|_|M|.");
        assert_eq!(written("A.BC"), "A|.|BC");
        assert_eq!(written("T O"), "T|_|O");
    }

    #[test]
    fn a_token_is_one_kind_alone() {
        let tokens = tokens_of("A1-");
        let kinds: Vec<_> = tokens
            .iter()
            .map(|token| (token.word(), token.number(), token.symbol()))
            .collect();
        assert_eq!(
            kinds,
            [
                (Some("A"), None, None),
                (None, Some("1"), None),
                (None, None, Some('-'))
            ]
        );
    }
}
