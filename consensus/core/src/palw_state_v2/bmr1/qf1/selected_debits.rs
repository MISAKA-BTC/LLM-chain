//! Follow the same original role pointers as collect_roles. This is a
//! bounded lookup even when a claimant has a long history of other cases.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1 as Route;
use std::io;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "selected Court debit differs from the retained contract")
}

pub(in crate::palw_state_v2) fn first_court_debits(
    route: &Route,
    claim: Hash64,
    original: Hash64,
    decision_daa: u64,
) -> io::Result<Vec<(Hash64, Hash64, RecoveryReceipt)>> {
    let mut entries = Vec::with_capacity(2);
    for role in [MINER, PANEL] {
        let Some(bytes) = route.aux.get(&(TABLE, row(role, claim.as_byte_slice()))) else {
            if role == MINER {
                return Err(invalid());
            }
            continue;
        };
        let c: Contract = borsh::from_slice(bytes)?;
        let id = offence_id(claim, role, c);
        if c.block != original {
            return Err(invalid());
        }
        let Some(r) = recovery_from_route(route, id)? else {
            // The original collector cannot manufacture a liability past
            // the role's own deadline, even within a later public window.
            if decision_daa < c.deadline {
                return Err(invalid());
            }
            continue;
        };
        if (r.funding, r.lot, r.cap) != (c.bond, c.index, c.cap) || r.filing_daa >= c.deadline {
            return Err(invalid());
        }
        entries.push((id, c.operator, r));
    }
    Ok(entries)
}

pub(in crate::palw_state_v2) fn check_court_debit(
    state: &PalwChainStateV2,
    id: Hash64,
    owner: Hash64,
    daa: u64,
    r: &RecoveryReceipt,
    reserved: u64,
) -> Result<(), PalwStateV2Error> {
    let consumed = state.consumed_offence(&id).ok_or(INVALID)?;
    let lot = state.bmr1_lot_checked_v1(r.funding, r.lot)?.ok_or(INVALID)?;
    let pending = state.reward_pending(&id);
    if consumed.claim_id != r.claim
        || consumed.accused != r.funding.0
        || consumed.amount != r.cap
        || consumed.collected != r.principal_debit
        || consumed.accepted_daa != daa
        || lot.owner != owner
        || lot.sequence < r.opening_sequence
        || r.principal_debit > 0 && lot.sequence == r.opening_sequence
        || !matches!(
            (consumed.kind, lot.purpose),
            (PalwOffenceKindV1::ExecutorRefuted, Purpose::Mining)
                | (PalwOffenceKindV1::PanelFalseValidV2, Purpose::Panel | Purpose::GateC)
        )
        || pending.map_or(0, |p| p.amount) != reserved
        || pending.is_some_and(|p| p.amount == 0 || p.evidence_id != r.evidence)
    {
        return Err(INVALID);
    }
    accounting::check_disbursement(state, id, r.awarded, r.finder_output, None)
}
