//! `Attribution`: whom a figure is owed to, which the screen that shows it must say (ADR-0012).

/// A source, named as it asks to be, its text and its link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attribution {
    pub source: &'static str,
    pub text: &'static str,
    pub link: &'static str,
}

#[cfg(test)]
mod tests {
    use crate::testing::{BANKS, DANE, TRM};

    #[test]
    fn the_samples_of_the_tests_tell_the_three_sources_apart() {
        assert!(DANE != TRM && TRM != BANKS && BANKS != DANE);
    }
}
