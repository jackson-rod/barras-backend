//! The module's ports: a trait for each role an outside system plays for it.

mod budget_store;
mod declared_profile;
mod expense_categories;
mod spending;

pub use budget_store::BudgetStore;
pub use declared_profile::DeclaredProfile;
pub use expense_categories::ExpenseCategories;
pub use spending::Spending;
