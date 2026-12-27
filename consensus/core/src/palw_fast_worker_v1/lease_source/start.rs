//! The finite authority and the historical certificate are separate inputs.
//! The current tip can veto a grant but must not move its signed interval.
use super::*;
use crate::palw_tb1::stage_capacity::TESTNET12_INITIAL_POLICY;

/// Lower bound for an automatic V4 grant, including the first generation
/// explicitly named by a newly installed policy. The caller authenticates B
/// and validates the active leases against its profile. Closed grants have
/// already passed the separately signed coverage horizon at B.
///
/// V1/V2 do not impose generation order. Keep them in the snapshot for the
/// exact interval conflict check rather than jumping over unrelated duties.
pub fn certified_start_floor(source: &CycleLeaseSourceFactsV1, leases: &[CycleLeaseV1]) -> io::Result<u64> {
    if source.role_epoch == 0
        || source.role_assignment == Hash64::default()
        || source.source_anchor == Hash64::default()
        || leases.len() > usize::from(TESTNET12_INITIAL_POLICY.max_open_assignments)
    {
        return Err(invalid("invalid certified source or oversized lease index"));
    }
    let mut first = source
        .source_cycle_sequence
        .checked_add(PREPARED_CYCLES_AHEAD + 2)
        .ok_or_else(|| invalid("certified preparation lead overflows"))?;
    for (index, prior) in leases.iter().enumerate() {
        if prior.first_sequence >= prior.end_sequence_exclusive
            || (prior.version != 1 && !prior.independent())
            || leases[..index]
                .iter()
                .any(|other| prior.network != other.network || prior.profile != other.profile || prior.conflicts(other))
        {
            return Err(invalid("inconsistent certificate lease index"));
        }
        if !prior.resident() {
            continue;
        }
        // B itself cannot already contain a grant based on B. Neither a
        // future epoch nor a recycled assignment may act as its predecessor.
        if prior.role_epoch == 0 || prior.role_epoch >= source.role_epoch || prior.role_assignment == source.role_assignment {
            return Err(invalid("certified source does not follow the prior resident assignment"));
        }
        first = first.max(prior.end_sequence_exclusive);
    }
    if first == u64::MAX {
        return Err(invalid("certified interval cannot have an exclusive end"));
    }
    Ok(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (CycleLeaseSourceFactsV1, CycleLeaseV1) {
        let mut lease = crate::palw_state_v2::fast_cycle::tests::fixture().2.receipt().lease;
        lease.version = CycleLeaseV1::RESIDENT;
        lease.first_sequence = 100;
        lease.end_sequence_exclusive = 120;
        lease.seal_intents();
        let facts = CycleLeaseSourceFactsV1 {
            source_anchor: Hash64::from_u64_word(802),
            source_daa_score: 130,
            source_cycle_sequence: 100,
            role_assignment: Hash64::from_u64_word(803),
            role_epoch: lease.role_epoch + 1,
            operational_keys: lease.operational_keys,
            original_service_until_exclusive_daa: 200,
            original_evidence_until_exclusive_daa: 300,
        };
        (facts, lease)
    }

    #[test]
    fn adjacent_start_is_independent_of_lease_key_order() {
        let (source, prior) = fixture();
        let mut earlier =
            CycleLeaseV1 { first_sequence: 80, end_sequence_exclusive: 100, version: CycleLeaseV1::CERTIFIED_SUCCESSOR, ..prior };
        earlier.seal_intents();
        assert_eq!(certified_start_floor(&source, &[]).unwrap(), 104);
        assert_eq!(certified_start_floor(&source, &[earlier]).unwrap(), 104);
        for rows in [[prior, earlier], [earlier, prior]] {
            let first = certified_start_floor(&source, &rows).unwrap();
            assert_eq!(first, prior.end_sequence_exclusive);
            let next = CycleLeaseV1 {
                version: CycleLeaseV1::CERTIFIED_SUCCESSOR,
                role_assignment: source.role_assignment,
                role_epoch: source.role_epoch,
                first_sequence: first,
                end_sequence_exclusive: first + 1,
                ..prior
            };
            assert!(!next.conflicts(&prior));
            assert!(CycleLeaseV1 { first_sequence: first - 1, ..next }.conflicts(&prior));
        }
    }

    #[test]
    fn legacy_future_interval_does_not_push_a_disjoint_grant_forward() {
        let (source, prior) = fixture();
        for version in [1, CycleLeaseV1::INDEPENDENT] {
            let legacy = CycleLeaseV1 { version, first_sequence: 180, end_sequence_exclusive: 200, ..prior };
            assert_eq!(certified_start_floor(&source, &[legacy, prior]).unwrap(), 120);
        }
    }

    #[test]
    fn impossible_or_ambiguous_certificate_is_not_turned_into_authority() {
        let (mut source, prior) = fixture();
        for invalid_prior in [
            CycleLeaseV1 { role_assignment: source.role_assignment, ..prior },
            CycleLeaseV1 { role_epoch: source.role_epoch, ..prior },
            CycleLeaseV1 { role_epoch: source.role_epoch + 1, ..prior },
            CycleLeaseV1 { end_sequence_exclusive: u64::MAX, ..prior },
            CycleLeaseV1 { end_sequence_exclusive: prior.first_sequence, ..prior },
        ] {
            assert!(certified_start_floor(&source, &[invalid_prior]).is_err());
        }
        assert!(certified_start_floor(&source, &[prior, prior]).is_err());
        source.source_cycle_sequence = u64::MAX - 3;
        assert!(certified_start_floor(&source, &[]).is_err());
    }
}
