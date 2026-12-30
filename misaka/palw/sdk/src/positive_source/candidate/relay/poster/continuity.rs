//! The A account can advance between two selected receipts, but no J
//! payment writes it. Use the already opened block checkpoints. They do
//! not expose an intermediate state between two carriers in one block.
use super::*;
use kaspa_consensus_core::palw_positive_assignment_funds_v2::{
    AssignmentFundingProjectionV2 as Projection, assignment_tx_precedes_v2,
};
use misaka_palw_positive_contract::assignment::{AssignmentId, rows::AssignmentFundingRow};

// PositiveRowsV2::assignment already checks the row shape and the Open
// source. Also pin the last writer to the side of the cut being observed.
pub(in crate::positive_source::candidate::relay) fn visible(
    view: &PalwStateCarriageVerifiedV1,
    row: &AssignmentFundingRow,
) -> io::Result<()> {
    let point = view.state.last_point().ok_or_else(missing_history)?;
    let writer = row.last_settlement.map_or(row.funding_origin, |m| m.origin);
    let on_cut = if writer.accepting_block.0 == point.block.as_bytes() {
        writer.accepted_daa == point.daa_score && writer.accepted_blue_score == point.blue_score
    } else {
        writer.accepted_daa <= point.daa_score && writer.accepted_blue_score < point.blue_score
    };
    if point.block != view.parent
        || point.daa_score != view.parent_daa
        || writer.event_ordinal != 0
        || !on_cut
        || match row.last_settlement {
            Some(m) => !assignment_tx_precedes_v2(row.funding_origin, m.origin),
            None => !Projection::matches_poster_history_v2(row, row, None),
        }
    {
        return Err(unavailable());
    }
    Ok(())
}

#[inline(never)]
pub(super) fn read(view: &PalwStateCarriageVerifiedV1, id: AssignmentId) -> io::Result<Box<AssignmentFundingRow>> {
    let row = Box::new(PositiveRowsV2::new(&view.state).assignment(id).map_err(|_| unavailable())?.funding);
    visible(view, &row)?;
    Ok(row)
}

// On a concurrent A write the block endpoints cannot establish which
// intermediate A image the J debit observed. Do not certify that interval.
pub(super) fn across_join(old: &AssignmentFundingRow, new: &AssignmentFundingRow, at: AcceptedOrigin) -> io::Result<()> {
    let writer = old.last_settlement.map_or(old.funding_origin, |m| m.origin);
    if old != new || !writer.in_earlier_block_than(at) {
        return Err(unavailable());
    }
    Ok(())
}

// A progressed image must postdate the entire earlier observation, not
// just the most recent A transaction named by that observation.
pub(in crate::positive_source::candidate::relay) fn retained(
    old: &AssignmentFundingRow,
    at: AcceptedOrigin,
    new: &AssignmentFundingRow,
) -> io::Result<()> {
    if !Projection::retained_poster_history_v2(old, new)
        || (old != new && new.last_settlement.is_none_or(|m| !at.in_earlier_block_than(m.origin)))
    {
        return Err(unavailable());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use misaka_palw_positive_contract::{
        assignment::AssignmentFundingAuthorizationV2,
        identity::{Digest, principal},
        rows::{AcceptedMaterial, BalanceLeg},
    };

    fn mark(n: u8) -> AcceptedMaterial {
        AcceptedMaterial {
            origin: AcceptedOrigin {
                accepting_block: NativeHash64([n; 64]),
                carrier_block: NativeHash64([n + 10; 64]),
                carrier_transaction: NativeHash64([n + 20; 64]),
                accepted_tx_ordinal: 1,
                event_ordinal: 0,
                accepted_daa: 14,
                accepted_blue_score: u64::from(n),
            },
            digest: Digest([n + 30; 64]),
        }
    }

    fn refund() -> AssignmentFundingRow {
        let assignment = AssignmentId(Digest([7; 64]));
        let payer_key = [5; PUBKEY_BYTES];
        let intact = |n| BalanceLeg { initial: n, remaining: n, paid: 0, refunded: 0, burned: 0 };
        let at = mark(2);
        AssignmentFundingRow {
            assignment,
            authorization: AssignmentFundingAuthorizationV2 {
                assignment,
                payer: principal(&payer_key),
                quote: Digest([6; 64]),
                funding_output_index: 0,
                refund_payload: Digest(kaspa_hashes::blake2b_512_address_payload(&payer_key).as_bytes()),
                max_fee: 10,
                max_capital: 4,
                max_reward: 7,
                max_locked: 21,
                admission_expiry: 80,
            },
            payer_key,
            payer_signature: [1; SIGNATURE_BYTES],
            funding_origin: mark(1).origin,
            original_outpoint: NativeOutpoint { transaction: mark(1).origin.carrier_transaction, index: 0 },
            current_outpoint: Some(NativeOutpoint { transaction: at.origin.carrier_transaction, index: 1 }),
            initial_locked: 21,
            worker: BalanceLeg { refunded: 7, remaining: 0, ..intact(7) },
            fee: intact(10),
            capital: intact(4),
            surplus: intact(0),
            worker_reserve: 0,
            earned_service_due: 0,
            liability_floor: 4,
            reservation: mark(1),
            liability: mark(1),
            last_settlement: Some(at),
        }
    }

    #[test]
    fn personal_debit_does_not_reclassify_the_poster_refund_or_release_reserves() {
        let old = refund();
        let at = mark(4).origin;
        across_join(&old, &old, at).unwrap();
        retained(&old, at, &old).unwrap();
        let mut shifted = old.clone();
        shifted.worker.refunded -= 1;
        shifted.worker.paid += 1;
        let mut released = old.clone();
        released.liability_floor -= 1;
        let mut invented = old.clone();
        invented.earned_service_due += 1;
        for altered in [shifted, released, invented] {
            altered.validate_shape().unwrap();
            assert_eq!(old.remaining(), altered.remaining());
            assert!(across_join(&old, &altered, at).is_err());
            assert!(retained(&old, at, &altered).is_err());
        }
    }

    #[test]
    fn later_poster_debit_must_follow_the_observed_join_even_at_equal_daa() {
        let old = refund();
        let join = mark(4).origin;
        let next = |n| {
            let mut f = old.clone();
            f.fee.paid += 1;
            f.fee.remaining -= 1;
            f.current_outpoint = Some(NativeOutpoint { transaction: mark(n).origin.carrier_transaction, index: 1 });
            f.last_settlement = Some(mark(n));
            f
        };
        retained(&old, join, &next(5)).unwrap();
        assert!(retained(&old, join, &next(3)).is_err());
        assert!(retained(&old, join, &next(4)).is_err());
        assert!(across_join(&old, &next(5), join).is_err());
        let mut fork = next(5);
        fork.payer_signature[0] ^= 1;
        assert!(retained(&old, join, &fork).is_err());
    }
}
