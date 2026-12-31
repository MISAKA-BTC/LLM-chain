//! A read-only preview of the same native qualification and publication
//! receipts used by admission. It creates no freeze or acceptance authority.
use super::*;
use crate::{palw_state_v2::PalwChainStateV2, palw_tb1::fast_cycle_release as wire};

pub(super) fn disposition(
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    lease_id: Hash64,
    holder: Hash64,
    row: &CycleVssStateV1,
    round: Hash64,
    clock: ConsensusTimeMs,
    payload: &[u8],
) -> io::Result<PacketDispositionV1> {
    let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
    let lease = state.fast_cycle_lease(lease_id)?.ok_or_else(|| invalid("publication lost original lease"))?;
    let keys = fast_vss::role_keys(state, lease_id)?;
    let local = keys
        .iter()
        .position(|k| crate::mldsa87_primitives::mldsa87_key_id(k) == holder)
        .ok_or_else(|| invalid("publication dispatcher lacks original holder authority"))?;
    let Some(freeze) = state.fast_vss_freeze(round)? else { return Ok(PacketDispositionV1::Waiting) };
    let ready = row.ready().ok_or_else(|| invalid("publication lost original qualification"))?;
    let qualified = ready.rounds[freeze.purpose as usize];
    if qualified.round != round || freeze.cycle != row.id() || freeze.qual_root != qualified.qual_root {
        return Err(invalid("publication changes its original native purpose"));
    }
    let review = state.fast_vss_review_scope(row.id())?;
    let (short_through, from, release_through, certificate_from, through, deadline_daa) = if let Some(scope) = review {
        let b = scope.bounds().map_err(invalid)?;
        (
            b[6],
            b[6].checked_add(1).ok_or_else(|| invalid("review release overflow"))?,
            b[7],
            b[7].checked_add(1).ok_or_else(|| invalid("review certificate overflow"))?,
            b[8],
            scope.original_deadline_daa,
        )
    } else {
        let start = row.profile.cycle_start(row.plan.cycle_sequence).map_err(invalid)?;
        let (from, through) = if freeze.purpose == 0 {
            (start, start.checked_add(crate::palw_fast_final600::EXEC_RELEASE_END_MS))
        } else {
            (
                start.checked_add(crate::palw_fast_final600::ORIGINAL_WINDOW_MS[1]).ok_or_else(|| invalid("PANEL clock overflow"))?,
                start.checked_add(crate::palw_fast_final600::PANEL_READY_END_MS),
            )
        };
        let through = through.ok_or_else(|| invalid("publication clock overflow"))?;
        (through, from, through, from, through, lease.lease.original_service_until_exclusive_daa)
    };
    let stable = state.fast_vss_short_freeze(round)?;
    let releases = state.fast_vss_releases(round)?;
    let mut signers = vec![local];
    let (left, right) = if payload.starts_with(wire::SHORT_TAG) {
        if wire::short_header(payload)? != (round, freeze.close.block, freeze.freeze) {
            return Err(invalid("short-freeze payload changes actual close"));
        }
        let mask = wire::verify_short(&keys, payload)?;
        if let Some(prior) = &stable {
            // Several valid three-seat subsets authorize the same actual
            // freeze. Its native receipt, not one chosen byte subset, completes it.
            return Ok(PacketDispositionV1::Accepted { block: prior.accepted.block });
        }
        signers = (0..4).filter(|s| mask & (1 << s) != 0).collect();
        (freeze.close.clock_ms, short_through)
    } else if payload.starts_with(wire::RELEASE_TAG) {
        let own = wire::verify_release(&keys, &qualified, freeze.freeze, payload)?;
        if usize::from(own.holder) != local {
            return Err(invalid("share dispatcher is not its original holder"));
        }
        if let Some(prior) = releases.iter().find(|r| wire::decode_release(&r.payload).is_ok_and(|p| p.holder == own.holder)) {
            if prior.payload != payload {
                return Err(invalid("share conflicts with native accepted holder slot"));
            }
            return Ok(PacketDispositionV1::Accepted { block: prior.accepted.block });
        }
        (from, release_through)
    } else if payload.starts_with(wire::CERTIFICATE_TAG) {
        let header = wire::certificate_header(payload)?;
        if let Some(prior) = state.fast_vss_certificate(round)? {
            if header
                != (
                    round,
                    prior.close,
                    prior.freeze,
                    wire::ReconstructedCycleSeedV1 { release_root: prior.release_root, seed: prior.seed },
                )
            {
                return Err(invalid("certificate conflicts with native reconstructed seed"));
            }
            return Ok(PacketDispositionV1::Accepted { block: prior.accepted.block });
        }
        if releases.len() < 3 {
            return Ok(PacketDispositionV1::Waiting);
        }
        let packets: Vec<_> = releases.iter().map(|r| r.payload.as_slice()).collect();
        let recovered = wire::reconstruct(&qualified, freeze.freeze, &packets)?;
        if header != (round, freeze.close.block, freeze.freeze, recovered) {
            return Err(invalid("certificate changes actual native share reconstruction"));
        }
        (certificate_from, through)
    } else {
        return Err(invalid("unknown normal cycle publication"));
    };
    if row.reclaimed_at.is_some() || lease.closed() || clock.0 > right || point.daa_score >= deadline_daa {
        return Ok(PacketDispositionV1::Expired);
    }
    if clock.0 < left || point.blue_score < freeze.close.blue_score {
        return Ok(PacketDispositionV1::Waiting);
    }
    if !payload.starts_with(wire::SHORT_TAG) && stable.as_ref().is_none_or(|s| s.accepted.blue_score > point.blue_score) {
        return Ok(PacketDispositionV1::Waiting);
    }
    for signer in signers {
        if !state.fast_cycle_service_backed(lease_id, signer, clock, |o| native.get_virtual_utxo_entry(*o).map(|e| e.amount))? {
            return Ok(PacketDispositionV1::Waiting);
        }
    }
    Ok(PacketDispositionV1::Ready)
}
