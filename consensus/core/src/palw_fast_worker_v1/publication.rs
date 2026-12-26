//! A read-only preview of the same native qualification and publication
//! receipts used by admission. It creates no freeze or acceptance authority.
use super::*;
use crate::{palw_state_v2::PalwChainStateV2, palw_tb1::fast_cycle_release as wire};

pub(super) fn disposition(
    native: &dyn ConsensusApi, state: &PalwChainStateV2, lease: &FastCycleLeaseReceipt,
    keys: &[[u8; 2592]; 4], local: usize,
    row: &CycleVssStateV1, round: Hash64, clock: ConsensusTimeMs, name: &str, payload: &[u8],
) -> io::Result<PacketDispositionV1> {
    let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
    let lease_id = lease.id();
    let Some(freeze) = state.fast_vss_freeze(round)? else { return Ok(PacketDispositionV1::Waiting) };
    let ready = row.ready().ok_or_else(|| invalid("publication lost original qualification"))?;
    let qualified = ready.rounds[freeze.purpose as usize];
    if qualified.round != round || freeze.cycle != row.id() || freeze.qual_root != qualified.qual_root {
        return Err(invalid("publication changes its original native purpose"));
    }
    // A retained accepted packet stays accepted even after the supporting
    // Original has been settled and the live publication window has closed.
    enum Phase { Short, Release, Certificate }
    let stable = state.fast_vss_short_freeze(round)?;
    let releases = state.fast_vss_releases(round)?;
    let certificate = state.fast_vss_certificate(round)?;
    let mut signers = vec![local];
    let phase = if payload.starts_with(wire::SHORT_TAG) {
        if wire::short_header(payload)? != (round, freeze.close.block, freeze.freeze) {
            return Err(invalid("short-freeze payload changes actual close"));
        }
        let mask = wire::verify_short(keys, payload)?;
        if let Some(prior) = &stable {
            // Several valid three-seat subsets authorize the same actual
            // freeze. Its native receipt, not one chosen byte subset, completes it.
            return Ok(PacketDispositionV1::Accepted { block: prior.accepted.block });
        }
        signers = (0..4).filter(|s| mask & (1 << s) != 0).collect();
        Phase::Short
    } else if payload.starts_with(wire::RELEASE_TAG) {
        let own = wire::verify_release(keys, &qualified, freeze.freeze, payload)?;
        if usize::from(own.holder) != local {
            return Err(invalid("share dispatcher is not its original holder"));
        }
        if let Some(prior) = releases.iter().find(|r| wire::decode_release(&r.payload).is_ok_and(|p| p.holder == own.holder)) {
            if prior.payload != payload { return Err(invalid("share conflicts with native accepted holder slot")); }
            return Ok(PacketDispositionV1::Accepted { block: prior.accepted.block });
        }
        Phase::Release
    } else if payload.starts_with(wire::CERTIFICATE_TAG) {
        let header = wire::certificate_header(payload)?;
        if let Some(prior) = &certificate {
            if header == (round, prior.close, prior.freeze,
                wire::ReconstructedCycleSeedV1 { release_root: prior.release_root, seed: prior.seed })
            { return Ok(PacketDispositionV1::Accepted { block: prior.accepted.block }); }
        }
        if releases.len() >= 3 {
            let packets: Vec<_> = releases.iter().map(|r| r.payload.as_slice()).collect();
            let recovered = wire::reconstruct(&qualified, freeze.freeze, &packets)?;
            let current = (round, freeze.close.block, freeze.freeze, recovered);
            if certificate.as_ref().is_some_and(|c| (c.round, c.close, c.freeze, c.release_root, c.seed)
                != (round, freeze.close.block, freeze.freeze, recovered.release_root, recovered.seed)) {
                return Err(invalid("certificate conflicts with native reconstructed seed"));
            }
            if header != current {
                // A reorg may leave a different three-seat subset selected.
                // Keep the old action immutable and never fund a different root.
                if releases.len() == 3 && (header.0, header.1, header.2, header.3.seed)
                    == (round, freeze.close.block, freeze.freeze, recovered.seed)
                    // Older journals have no holder-mask suffix. A different
                    // root can only retire their action, never authorize it.
                    && matches!(name, "certificate" | "certificate-012" | "certificate-013" | "certificate-023" | "certificate-123" | "certificate-4")
                    && name != wire::certificate_slot_name(&packets)?
                {
                    if name != "certificate-4" || certificate.is_some() || row.reclaimed_at.is_some() || lease.closed()
                        || fast_vss::publication_window(state, row, &freeze)?.expired(point.daa_score, clock)
                    {
                        return Ok(PacketDispositionV1::Expired);
                    }
                    return Ok(PacketDispositionV1::Waiting);
                }
                if wire::superseded_certificate(&qualified, freeze.close.block, freeze.freeze, &packets, payload)? {
                    return Ok(PacketDispositionV1::Expired);
                }
                return Err(invalid("certificate changes actual native share reconstruction"));
            }
        } else if certificate.is_some() {
            return Err(invalid("certificate conflicts with native reconstructed seed"));
        }
        Phase::Certificate
    } else {
        return Err(invalid("unknown normal cycle publication"));
    };
    // Accepted rows above are durable observations. A fourth share which
    // lost the race against a completed certificate can no longer be funded.
    if certificate.is_some() || row.reclaimed_at.is_some() || lease.closed() {
        return Ok(PacketDispositionV1::Expired);
    }
    let window = fast_vss::publication_window(state, row, &freeze)?;
    if window.expired(point.daa_score, clock) {
        return Ok(PacketDispositionV1::Expired);
    }
    let (left, right) = match phase {
        Phase::Short => (freeze.close.clock_ms, window.short_through),
        Phase::Release => (window.release_from, window.release_through),
        Phase::Certificate => {
            if releases.len() < 3 { return Ok(PacketDispositionV1::Waiting); }
            (window.certificate_from, window.through)
        }
    };
    if clock.0 > right {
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
