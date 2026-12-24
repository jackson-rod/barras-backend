//! What a bank pays for the money it holds: the rate of its savings, and of its CDTs by term
//! (BAR-32 spec §3.13; BAR-39 plan R5 to R10).

use std::fmt;

use barras_kernel::Institution;
use barras_kernel::fixed_code::FixedCode as _;
use rust_decimal::Decimal;
use thiserror::Error;
use time::{Date, Duration};

use super::left_out::LeftOut;
use super::percent::Percent;

/// A term of the CDTs, by the account under which the Superintendencia Financiera publishes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CdtTerm {
    account: u16,
    label: &'static str,
    min_days: u16,
    max_days: Option<u16>,
}

impl CdtTerm {
    /// The number of its account, which names it.
    pub fn account(self) -> u16 {
        self.account
    }

    /// What the source calls the account, to the letter: another label is another account.
    pub fn label(self) -> &'static str {
        self.label
    }

    /// Its shortest term, in days.
    pub fn min_days(self) -> u16 {
        self.min_days
    }

    /// Its longest, in days; none for the last, which has no end.
    pub fn max_days(self) -> Option<u16> {
        self.max_days
    }
}

const fn term(account: u16, label: &'static str, min_days: u16, max_days: u16) -> CdtTerm {
    CdtTerm {
        account,
        label,
        min_days,
        max_days: Some(max_days),
    }
}

/// The terms Barras keeps, the shortest first. The source has one account more, 40, which it labels
/// «A 30 DIAS» as it does the 10: what it holds is a guess, so it is left out (R6).
pub const CDT_TERMS: [CdtTerm; 13] = [
    term(10, "A 30 DIAS", 30, 30),
    term(20, "ENTRE 31 Y 44 DIAS", 31, 44),
    term(30, "A 45 DIAS", 45, 45),
    term(50, "A 60 DIAS", 60, 60),
    term(60, "ENTRE 61 Y 89 DIAS", 61, 89),
    term(70, "A 90 DIAS", 90, 90),
    term(80, "ENTRE 91 Y 119 DIAS", 91, 119),
    term(90, "A 120 DIAS", 120, 120),
    term(100, "ENTRE 121 Y 179 DIAS", 121, 179),
    term(110, "A 180 DIAS", 180, 180),
    term(120, "ENTRE 181 Y 359 DIAS", 181, 359),
    term(130, "A 360 DIAS", 360, 360),
    CdtTerm {
        account: 140,
        label: "SUPERIORES A 360 DIAS",
        min_days: 361,
        max_days: None,
    },
];

/// What a bank pays for: the savings its customers hold, or a CDT of a term.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BankProduct {
    /// The active savings of natural persons: the rate of the money already there, not an offer
    /// (R5).
    Savings,
    Cdt(CdtTerm),
}

/// A code and a shortest term that name no `BankProduct`. It quotes neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("the code and the days name no product of a bank")]
pub struct UnknownBankProduct;

impl BankProduct {
    pub fn code(self) -> &'static str {
        match self {
            Self::Savings => "savings",
            Self::Cdt(_) => "cdt",
        }
    }

    /// Its shortest term, in days; 0 for savings, which have none.
    pub fn min_days(self) -> u16 {
        match self {
            Self::Savings => 0,
            Self::Cdt(term) => term.min_days,
        }
    }

    /// Its longest term, in days, when it has one.
    pub fn max_days(self) -> Option<u16> {
        match self {
            Self::Savings => None,
            Self::Cdt(term) => term.max_days,
        }
    }

    /// Reads a product back from its code and its shortest term, as a stored row names it.
    pub fn from_code(code: &str, min_days: u16) -> Result<Self, UnknownBankProduct> {
        CDT_TERMS
            .into_iter()
            .map(Self::Cdt)
            .chain([Self::Savings])
            .find(|product| (product.code(), product.min_days()) == (code, min_days))
            .ok_or(UnknownBankProduct)
    }
}

