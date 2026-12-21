//! Restart authorization and its one-shot use are ordinary kernel rows.
//! Snapshot validation follows the retained certificate back to the ROLE
//! result and forward to the one accepted handover on this branch.
use super::*;
use crate::{
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_tb1::{
        common_keys::CommonDutyKeyBinding,
        common_role::handover::{
            authorization, generation,
            restart::ledger::{self, Record},
        },
        rebootstrap::RecoveryPurpose,
        vss_public::successor_ready::common_round_ref,
    },
};
use std::io;

impl PalwChainStateV2 {
    pub fn tb1_restart_record(&self, key: Hash64) -> io::Result<Option<Record>> {
        self.kernel_route()
            .and_then(|route| route.aux.get(&(TABLE, public_key(ledger::ROW, key))))
            .map(|bytes| borsh::from_slice(bytes))
            .transpose()
    }
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent TB1 restart receipt")
}

fn read<T: borsh::BorshDeserialize>(route: &PalwKernelRouteStateV1, tag: &[u8], id: Hash64) -> io::Result<T> {
    route.aux_row(TABLE, &public_key(tag, id)).ok_or_else(invalid)
}

pub(super) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    // A new successful decision carries its own opt-in marker. Check the
    // reverse edge as well so a missing row cannot downgrade a certified
    // generation to legacy semantics, even when Params have since changed.
    for ((_, key), raw) in route
        .aux
        .range((TABLE, generation::ROW.to_vec())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(generation::ROW))
    {
        let decision: generation::Decision = borsh::from_slice(raw)?;
        if !decision.restart_enabled() {
            continue;
        }
        let id = Hash64::from_bytes(key[generation::ROW.len()..].try_into().map_err(|_| invalid())?);
        let has_certificate = route.aux.contains_key(&(TABLE, public_key(COHORT_CERTIFICATE, id)));
        let has_authority = route.aux.contains_key(&(TABLE, public_key(authorization::AUTHORITY, id)));
        if has_authority != has_certificate {
            return Err(invalid());
        }
        if !has_certificate {
            let round = common_round_ref(id, RecoveryPurpose::Role);
            if route.aux.contains_key(&(TABLE, public_key(handover::RECORD, round))) {
                return Err(invalid());
            }
            continue;
        }
        let retained: Vec<u8> = read(route, COHORT_CERTIFICATE, id)?;
        let size = retained.len().checked_sub(authorization::CERTIFICATE_BYTES).ok_or_else(invalid)?;
        let signed: authorization::Statement = borsh::from_slice(&retained[..size])?;
        if signed.freeze != id || !route.aux.contains_key(&(TABLE, public_key(ledger::ROW, ledger::consumption_key(&signed)))) {
            return Err(invalid());
        }
    }
    for ((_, key), raw) in route
        .aux
        .range((TABLE, ledger::ROW.to_vec())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(ledger::ROW))
    {
        let row: Record = borsh::from_slice(raw)?;
        let retained: Vec<u8> = read(route, COHORT_CERTIFICATE, row.assignment)?;
        let (message, packet) = retained.split_at(retained.len().checked_sub(authorization::CERTIFICATE_BYTES).ok_or_else(invalid)?);
        let s: authorization::Statement = borsh::from_slice(message)?;
        let decision: generation::Decision = read(route, generation::ROW, row.assignment)?;
        let freeze: CommonRoleFreeze = read(route, COMMON_ROLE_FREEZE, s.role_round)?;
        let selected: CommonRoleAssignment = read(route, COMMON_ROLE_ASSIGNMENT, s.role_round)?;
        let predecessor: Hash64 = read(route, authorization::AUTHORITY, s.parent_assignment)?;
        let authority: Hash64 = read(route, authorization::AUTHORITY, row.assignment)?;
        let edge: [Hash64; 3] = read(route, authorization::SUCCESSOR, predecessor)?;
        if key != &public_key(ledger::ROW, ledger::consumption_key(&s))
            || predecessor != s.parent_authority
            || authority != row.authority
            || row.certified_block == Hash64::default()
            || edge != [row.assignment, authority, row.certified_block]
            || freeze.id() != row.assignment
            || selected.freeze != row.assignment
            || selected.round != s.role_round
            || freeze.round != s.role_round
            || s.role_round != common_round_ref(s.parent_assignment, RecoveryPurpose::Role)
            || freeze.terms.next_schedule != decision.rules
            || row.service_from != freeze.terms.service_from_daa
            || !row.matches_decision(&s, &decision, &selected)?
        {
            return Err(invalid());
        }
        let mut keys = [[0; 2592]; 4];
        for (i, key) in keys.iter_mut().enumerate() {
            let binding = |id| -> io::Result<CommonDutyKeyBinding> {
                route
                    .aux_row::<CommonDutyKeyBinding>(TABLE, &common_keys_row(id, i as u8))
                    .filter(|b| b.assignment == id && usize::from(b.seat) == i)
                    .ok_or_else(invalid)
            };
            let next = binding(row.assignment)?;
            if next.operator != selected.seats[i].operator
                || next.bond != selected.seats[i].bond
                || next.successor_key_commitment() != s.key_commitments[i]
            {
                return Err(invalid());
            }
            *key = binding(s.parent_assignment)?.signing_key;
        }
        let voters = s.verify_packet(decision.opening()?, &keys, packet)?;
        if row.voters != voters.into_iter().fold(0, |bits, seat| bits | (1 << seat)) {
            return Err(invalid());
        }
        let round = common_round_ref(row.assignment, RecoveryPurpose::Role);
        let started = route.aux.get(&(TABLE, public_key(handover::RECORD, round)));
        let empty = Record { consumed_block: Hash64::default(), consumed_at: 0, ..row };
        if let Some(bytes) = started {
            let receipt: handover::Handover = borsh::from_slice(bytes)?;
            if receipt.block != row.consumed_block
                || receipt.assignment != row.assignment
                || receipt.source_round != s.role_round
                || receipt.epoch_number != s.generation
                || receipt.opening.commitment() != s.schedule
                || !empty.allows(&s, row.consumed_at)?
                || empty.consume(receipt.block, row.consumed_at)? != row
            {
                return Err(invalid());
            }
        } else if row != empty || !row.allows(&s, row.service_from)? {
            return Err(invalid());
        }
    }
    Ok(())
}
