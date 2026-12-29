//! RFC-0016 MDC-24 §3.4. Convert selected history into the two moving
//! windows. The caller authenticates the prefix, coverage, totals and rows
//! against the same parent and retains older spent identities externally.
//! No user-supplied opening or burn credit is accepted by a transaction.
use super::*;

pub const BASE_30_DAYS: u64 = 30_000_000 * 100_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Opening {
    pub cut_ms: u64,
    pub covered_from_ms: u64,
    pub issued_before_window: u64,
    pub issued_total: u64,
    pub reserved_window: u64,
    pub outstanding: u64,
    pub sources: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub enum PriorStatus {
    Issued { at_ms: u64 },
    Pending { deadline_ms: u64 },
    Forfeited,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriorSource {
    pub source: Source,
    pub amount: u64,
    pub reserved_ms: u64,
    pub status: PriorStatus,
}

impl Ledger {
    /// The new clock starts at zero. A predecessor may share the cut
    /// timestamp; its debit counts toward the rolling limit, not a new tick.
    pub fn from_selected_history(profile: Profile, opening: Opening, rows: &[PriorSource]) -> Result<Self, Refusal> {
        let cut = opening.cut_ms;
        if profile.base_30_days != BASE_30_DAYS
            || opening.covered_from_ms > cut.saturating_sub(WINDOW)
            || opening.sources > profile.max_records
            || rows.len() != opening.sources as usize
            || opening.issued_total.checked_add(opening.outstanding).is_none_or(|n| n > profile.supply_limit)
        {
            return Err(InvalidMarket);
        }
        let mut ledger = Self::genesis(profile)?;
        let recent = |at: u64| cut - at < WINDOW;
        let relative = |at: u64| -((cut - at) as i64); // only within WINDOW
        for &PriorSource { source, amount, reserved_ms, status } in rows {
            if amount == 0 || reserved_ms > cut || !ledger.works.insert(source.work) || !ledger.tickets.insert(source.ticket) {
                return Err(InvalidMarket);
            }
            if recent(reserved_ms) {
                ledger.reserved.add(relative(reserved_ms), amount, profile)?;
            }
            let (status, deadline) = match status {
                PriorStatus::Issued { at_ms } if (reserved_ms..=cut).contains(&at_ms) && recent(at_ms) => {
                    ledger.issued.add(relative(at_ms), amount, profile)?;
                    (Status::Issued, 0)
                }
                PriorStatus::Pending { deadline_ms } if deadline_ms >= cut => {
                    ledger.outstanding = ledger.outstanding.checked_add(amount).ok_or(Overflow)?;
                    (Status::Pending, deadline_ms - cut)
                }
                PriorStatus::Forfeited if recent(reserved_ms) => (Status::Forfeited, 0),
                _ => return Err(InvalidMarket),
            };
            let row = Obligation { source, amount, status, deadline, period: 0, base: amount, debits: vec![] };
            if ledger.obligations.insert(source.id, row).is_some() {
                return Err(InvalidMarket);
            }
        }
        if ledger.outstanding != opening.outstanding
            || ledger.reserved.total() != opening.reserved_window
            || opening.issued_before_window.checked_add(ledger.issued.total()) != Some(opening.issued_total)
        {
            return Err(InvalidMarket);
        }
        ledger.total_issued = opening.issued_total;
        Ok(ledger)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_cap_counts_same_clock_and_excludes_exact_left_endpoint() {
        let cap = 35_000_000 * 100_000_000;
        let profile = Profile { base_30_days: BASE_30_DAYS, supply_limit: u64::MAX, max_records: 8 };
        let cut = WINDOW + 1;
        let opening = Opening {
            cut_ms: cut,
            covered_from_ms: 1,
            issued_before_window: 0,
            issued_total: cap,
            reserved_window: cap,
            outstanding: 0,
            sources: 1,
        };
        let id = Hash64::from_u64_word(1);
        let source = Source { id, ticket: id, work: id, recipient: id };
        let row = PriorSource { source, amount: cap, reserved_ms: cut, status: PriorStatus::Issued { at_ms: cut } };
        let mut ledger = Ledger::from_selected_history(profile, opening, &[row]).unwrap();
        ledger.advance(WINDOW - 1).unwrap();
        assert_eq!(ledger.available(), 0);
        ledger.advance(WINDOW).unwrap();
        assert_eq!(ledger.available(), ledger.base());
        let over = Opening { issued_total: cap + 1, reserved_window: cap + 1, ..opening };
        assert!(Ledger::from_selected_history(profile, over, &[PriorSource { amount: cap + 1, ..row }]).is_err());
    }

    #[test]
    fn seven_day_issue_limit_holds_old_debt_until_exact_expiry_without_double_payment() {
        let profile = Profile { base_30_days: BASE_30_DAYS, supply_limit: u64::MAX, max_records: 8 };
        let cap = 3_500_000_000_000_000;
        let cut = 604_800_001;
        let opening = Opening {
            cut_ms: cut,
            covered_from_ms: 1,
            issued_before_window: 0,
            issued_total: cap,
            reserved_window: 0,
            outstanding: 1,
            sources: 2,
        };
        let source = |n| {
            let id = Hash64::from_u64_word(n);
            Source { id, ticket: id, work: id, recipient: id }
        };
        // Both reservations are already outside the window. Only the paid source
        // consumes issuance room, until exactly seven days after its payment.
        let rows = [
            PriorSource { source: source(1), amount: cap, reserved_ms: 1, status: PriorStatus::Issued { at_ms: cut } },
            PriorSource { source: source(2), amount: 1, reserved_ms: 1, status: PriorStatus::Pending { deadline_ms: cut + 604_800_000 } },
        ];
        let mut l = Ledger::from_selected_history(profile, opening, &rows).unwrap();
        l.advance(604_799_999).unwrap();
        let before = l.clone();
        assert_eq!(l.windows(), (0, cap));
        assert_eq!(l.issue(source(2)), Err(OutsideQuote));
        assert_eq!(l, before);
        l.advance(604_800_000).unwrap();
        assert_eq!(l.issue(source(2)), Ok(1));
        assert_eq!(l.windows(), (0, 1));
        assert_eq!(l.balances(), (0, cap + 1));
        assert_eq!(l.issue(source(2)), Err(OutsideQuote));
    }

    #[test]
    fn predecessor_windows_are_distinct_and_debt_survives_replay() {
        let profile = Profile { base_30_days: BASE_30_DAYS, supply_limit: 26, max_records: 8 };
        let opening = Opening {
            cut_ms: WINDOW + 1,
            covered_from_ms: 1,
            issued_before_window: 10,
            issued_total: 17,
            reserved_window: 9,
            outstanding: 9,
            sources: 2,
        };
        let source = |n| {
            let id = Hash64::from_u64_word(n);
            Source { id, ticket: id, work: id, recipient: id }
        };
        let rows = [
            PriorSource { source: source(1), amount: 7, reserved_ms: 1, status: PriorStatus::Issued { at_ms: 2 } },
            PriorSource { source: source(2), amount: 9, reserved_ms: 3, status: PriorStatus::Pending { deadline_ms: WINDOW + 2 } },
        ];
        let load = |header, rows: &[PriorSource]| Ledger::from_selected_history(profile, header, rows);
        assert!(load(Opening { covered_from_ms: 2, ..opening }, &rows).is_err());
        assert!(load(opening, &rows[..1]).is_err());
        assert!(load(Opening { issued_before_window: 11, ..opening }, &rows).is_err());
        let mut duplicate = rows;
        duplicate[1].source.ticket = rows[0].source.ticket;
        assert!(load(opening, &duplicate).is_err());
        let mut l = load(opening, &rows).unwrap();
        assert_eq!(l.windows(), (9, 7));
        assert_eq!(l.available(), 0);
        let raw = borsh::to_vec(&l).unwrap();
        l.advance(1).unwrap();
        assert_eq!(l.issue(source(2)), Ok(9));
        assert!(l.issue(source(2)).is_err());
        assert_eq!(l.windows(), (9, 9));
        assert_eq!(l.balances(), (0, 26));
        let mut branch: Ledger = borsh::from_slice(&raw).unwrap();
        branch.advance(2).unwrap();
        assert!(branch.issue(source(2)).is_err());
        branch.forfeit_expired(source(2)).unwrap();
        assert_eq!(branch.windows(), (0, 0));
        assert_eq!(branch.available(), 9);
    }
}
