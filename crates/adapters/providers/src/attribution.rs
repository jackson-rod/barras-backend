//! What a source requires Barras to show beside its data.

/// The attribution a source requires (ADR-0012): the source's name, the sentence to show beside
/// its data, and the link to it. Each provider declares its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attribution {
    /// The source, named as it asks to be.
    pub source: &'static str,
    /// The sentence to show beside the data.
    pub text: &'static str,
    /// The page the attribution links to.
    pub link: &'static str,
}
