//! `Provider`: who vouches for a person who signs in without an email code (BAR-14 spec §3.6).

/// A provider of ID tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Provider {
    Apple,
    Google,
}

impl Provider {
    /// The name `barras.user_identities.provider` keeps, one its CHECK allows.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Apple => "apple",
            Self::Google => "google",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_provider_is_stored_by_its_name() {
        assert_eq!(Provider::Apple.as_str(), "apple");
        assert_eq!(Provider::Google.as_str(), "google");
    }
}
