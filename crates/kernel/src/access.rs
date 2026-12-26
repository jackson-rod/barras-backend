//! What a signed-in user may do: the permission catalog, and the decision on a route's access.

use thiserror::Error;
use time::OffsetDateTime;

use crate::auth::Principal;
use crate::entitlements::{Entitlements, Feature};
use crate::error::{AppError, ErrorKind};

/// Something a route needs the user's role to grant: the catalog, kept in code (ADR-0010).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Permission {
    /// Reading the user's own account.
    AccountRead,
    /// Changing the user's own account.
    AccountWrite,
    /// Reading the user's own onboarding and settings.
    SettingsRead,
    /// Changing the user's own onboarding and settings.
    SettingsWrite,
    /// Reading the user's own capital: accounts, investments and the dashboard.
    CapitalRead,
    /// Changing the user's own capital.
    CapitalWrite,
    /// Reading the user's own budgets, with their progress.
    BudgetsRead,
    /// Changing the user's own budgets.
    BudgetsWrite,
    /// Reading the user's own goals, with their progress and their contributions.
    GoalsRead,
    /// Changing the user's own goals.
    GoalsWrite,
    /// Reading the catalog, quotes, charts and trends.
    MarketsRead,
    /// Changing the user's own watchlist and alerts.
    MarketsWrite,
    /// Reading the headlines.
    NewsRead,
    /// Reading the economic indicators and the rates.
    IndicatorsRead,
}

impl Permission {
    pub const ALL: &'static [Self] = &[
        Self::AccountRead,
        Self::AccountWrite,
        Self::SettingsRead,
        Self::SettingsWrite,
        Self::CapitalRead,
        Self::CapitalWrite,
        Self::BudgetsRead,
        Self::BudgetsWrite,
        Self::GoalsRead,
        Self::GoalsWrite,
        Self::MarketsRead,
        Self::MarketsWrite,
        Self::NewsRead,
        Self::IndicatorsRead,
    ];

    /// The stable code of the permission, `<resource>:<action>` in lower case. It is public
    /// API, like an error code.
    pub const fn code(self) -> &'static str {
        match self {
            Self::AccountRead => "account:read",
            Self::AccountWrite => "account:write",
            Self::SettingsRead => "settings:read",
            Self::SettingsWrite => "settings:write",
            Self::CapitalRead => "capital:read",
            Self::CapitalWrite => "capital:write",
            Self::BudgetsRead => "budgets:read",
            Self::BudgetsWrite => "budgets:write",
            Self::GoalsRead => "goals:read",
            Self::GoalsWrite => "goals:write",
            Self::MarketsRead => "markets:read",
            Self::MarketsWrite => "markets:write",
            Self::NewsRead => "news:read",
            Self::IndicatorsRead => "indicators:read",
        }
    }
}

/// Why a signed-in user was refused. Neither message names the permission or the plan: the
/// app chooses its own text by the code (ADR-0005).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AccessError {
    /// The user's role does not grant the permission the route needs.
    #[error("the user's role does not grant this")]
    PermissionDenied,
    /// The user's plan, as it stands at the time of the request, does not include the feature
    /// the route needs.
    #[error("the user's plan does not include this")]
    PlanRequired,
}

// The codes as constants too, for a module that answers one of its own and the routes that list it.
impl AccessError {
    pub const PERMISSION_DENIED: &'static str = "PERMISSION_DENIED";
    pub const PLAN_REQUIRED: &'static str = "PLAN_REQUIRED";
}

impl AppError for AccessError {
    fn code(&self) -> &'static str {
        match self {
            Self::PermissionDenied => Self::PERMISSION_DENIED,
            Self::PlanRequired => Self::PLAN_REQUIRED,
        }
    }

    fn kind(&self) -> ErrorKind {
        ErrorKind::Forbidden
    }
}

/// Whether `principal` may use a route that needs `permission` and, when given, `feature`, at
/// `now`: first the role must grant the permission, then the plan in force at `now` must
/// include the feature. It reads only the principal, which the access token carries, so no
/// request reads the database to authorise (ADR-0010).
pub fn authorize(
    principal: &Principal,
    permission: Permission,
    feature: Option<Feature>,
    now: OffsetDateTime,
) -> Result<(), AccessError> {
    decide(
        principal.role.permissions(),
        &principal.entitlements,
        permission,
        feature,
        now,
    )
}

