//! Start review is independent of the availability of former operators.
//! Native verification, capacity checks and atomic consumption remain mandatory.

pub mod ledger;
pub mod succession;
pub use ledger::RestartWindows;

/// Never infer funding of the other seats from the one submitting the carrier.
pub fn all_seats_backed<E>(mut backed: impl FnMut(usize) -> Result<bool, E>) -> Result<bool, E> {
    for seat in 0..4 {
        if !backed(seat)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Future ruleset only. The commitment covers the old authority, unique ROLE
/// result, both openings, shared consumption key and all absolute bounds.
/// Bitmaps count distinct verified signers of that commitment. No RPC or wire
/// decoder may construct this input without native receipt authentication.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Contingency<Id> {
    pub commitment: Id,
    pub consumption_key: Id,
    pub certified_at: u64,
    pub predecessor_deadline: u64,
    pub normal_until: u64,
    pub from_daa: u64,
    pub until_daa: u64,
    pub predecessor_votes: u8,
    pub successor_consents: u8,
}

/// Intent survives a rollback of the on-chain consumption record.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Intent<Id> {
    Unknown,
    Empty,
    Pinned(Id),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Review {
    MissingOrConflicting,
    InvalidAuthorization,
    AlreadyStarted,
    NotYetOpen,
    Expired,
    CheckRemainingResources,
}

/// Read-only. Receipt and consumption lookup must come from one selected parent.
/// A successful review only advances to capacity, custody, fee and duty checks.
/// It never authorizes signing, reviving the old plan or reselecting the roster.
pub fn review_contingency<Id: Copy + Eq + Default>(
    selected: Option<Contingency<Id>>,
    consumption: Option<(Id, bool)>,
    journal: Intent<Id>,
    candidate_daa: u64,
) -> Review {
    let (Some(plan), Some((key, used))) = (selected, consumption) else {
        return Review::MissingOrConflicting;
    };
    if key != plan.consumption_key
        || key == Id::default()
        || plan.commitment == Id::default()
        || journal == Intent::Unknown
        || matches!(journal, Intent::Pinned(id) if id != plan.commitment)
    {
        return Review::MissingOrConflicting;
    }
    if used {
        return Review::AlreadyStarted;
    }
    if plan.predecessor_votes & !0b1111 != 0
        || plan.predecessor_votes.count_ones() < 3
        || plan.successor_consents != 0b1111
        || plan.certified_at >= plan.predecessor_deadline
        || plan.predecessor_deadline > plan.normal_until
        || plan.normal_until > plan.from_daa
        || plan.from_daa >= plan.until_daa
    {
        return Review::InvalidAuthorization;
    }
    if candidate_daa < plan.from_daa {
        return Review::NotYetOpen;
    }
    if candidate_daa >= plan.until_daa {
        return Review::Expired;
    }
    Review::CheckRemainingResources
}

#[cfg(test)]
mod tests {
    use super::*;
    fn plan() -> Contingency<u64> {
        Contingency {
            commitment: 1,
            consumption_key: 2,
            certified_at: 9,
            predecessor_deadline: 10,
            normal_until: 12,
            from_daa: 14,
            until_daa: 18,
            predecessor_votes: 0b1101,
            successor_consents: 0b1111,
        }
    }

    #[test]
    fn all_four_lots_required_and_reader_failure_propagates() {
        for missing in 0..4 {
            assert_eq!(all_seats_backed(|seat| Ok::<_, ()>(seat != missing)), Ok(false));
        }
        assert_eq!(all_seats_backed(|seat| if seat == 3 { Err("unavailable") } else { Ok(true) }), Err("unavailable"));
        assert_eq!(all_seats_backed(|_| Ok::<_, ()>(true)), Ok(true));
    }

    #[test]
    fn contingency_never_extends_old_or_own_deadlines() {
        for (daa, expected) in [
            (11, Review::NotYetOpen),
            (13, Review::NotYetOpen),
            (14, Review::CheckRemainingResources),
            (17, Review::CheckRemainingResources),
            (18, Review::Expired),
            (u64::MAX, Review::Expired),
        ] {
            assert_eq!(review_contingency(Some(plan()), Some((2, false)), Intent::Empty, daa), expected);
        }
    }

    #[test]
    fn no_unilateral_recovery_or_overlapping_windows() {
        for invalid in [
            Contingency { certified_at: 10, ..plan() },
            Contingency { predecessor_deadline: 13, ..plan() },
            Contingency { from_daa: 11, ..plan() },
            Contingency { from_daa: 18, ..plan() },
            Contingency { predecessor_votes: 0b0011, ..plan() },
            Contingency { predecessor_votes: 0b10011, ..plan() },
            Contingency { successor_consents: 0b1110, ..plan() },
        ] {
            assert_eq!(review_contingency(Some(invalid), Some((2, false)), Intent::Empty, 15), Review::InvalidAuthorization);
        }
    }

    #[test]
    fn reorg_can_only_recheck_the_pinned_plan_with_an_unused_shared_key() {
        let intent = Intent::Pinned(1);
        let unused = Some((2, false));
        assert_eq!(review_contingency(Some(plan()), Some((2, true)), intent, 15), Review::AlreadyStarted);
        for (receipt, key, journal) in [
            (None, unused, intent),
            (Some(plan()), None, intent),
            (Some(plan()), unused, Intent::Unknown),
            (Some(plan()), Some((3, false)), intent),
            (Some(Contingency { commitment: 3, ..plan() }), unused, intent),
        ] {
            assert_eq!(review_contingency(receipt, key, journal, 15), Review::MissingOrConflicting);
        }
        assert_eq!(review_contingency(Some(plan()), unused, intent, 15), Review::CheckRemainingResources);
    }
}