/// An effective annual rate, in percent: over 0 and at most 100, with 2 decimals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnnualRate(Percent);

/// Why a value is not an `AnnualRate`. It never quotes the value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("the annual rate is out of range")]
pub struct AnnualRateOutOfRange;

impl AnnualRate {
    pub fn new(value: Decimal) -> Result<Self, AnnualRateOutOfRange> {
        let percent = Percent::new(value).map_err(|_| AnnualRateOutOfRange)?;
        if percent.value() <= Decimal::ZERO || percent.value() > Decimal::ONE_HUNDRED {
            return Err(AnnualRateOutOfRange);
        }
        Ok(Self(percent))
    }

    pub fn value(self) -> Decimal {
        self.0.value()
    }
}

/// With its 2 decimals, as `9.50`.
impl fmt::Display for AnnualRate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// A rate as its source publishes it, of a bank and a product Barras keeps: the day of its cut, and
/// the value, 0 when nothing was taken that day, which the source may leave out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublishedRate {
    pub institution: Institution,
    pub product: BankProduct,
    pub cut_date: Date,
    pub rate: Option<Decimal>,
}

/// What a bank paid for a product on the day of a cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BankRate {
    pub institution: Institution,
    pub product: BankProduct,
    pub cut_date: Date,
    pub rate: AnnualRate,
}

/// A published rate that is not kept, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeftOutRate {
    pub institution: Institution,
    pub product: BankProduct,
    pub cut_date: Date,
    pub reason: LeftOut,
}

impl BankRate {
    /// Reads a published rate, of a cut from `from` to `to`; none when it is 0, which means that
    /// nothing was taken (R10). A cut after the run's day would stand as the bank's latest until
    /// the calendar reached it.
    pub fn read(
        published: &PublishedRate,
        from: Date,
        to: Date,
    ) -> Result<Option<Self>, LeftOutRate> {
        let &PublishedRate {
            institution,
            product,
            cut_date,
            rate,
        } = published;
        let left_out = |reason| LeftOutRate {
            institution,
            product,
            cut_date,
            reason,
        };
        if cut_date < from || cut_date > to {
            return Err(left_out(LeftOut::CutOutOfRange));
        }
        let rate = rate.ok_or_else(|| left_out(LeftOut::ValueMissing))?;
        if rate.is_zero() {
            return Ok(None);
        }
        let rate = AnnualRate::new(rate).map_err(|_| left_out(LeftOut::RateNotValid))?;
        Ok(Some(Self {
            institution,
            product,
            cut_date,
            rate,
        }))
    }
}

/// The days after which a cut is no longer shown: a rate that old would look like today's beside
/// the others (R10).
const SHOWN_FOR: Duration = Duration::days(30);

/// The oldest cut that is shown on `today`: 30 days before, included.
pub fn oldest_shown(today: Date) -> Date {
    today.saturating_sub(SHOWN_FOR)
}

/// What a bank pays: the latest cut of its savings and of its CDTs, each of its own day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstitutionRates {
    pub institution: Institution,
    pub savings: Option<SavingsRate>,
    pub cdt: Option<CdtRates>,
}

/// What the savings of a bank earned on the day of its cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SavingsRate {
    pub rate: AnnualRate,
    pub cut_date: Date,
}

/// What a bank paid for its CDTs on the day of a cut, the shortest term first; never empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CdtRates {
    pub cut_date: Date,
    pub terms: Vec<TermRate>,
}

/// What a bank paid for a CDT of a term.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TermRate {
    pub term: CdtTerm,
    pub rate: AnnualRate,
}

/// The rates of each bank together, in the order of the kernel's list; a bank with none is left
/// out. `latest` holds one cut of each bank and product, as `BankRateStore::latest` answers, in any
/// order.
pub fn by_institution(latest: &[BankRate]) -> Vec<InstitutionRates> {
    Institution::ALL
        .iter()
        .filter_map(|&institution| rates_of(institution, latest))
        .collect()
}