/// The decision of `authorize`, over the granted permissions as a list, so that a test can hand
/// it a list that lacks one: no role does today.
fn decide(
    granted: &[Permission],
    entitlements: &Entitlements,
    permission: Permission,
    feature: Option<Feature>,
    now: OffsetDateTime,
) -> Result<(), AccessError> {
    if !granted.contains(&permission) {
        return Err(AccessError::PermissionDenied);
    }
    match feature {
        Some(feature) if !entitlements.allows(feature, now) => Err(AccessError::PlanRequired),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use time::Duration;

    use super::*;
    use crate::auth::Role;
    use crate::entitlements::Plan;
    use crate::id::{SessionId, UserId};

    fn now() -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap()
    }

    fn trader_on(entitlements: Entitlements) -> Principal {
        Principal {
            user_id: UserId::generate(),
            session_id: SessionId::parse("0193a5b8-7c2e-7d4f-8a1b-000000000001").unwrap(),
            role: Role::Trader,
            entitlements,
            expires_at: now() + Duration::minutes(15),
            signed_in_at: None,
        }
    }

    /// The catalog of BAR-14 spec §3.11. The `match` has no wildcard arm, so a new permission
    /// does not compile until it has its row here; list it in `Permission::ALL` as well.
    fn expected_code(permission: Permission) -> &'static str {
        match permission {
            Permission::AccountRead => "account:read",
            Permission::AccountWrite => "account:write",
            Permission::SettingsRead => "settings:read",
            Permission::SettingsWrite => "settings:write",
            Permission::CapitalRead => "capital:read",
            Permission::CapitalWrite => "capital:write",
            Permission::BudgetsRead => "budgets:read",
            Permission::BudgetsWrite => "budgets:write",
            Permission::GoalsRead => "goals:read",
            Permission::GoalsWrite => "goals:write",
            Permission::MarketsRead => "markets:read",
            Permission::MarketsWrite => "markets:write",
            Permission::NewsRead => "news:read",
            Permission::IndicatorsRead => "indicators:read",
        }
    }

    #[test]
    fn the_catalog_lists_each_permission_once_with_its_code() {
        assert_eq!(
            Permission::ALL,
            [
                Permission::AccountRead,
                Permission::AccountWrite,
                Permission::SettingsRead,
                Permission::SettingsWrite,
                Permission::CapitalRead,
                Permission::CapitalWrite,
                Permission::BudgetsRead,
                Permission::BudgetsWrite,
                Permission::GoalsRead,
                Permission::GoalsWrite,
                Permission::MarketsRead,
                Permission::MarketsWrite,
                Permission::NewsRead,
                Permission::IndicatorsRead,
            ]
        );
        for permission in Permission::ALL {
            assert_eq!(permission.code(), expected_code(*permission));
        }
    }

    #[test]
    fn each_code_is_a_resource_and_an_action_in_lower_case() {
        let is_word = |word: &str| !word.is_empty() && word.bytes().all(|b| b.is_ascii_lowercase());
        for permission in Permission::ALL {
            let code = permission.code();
            let (resource, action) = code.split_once(':').unwrap_or_default();
            assert!(is_word(resource), "{code}");
            assert!(is_word(action), "{code}");
        }
    }

    #[test]
    fn no_two_permissions_share_a_code() {
        let codes: HashSet<&str> = Permission::ALL.iter().map(|p| p.code()).collect();
        assert_eq!(codes.len(), Permission::ALL.len());
    }

    #[test]
    fn a_granted_permission_with_no_feature_is_allowed_on_any_plan() {
        for entitlements in [
            Entitlements::lite(),
            Entitlements::new(Plan::Pro, None),
            Entitlements::new(Plan::Pro, Some(now())),
        ] {
            let principal = trader_on(entitlements);
            for permission in Role::Trader.permissions() {
                assert_eq!(
                    authorize(&principal, *permission, None, now()),
                    Ok(()),
                    "{permission:?} on {entitlements:?}"
                );
            }
        }
    }

    #[test]
    fn a_pro_plan_in_force_allows_a_feature() {
        let pro = trader_on(Entitlements::new(
            Plan::Pro,
            Some(now() + Duration::days(7)),
        ));
        for feature in Feature::ALL {
            assert_eq!(
                authorize(&pro, Permission::AccountRead, Some(*feature), now()),
                Ok(()),
                "{feature:?}"
            );
        }
    }

    #[test]
    fn a_lite_plan_is_refused_a_feature() {
        let lite = trader_on(Entitlements::lite());
        for feature in Feature::ALL {
            let refused = authorize(&lite, Permission::AccountRead, Some(*feature), now());
            assert_eq!(
                refused.map_err(|e| e.code()),
                Err("PLAN_REQUIRED"),
                "{feature:?}"
            );
        }
    }

    #[test]
    fn a_pro_plan_is_refused_a_feature_from_the_instant_it_expires() {
        let trial = trader_on(Entitlements::new(Plan::Pro, Some(now())));
        let refused = authorize(
            &trial,
            Permission::AccountWrite,
            Some(Feature::Assistant),
            now(),
        );
        assert_eq!(refused.map_err(|e| e.code()), Err("PLAN_REQUIRED"));
    }

    #[test]
    fn a_permission_not_granted_is_denied_before_the_plan_is_looked_at() {
        let pro = Entitlements::new(Plan::Pro, None);
        let lite = Entitlements::lite();
        for (granted, entitlements, feature) in [
            (&[][..], &pro, None),
            (&[][..], &pro, Some(Feature::Assistant)),
            (&[][..], &lite, Some(Feature::Assistant)),
            (
                &[Permission::AccountRead][..],
                &lite,
                Some(Feature::Assistant),
            ),
        ] {
            let denied = decide(
                granted,
                entitlements,
                Permission::AccountWrite,
                feature,
                now(),
            );
            assert_eq!(
                denied.map_err(|e| e.code()),
                Err("PERMISSION_DENIED"),
                "{granted:?} on {entitlements:?} with {feature:?}"
            );
        }
    }

    #[test]
    fn each_refusal_keeps_its_code_and_is_forbidden() {
        for (error, code) in [
            (AccessError::PermissionDenied, "PERMISSION_DENIED"),
            (AccessError::PlanRequired, "PLAN_REQUIRED"),
        ] {
            assert_eq!(error.code(), code);
            assert_eq!(error.kind(), ErrorKind::Forbidden, "{code}");
            assert!(!error.to_string().is_empty(), "{code}");
        }
    }

    #[test]
    fn no_refusal_names_a_permission_or_a_plan() {
        for error in [AccessError::PermissionDenied, AccessError::PlanRequired] {
            let message = error.to_string();
            for permission in Permission::ALL {
                assert!(!message.contains(permission.code()), "{message}");
            }
            for plan in [Plan::Lite, Plan::Pro] {
                let code = plan.code().to_lowercase();
                assert!(!message.to_lowercase().contains(&code), "{message}");
            }
        }
    }
}
