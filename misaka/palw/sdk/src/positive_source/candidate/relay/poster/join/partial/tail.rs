//! Fixed service ordinals are shared across A and every personal J.
//! Preserve the adjacent payment and its once marker across the actual
//! debit. A second output in one carrier has no separate pre-state.
use super::*;
use kaspa_consensus_core::{
    palw_positive_rows_v2::restore::PositiveAuxRowsV2, palw_settlement_once_v1::PALW_SETTLEMENT_ONCE_TABLE_V1,
};

pub(super) fn check(prior: &AssignmentSettlementRow, next: &AssignmentSettlementRow) -> io::Result<()> {
    if prior.recipient != next.recipient || prior.once.origin != prior.origin || !assignment_payment_follows_v2(prior, next) {
        return Err(missing());
    }
    Ok(())
}

fn images(
    cut: &PositiveAuxRowsV2,
    selected: &PositiveAuxRowsV2,
    line: (u8, Vec<u8>),
    prior: &AssignmentSettlementRow,
    first: &AssignmentSettlementRow,
    posted: bool,
) -> io::Result<()> {
    check(prior, first)?;
    if prior.origin == first.origin {
        return Err(missing());
    }
    // A checkpoint is block-wide. An earlier transaction in the same
    // accepting block is absent at its parent and present at its child.
    let present = posted || prior.origin.accepting_block != first.origin.accepting_block;
    let once = (PALW_SETTLEMENT_ONCE_TABLE_V1, prior.once.digest.0.to_vec());
    for key in [line, once] {
        let original = selected.get(&key).ok_or_else(missing)?;
        if cut.get(&key) != present.then_some(original) {
            return Err(missing());
        }
    }
    Ok(())
}

pub(in super::super) fn retained(
    view: &PalwStateCarriageVerifiedV1,
    latest: &PalwStateCarriageVerifiedV1,
    group: &[AssignmentSettlementRow],
    posted: bool,
) -> io::Result<()> {
    let first = group.first().ok_or_else(missing)?;
    let Some(ordinal) = first.ordinal.checked_sub(1) else { return Ok(()) };
    let key = NativeRowKey::AssignmentSettlement { assignment: first.assignment, leg: first.leg, party: first.party, ordinal };
    let Some(NativeRowBody::AssignmentSettlement(prior)) =
        PositiveRowsV2::new(&latest.state).read(key).map_err(|_| missing())?.map(|r| r.body)
    else {
        return Err(missing());
    };
    let cut = &view.state.kernel_route_state_v1().ok_or_else(missing)?.aux;
    let selected = &latest.state.kernel_route_state_v1().ok_or_else(missing)?.aux;
    images(cut, selected, (KERNEL_AUX_TABLE, key.encode()), &prior, first, posted)
}

#[test]
fn shared_service_tail_preserves_the_prior_account_and_once_across_ordinal_rollover() {
    let at = |n: u8| AcceptedOrigin {
        carrier_block: NativeHash64([n; 64]),
        accepting_block: NativeHash64([n; 64]),
        carrier_transaction: NativeHash64([n; 64]),
        accepted_tx_ordinal: u32::from(n),
        event_ordinal: 0,
        accepted_daa: 9,
        accepted_blue_score: u64::from(n),
    };
    let coin = |n| NativeOutpoint { transaction: NativeHash64([n; 64]), index: 1 };
    let material = |n| AcceptedMaterial { origin: at(n), digest: Digest([n; 64]) };
    let mut prior = AssignmentSettlementRow {
        assignment: AssignmentId(Digest([3; 64])),
        funding: AssignmentSettlementFundingV2::Poster,
        leg: AssignmentSettlementLegV2::ServiceFee,
        party: principal(&[7; PUBKEY_BYTES]),
        ordinal: 255,
        debit: coin(1),
        recipient: Digest([8; 64]),
        amount: 2,
        receipt: material(1),
        once: material(4),
        origin: at(4),
    };
    let first = AssignmentSettlementRow {
        ordinal: 256,
        funding: AssignmentSettlementFundingV2::Prover(coin(9)),
        debit: coin(2),
        origin: at(5),
        once: material(5),
        receipt: material(2),
        ..prior
    };
    let line = (KERNEL_AUX_TABLE, vec![1]);
    let once = (PALW_SETTLEMENT_ONCE_TABLE_V1, prior.once.digest.0.to_vec());
    let selected = PositiveAuxRowsV2::from([(line.clone(), vec![2]), (once.clone(), vec![3])]);
    let verify = |aux: &PositiveAuxRowsV2, prev: &AssignmentSettlementRow, posted: bool| {
        images(aux, &selected, line.clone(), prev, &first, posted)
    };
    for posted in [false, true] {
        verify(&selected, &prior, posted).unwrap();
        for key in [&line, &once] {
            let mut changed = selected.clone();
            changed.remove(key);
            assert!(verify(&changed, &prior, posted).is_err());
            changed.insert(key.clone(), vec![4]);
            assert!(verify(&changed, &prior, posted).is_err());
        }
        assert!(verify(&selected, &AssignmentSettlementRow { recipient: Digest([9; 64]), ..prior }, posted).is_err());
    }
    prior.origin.accepting_block = first.origin.accepting_block;
    prior.origin.accepted_blue_score = first.origin.accepted_blue_score;
    prior.once.origin = prior.origin;
    verify(&PositiveAuxRowsV2::new(), &prior, false).unwrap();
    assert!(verify(&selected, &prior, false).is_err());
    verify(&selected, &prior, true).unwrap();
}
