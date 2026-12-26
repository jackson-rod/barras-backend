//! `Notice`: RevenueCat's word that something changed, never what (BAR-53 spec §3.4).

use std::collections::BTreeSet;

use super::customer::CustomerId;
use super::external_text::{NoticeId, NoticeKind};

/// The five fields in which a notice names people (BAR-54 plan R8), as it writes them. A transfer
/// fills the last two alone: who lost the purchase, and who has it now. It has no `Debug`: the names
/// are the customers' random ids (BAR-54 plan R8c).
#[derive(Clone, Copy, Default)]
pub struct NamedIn<'a> {
    pub app_user_id: Option<&'a str>,
    pub original_app_user_id: Option<&'a str>,
    pub aliases: &'a [String],
    pub transferred_from: &'a [String],
    pub transferred_to: &'a [String],
}

/// A notice, and every id of ours it may name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub id: NoticeId,
    pub kind: NoticeKind,
    names: BTreeSet<CustomerId>,
}

impl Notice {
    /// Reads the names of the five fields, each once. A name that is no random id of ours, such as
    /// the anonymous ones RevenueCat makes, is nobody we know.
    pub fn new(id: NoticeId, kind: NoticeKind, named_in: NamedIn<'_>) -> Self {
        let single = [named_in.app_user_id, named_in.original_app_user_id];
        let lists = [
            named_in.aliases,
            named_in.transferred_from,
            named_in.transferred_to,
        ];
        let names = single
            .into_iter()
            .flatten()
            .chain(lists.into_iter().flatten().map(String::as_str))
            .filter_map(|name| CustomerId::parse(name).ok())
            .collect();
        Self { id, kind, names }
    }

    /// The ids to look up. A test names nobody: RevenueCat makes its names up.
    pub fn names(&self) -> Vec<CustomerId> {
        if self.kind.is_test() {
            return Vec::new();
        }
        self.names.iter().copied().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::customer_id;

    fn text(byte: u8) -> String {
        customer_id(byte).expose().to_string()
    }

    fn notice(kind: &str, named_in: NamedIn<'_>) -> Notice {
        Notice::new(
            NoticeId::parse("n-1").unwrap(),
            NoticeKind::parse(kind).unwrap(),
            named_in,
        )
    }

    fn sorted(bytes: &[u8]) -> Vec<CustomerId> {
        let mut ids: Vec<_> = bytes.iter().map(|byte| customer_id(*byte)).collect();
        ids.sort();
        ids
    }

    #[test]
    fn it_names_the_union_of_the_five_fields_each_once() {
        let (first, second) = (text(1), text(2));
        let aliases = [text(1), text(3), "$RCAnonymousID:87c6049c".to_owned()];
        let (from, to) = ([text(4)], [text(5), text(2)]);

        let names = notice(
            "RENEWAL",
            NamedIn {
                app_user_id: Some(&first),
                original_app_user_id: Some(&second),
                aliases: &aliases,
                transferred_from: &from,
                transferred_to: &to,
            },
        )
        .names();

        assert_eq!(names, sorted(&[1, 2, 3, 4, 5]));
    }

    #[test]
    fn a_test_and_a_notice_about_strangers_name_nobody() {
        let ours = text(1);
        let named = NamedIn {
            app_user_id: Some(&ours),
            ..NamedIn::default()
        };
        let stranger = NamedIn {
            app_user_id: Some("somebody"),
            ..NamedIn::default()
        };

        assert_eq!(notice("TEST", named).names(), []);
        assert_eq!(notice("RENEWAL", stranger).names(), []);
        assert_eq!(notice("RENEWAL", NamedIn::default()).names(), []);
    }

    #[test]
    fn debug_hides_the_names() {
        let ours = text(1);
        let named = NamedIn {
            app_user_id: Some(&ours),
            ..NamedIn::default()
        };

        assert!(!format!("{:?}", notice("RENEWAL", named)).contains(&ours));
    }
}