fn rates_of(institution: Institution, latest: &[BankRate]) -> Option<InstitutionRates> {
    let mut savings = None;
    let mut cdt: Option<CdtRates> = None;
    for bank in latest.iter().filter(|bank| bank.institution == institution) {
        let &BankRate { cut_date, rate, .. } = bank;
        match bank.product {
            BankProduct::Savings => savings = Some(SavingsRate { rate, cut_date }),
            BankProduct::Cdt(term) => cdt
                .get_or_insert_with(|| CdtRates {
                    cut_date,
                    terms: Vec::new(),
                })
                .terms
                .push(TermRate { term, rate }),
        }
    }
    if let Some(cdt) = &mut cdt {
        cdt.terms.sort_by_key(|of| of.term.min_days);
    }
    (savings.is_some() || cdt.is_some()).then_some(InstitutionRates {
        institution,
        savings,
        cdt,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use time::macros::date;

    use super::*;
    use crate::domain::rate::tests::decimal;
    use crate::testing::cdt;

    const CUT: Date = date!(2026 - 12 - 21);

    pub(crate) fn bank_rate(
        institution: Institution,
        product: BankProduct,
        cut_date: Date,
        rate: &str,
    ) -> BankRate {
        BankRate {
            institution,
            product,
            cut_date,
            rate: AnnualRate::new(decimal(rate)).unwrap(),
        }
    }

    #[test]
    fn the_terms_follow_one_another_without_the_account_40() {
        let accounts = CDT_TERMS.map(CdtTerm::account);
        assert_eq!(
            accounts,
            [10, 20, 30, 50, 60, 70, 80, 90, 100, 110, 120, 130, 140]
        );
        for pair in CDT_TERMS.windows(2) {
            let end = pair[0].max_days().unwrap();
            assert!(pair[0].min_days() <= end, "{pair:?}");
            // The gap is the account 40's, whose days the source does not say.
            let next = if pair[0].account() == 30 { 60 } else { end + 1 };
            assert_eq!(pair[1].min_days(), next, "{pair:?}");
        }
        assert_eq!(CDT_TERMS[0].min_days(), 30);
        assert_eq!(CDT_TERMS[12].max_days(), None);
    }

    /// So that a label, a number and its days never disagree.
    #[test]
    fn each_label_names_the_days_of_its_term() {
        for term in CDT_TERMS {
            let label = match (term.min_days(), term.max_days()) {
                (min, Some(max)) if min == max => format!("A {min} DIAS"),
                (min, Some(max)) => format!("ENTRE {min} Y {max} DIAS"),
                (min, None) => format!("SUPERIORES A {} DIAS", min - 1),
            };
            assert_eq!(term.label(), label);
        }
    }

    #[test]
    fn a_product_reads_back_from_its_code_and_its_shortest_term() {
        for product in CDT_TERMS
            .map(BankProduct::Cdt)
            .into_iter()
            .chain([BankProduct::Savings])
        {
            assert_eq!(
                BankProduct::from_code(product.code(), product.min_days()),
                Ok(product)
            );
        }
        assert_eq!(
            (BankProduct::Savings.code(), cdt(30).code()),
            ("savings", "cdt")
        );
        assert_eq!(BankProduct::Savings.min_days(), 0);
        assert_eq!(BankProduct::Savings.max_days(), None);
        assert_eq!(cdt(31).max_days(), Some(44));
        for (code, min_days) in [("savings", 30), ("cdt", 0), ("cdt", 46), ("loan", 30)] {
            assert_eq!(
                BankProduct::from_code(code, min_days),
                Err(UnknownBankProduct),
                "{code} {min_days}"
            );
        }
    }

    #[test]
    fn an_annual_rate_is_over_0_and_at_most_100() {
        for (given, kept) in [("0.005", "0.01"), ("9.5", "9.50"), ("100", "100.00")] {
            assert_eq!(
                AnnualRate::new(decimal(given)).unwrap().to_string(),
                kept,
                "{given}"
            );
        }
        for given in ["0", "0.004", "-1", "100.01", "2000"] {
            assert_eq!(
                AnnualRate::new(decimal(given)),
                Err(AnnualRateOutOfRange),
                "{given}"
            );
        }
    }

    #[test]
    fn a_published_rate_is_read_unless_nothing_was_taken() {
        let published = |cut_date, rate| PublishedRate {
            institution: Institution::Bbva,
            product: cdt(90),
            cut_date,
            rate: Some(decimal(rate)),
        };
        let from = date!(2026 - 12 - 13);
        let to = date!(2026 - 12 - 23);
        let read = |cut_date, rate| BankRate::read(&published(cut_date, rate), from, to);

        for cut_date in [from, CUT, to] {
            let kept = bank_rate(Institution::Bbva, cdt(90), cut_date, "9.25");
            assert_eq!(read(cut_date, "9.25"), Ok(Some(kept)));
        }
        assert_eq!(read(CUT, "0.00"), Ok(None));
        for (cut_date, rate, reason) in [
            (date!(2026 - 12 - 12), "9.25", LeftOut::CutOutOfRange),
            (date!(2026 - 12 - 24), "0", LeftOut::CutOutOfRange),
            (CUT, "-1", LeftOut::RateNotValid),
            (CUT, "925", LeftOut::RateNotValid),
        ] {
            let left_out = LeftOutRate {
                institution: Institution::Bbva,
                product: cdt(90),
                cut_date,
                reason,
            };
            assert_eq!(read(cut_date, rate), Err(left_out), "{cut_date} {rate}");
        }
        let valueless = PublishedRate {
            rate: None,
            ..published(CUT, "9.25")
        };
        let left_out = LeftOutRate {
            institution: Institution::Bbva,
            product: cdt(90),
            cut_date: CUT,
            reason: LeftOut::ValueMissing,
        };
        assert_eq!(BankRate::read(&valueless, from, to), Err(left_out));
    }

    #[test]
    fn a_cut_is_shown_for_thirty_days() {
        assert_eq!(oldest_shown(date!(2026 - 12 - 31)), date!(2026 - 12 - 01));
    }

    #[test]
    fn the_rates_of_each_bank_come_together_in_the_kernels_order() {
        let earlier = date!(2026 - 12 - 18);
        let savings = BankProduct::Savings;
        let latest = [
            bank_rate(Institution::Rappipay, savings, CUT, "8.5"),
            bank_rate(Institution::Bancolombia, cdt(180), earlier, "9.4"),
            bank_rate(Institution::Bancolombia, savings, CUT, "0.05"),
            bank_rate(Institution::Bancolombia, cdt(90), earlier, "9.1"),
            bank_rate(Institution::LuloBank, cdt(361), CUT, "10.5"),
        ];
        let rate = |text| AnnualRate::new(decimal(text)).unwrap();
        let term = |min_days, text| TermRate {
            term: CDT_TERMS
                .into_iter()
                .find(|term| term.min_days() == min_days)
                .unwrap(),
            rate: rate(text),
        };

        assert_eq!(
            by_institution(&latest),
            [
                InstitutionRates {
                    institution: Institution::Bancolombia,
                    savings: Some(SavingsRate {
                        rate: rate("0.05"),
                        cut_date: CUT
                    }),
                    cdt: Some(CdtRates {
                        cut_date: earlier,
                        terms: vec![term(90, "9.1"), term(180, "9.4")]
                    }),
                },
                InstitutionRates {
                    institution: Institution::LuloBank,
                    savings: None,
                    cdt: Some(CdtRates {
                        cut_date: CUT,
                        terms: vec![term(361, "10.5")]
                    }),
                },
                InstitutionRates {
                    institution: Institution::Rappipay,
                    savings: Some(SavingsRate {
                        rate: rate("8.5"),
                        cut_date: CUT
                    }),
                    cdt: None,
                },
            ]
        );
        assert_eq!(by_institution(&[]), []);
    }
}
