//! The shape of 32 random bytes as the app holds them, which a refresh token and a nonce share.

/// The length of 32 bytes in base64url without padding.
const LENGTH: usize = 43;

/// Whether `text` is 32 bytes in base64url without padding: 43 characters of its alphabet.
pub(super) fn is_32_bytes(text: &str) -> bool {
    let alphabet = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_';
    text.len() == LENGTH && text.bytes().all(alphabet)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJ0189-_Q";

    #[test]
    fn forty_three_characters_of_base64url_are_32_bytes() {
        assert!(is_32_bytes(TEXT));
    }

    #[test]
    fn another_length_or_alphabet_is_not() {
        let padded = format!("{}=", &TEXT[..42]);
        let standard = format!("{}+/", &TEXT[..41]);
        let spaced = format!(" {}", &TEXT[..42]);
        for text in [
            "",
            &TEXT[..42],
            &format!("{TEXT}A"),
            &padded,
            &standard,
            &spaced,
        ] {
            assert!(!is_32_bytes(text), "{text:?}");
        }
    }
}
