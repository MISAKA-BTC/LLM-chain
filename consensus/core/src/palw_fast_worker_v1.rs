//! Bounded resident-worker views of actually accepted finite cycle duties.
//! Plans come from an accepted independent preparation or a legacy frozen queue. Local clocks,
//! proposed offers and a previous generation's Ready cannot create a plan.
pub mod final_gap;
pub mod lease_source;
pub mod minimal_review;
pub mod producer;
mod publication;

use crate::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    palw_fast_final600::{ConsensusTimeMs, ExecutionRoundRefV2, FastFinalProfileV1, PREPARED_CYCLES_AHEAD, cycle::CyclePlanV1},
    palw_state_v2::{
        PalwBlockContextV2,
        fast_cycle::FastCycleLeaseReceipt,
        fast_jobs::{AcceptedJobOfferV1, FrozenCycleQueueV1, inclusion_clock},
        fast_vss::{self, AcceptedCyclePacketV1, CycleVssStateV1},
    },
    palw_tb1::qualification::Tb1DealerEnd,
};
use std::io;

pub const MAX_DISCOVERED_LEASES: usize = 256;
pub const MAX_SNAPSHOT_BYTES: usize = 8 << 20;

pub struct RoundSnapshotV1 {
    pub round: ExecutionRoundRefV2,
    pub public: Vec<AcceptedCyclePacketV1>,
    pub ready: Vec<AcceptedCyclePacketV1>,
    pub ends: Option<[Option<Tb1DealerEnd>; 4]>,
    pub freeze: Option<fast_vss::FastRoundFreezeReceiptV1>,
    pub short_freeze: Option<fast_vss::FastPublicationPacketV1>,
    pub releases: Vec<fast_vss::FastPublicationPacketV1>,
    pub certificate: Option<fast_vss::FastCertificateReceiptV1>,
}
pub struct CycleSnapshotV1 {
    pub sequence: u64,
    pub review: Option<crate::palw_minimal_randomness_v1::ReviewRandomnessScopeV1>,
    pub phases_ms: [u64; 6],
    pub plan: Option<CyclePlanV1>,
    pub offers: Vec<AcceptedJobOfferV1>,
    pub queue: Option<FrozenCycleQueueV1>,
    pub accepted: Option<CycleVssStateV1>,
    pub rounds: Vec<RoundSnapshotV1>,
}
pub struct FastCycleSnapshotV1 {
    pub tip: Hash64,
    pub import_epoch: u64,
    pub point: PalwBlockContextV2,
    pub profile: FastFinalProfileV1,
    /// Parent-derived time that native validation will use for the next carrier.
    pub clock: ConsensusTimeMs,
    pub lease: FastCycleLeaseReceipt,
    pub holder_keys: [[u8; 2592]; 4],
    pub channel_commitments: [[Hash64; 2]; 4],
    pub key_blocks: [Hash64; 4],
    /// Current work, two preparations, and one prospective offer. The previous
    /// cycle remains visible for bounded in-flight recovery; it is not restarted.
    pub cycles: Vec<CycleSnapshotV1>,
}
fn invalid(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

pub fn current(native: &dyn ConsensusApi, tip: Hash64, epoch: u64) -> io::Result<()> {
    let (status, stable) = native.pruning_import_status().map_err(io::Error::other)?;
    if native.is_consensus_in_transitional_ibd_state()
        || native.get_sink() != tip
        || !stable
        || status.epoch != epoch
        || status.active.is_some()
        || status.utxos_started
        || status.utxos_imported
    {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(())
}

pub fn discover(native: &dyn ConsensusApi, tip: Hash64, epoch: u64) -> io::Result<Vec<FastCycleLeaseReceipt>> {
    current(native, tip, epoch)?;
    let mut result = None;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        if result.is_some() {
            return Err(invalid("cycle lease reader repeated selected callback"));
        }
        let rows = state.fast_cycle_leases()?;
        if rows.len() > MAX_DISCOVERED_LEASES {
            return Err(invalid("finite active lease limit exceeded"));
        }
        result = Some(rows);
        Ok(())
    })?;
    current(native, tip, epoch)?;
    result.ok_or_else(|| io::ErrorKind::WouldBlock.into())
}

pub fn read(
    native: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
    epoch: u64,
    lease_id: Hash64,
) -> io::Result<Option<FastCycleSnapshotV1>> {
    current(native, tip, epoch)?;
    let mut called = false;
    let mut result = None;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        if called {
            return Err(invalid("cycle snapshot repeated selected callback"));
        }
        called = true;
        let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
        if point.block != tip {
            return Err(invalid("cycle snapshot is not the exact selected state"));
        }
        let Some(profile) = params.palw_fast_final600_at(point.daa_score) else { return Ok(()) };
        let Some(lease) = state.fast_cycle_lease(lease_id)? else { return Ok(()) };
        if lease.closed() || lease.profile != profile {
            return Ok(());
        }
        let clock = inclusion_clock(params, native, state, &profile)?;
        let sequence = profile.cycle_at(clock).ok_or_else(|| invalid("cycle clock precedes adopted origin"))?;
        let last = sequence.checked_add(PREPARED_CYCLES_AHEAD + 1).ok_or_else(|| invalid("cycle lookahead overflow"))?;
        let holder_keys = fast_vss::role_keys(state, lease_id)?;
        let mut channel_commitments = [[Hash64::default(); 2]; 4];
        let mut key_blocks = [Hash64::default(); 4];
        for seat in 0..4 {
            let binding = state
                .tb1_common_duty_keys(lease.lease.role_assignment, seat as u8)?
                .ok_or_else(|| invalid("accepted lease lost original ROLE channel binding"))?;
            if binding.signing_key != holder_keys[seat] {
                return Err(invalid("cycle signer binding changed"));
            }
            channel_commitments[seat].copy_from_slice(&binding.channels[..2]);
            key_blocks[seat] = state
                .tb1_common_key_point(lease.lease.role_assignment, seat as u8)?
                .ok_or_else(|| invalid("accepted lease lost original key source block"))?
                .0;
        }
        let mut cycles = Vec::new();
        let mut bytes = 0usize;
        for sequence in sequence.saturating_sub(1)..=last {
            if !lease.lease.admits_sequence(sequence) {
                continue;
            }
            let phases_ms = lease.lease.phases.absolute(profile.cycle_start(sequence).map_err(invalid)?).map_err(invalid)?;
            let queue = state.fast_cycle_queue(lease_id, sequence)?;
            let offers = state.fast_cycle_collected_offers(lease_id, sequence)?;
            if offers.len() as u64 > profile.max_jobs_per_cycle {
                return Err(invalid("worker snapshot exceeds its signed slot bound"));
            }
            for offer in &offers {
                bytes = bytes.checked_add(borsh::to_vec(offer)?.len()).ok_or_else(|| invalid("cycle snapshot extent overflow"))?;
                if bytes > MAX_SNAPSHOT_BYTES {
                    return Err(invalid("cycle snapshot exceeds bounded retained bytes"));
                }
            }
            let planned = state.fast_vss_plan(lease_id, sequence)?;
            let accepted = state.fast_vss_cycle(fast_vss::cycle_id(lease_id, sequence))?;
            let mut rounds = Vec::new();
            if let Some((_, refs)) = &planned {
                for round in refs {
                    let public = state.fast_vss_packets(round.id(), false)?;
                    let ready = state.fast_vss_packets(round.id(), true)?;
                    for row in public.iter().chain(&ready) {
                        bytes = bytes.checked_add(row.payload.len()).ok_or_else(|| invalid("cycle snapshot extent overflow"))?;
                        if bytes > MAX_SNAPSHOT_BYTES {
                            return Err(invalid("cycle snapshot exceeds bounded retained bytes"));
                        }
                    }
                    let short_freeze = state.fast_vss_short_freeze(round.id())?;
                    let releases = state.fast_vss_releases(round.id())?;
                    for packet in short_freeze.iter().chain(releases.iter()) {
                        bytes = bytes.checked_add(packet.payload.len()).ok_or_else(|| invalid("cycle publication extent overflow"))?;
                        if bytes > MAX_SNAPSHOT_BYTES { return Err(invalid("cycle publication exceeds snapshot budget")); }
                    }
                    rounds.push(RoundSnapshotV1 { round: *round, public, ready, ends: state.fast_vss_dealer_ends(round.id())?,
                        freeze: state.fast_vss_freeze(round.id())?, short_freeze, releases, certificate: state.fast_vss_certificate(round.id())? });
                }
            } else if accepted.is_some() {
                return Err(invalid("accepted cycle lost its frozen native plan"));
            }
            cycles.push(CycleSnapshotV1 { sequence, review: None, phases_ms, plan: planned.map(|p| p.0), offers, queue, accepted, rounds });
        }
        for accepted in state.fast_vss_active()?.into_iter().filter(|r| r.plan.version == 2 && r.plan.lease == lease_id) {
            let scope = state.fast_vss_review_scope(accepted.id())?.ok_or_else(|| invalid("review snapshot lost native scope"))?;
            if clock.0 > scope.bounds().map_err(invalid)?[8] { continue }
            let mut rounds = Vec::new();
            for round in accepted.round_refs(state)? {
                let public = state.fast_vss_packets(round.id(), false)?;
                let ready = state.fast_vss_packets(round.id(), true)?;
                let short_freeze = state.fast_vss_short_freeze(round.id())?;
                let releases = state.fast_vss_releases(round.id())?;
                for payload in public.iter().chain(ready.iter()).map(|r| &r.payload)
                    .chain(short_freeze.iter().chain(releases.iter()).map(|r| &r.payload))
                {
                    bytes = bytes.checked_add(payload.len()).ok_or_else(|| invalid("review snapshot extent overflow"))?;
                    if bytes > MAX_SNAPSHOT_BYTES { return Err(invalid("review snapshot exceeds original resident budget")); }
                }
                rounds.push(RoundSnapshotV1 { round, public, ready, ends: state.fast_vss_dealer_ends(round.id())?,
                    freeze: state.fast_vss_freeze(round.id())?, short_freeze, releases, certificate: state.fast_vss_certificate(round.id())? });
            }
            let offer = state.fast_cycle_offer(scope.offer)?.ok_or_else(|| invalid("review snapshot lost original offer"))?;
            bytes = bytes.checked_add(borsh::to_vec(&offer)?.len()).ok_or_else(|| invalid("review offer extent overflow"))?;
            if bytes > MAX_SNAPSHOT_BYTES { return Err(invalid("review snapshot exceeds resident budget")); }
            cycles.push(CycleSnapshotV1 { sequence: accepted.plan.cycle_sequence, review: Some(scope),
                phases_ms: accepted.phase_bounds(state)?, plan: Some(accepted.plan), offers: vec![offer], queue: None,
                accepted: Some(accepted), rounds });
        }
        result = Some(FastCycleSnapshotV1 {
            tip,
            import_epoch: epoch,
            point: *point,
            profile,
            clock,
            lease,
            holder_keys,
            channel_commitments,
            key_blocks,
            cycles,
        });
        Ok(())
    })?;
    current(native, tip, epoch)?;
    if !called {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(result)
}

/// Ordinary resident preview of a retained VSS payload. A Ready result is only
/// permission to fund this exact bounded packet; it is never an acceptance receipt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PacketDispositionV1 {
    Waiting,
    Ready,
    Accepted { block: Hash64 },
    Expired,
}

pub fn packet_disposition(
    native: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
    epoch: u64,
    lease_id: Hash64,
    sequence: u64,
    round_id: Hash64,
    holder: Hash64,
    payload: &[u8],
) -> io::Result<PacketDispositionV1> {
    retained_packet_disposition(native, params, tip, epoch, lease_id, sequence, round_id, holder, "", payload)
}

/// A four-share extension can remain in the immutable outbox across a rollback.
/// Its name only restricts eligibility. Funding still revalidates the exact bytes.
pub fn retained_packet_disposition(
    native: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
    epoch: u64,
    lease_id: Hash64,
    sequence: u64,
    round_id: Hash64,
    holder: Hash64,
    name: &str,
    payload: &[u8],
) -> io::Result<PacketDispositionV1> {
    current(native, tip, epoch)?;
    let mut called = false;
    let mut result = PacketDispositionV1::Waiting;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        if called {
            return Err(invalid("cycle packet preview repeated native callback"));
        }
        called = true;
        let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
        if point.block != tip {
            return Err(invalid("cycle packet preview is not selected"));
        }
        let Some(lease) = state.fast_cycle_lease(lease_id)? else { return Ok(()) };
        let Some(profile) = params.palw_fast_final600_at(point.daa_score) else { return Ok(()) };
        if lease.profile != profile {
            return Err(invalid("packet changes its adopted profile"));
        }
        let clock = inclusion_clock(params, native, state, &profile)?;
        result = packet_at_parent(native, state, &lease, sequence, round_id, holder, clock, name, payload)?;
        Ok(())
    })?;
    current(native, tip, epoch)?;
    if !called {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(result)
}

/// Preview against one pinned parent. The public entry point above also guards
/// the selected tip and import epoch on both sides of the state callback.
pub(crate) fn packet_at_parent(
    native: &dyn ConsensusApi,
    state: &crate::palw_state_v2::PalwChainStateV2,
    lease: &FastCycleLeaseReceipt,
    sequence: u64,
    round_id: Hash64,
    holder: Hash64,
    clock: ConsensusTimeMs,
    name: &str,
    payload: &[u8],
) -> io::Result<PacketDispositionV1> {
    use crate::palw_tb1::fast_cycle_vss as crypto;
    let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
    let lease_id = lease.id();
    let Some((row, _)) = state.fast_vss_round(round_id)? else { return Ok(PacketDispositionV1::Waiting) };
    if row.plan.lease != lease_id || row.plan.cycle_sequence != sequence {
        return Err(invalid("packet changes frozen lease or full round"));
    }
    let phases = row.phase_bounds(state)?;
    // The signed worker policy names a P2PKH address. A lease's raw key ID
    // is a different identity and cannot substitute for this local mandate.
    let keys = fast_vss::role_keys(state, lease_id)?;
    let local = keys.iter().position(|key| kaspa_hashes::blake2b_512_address_payload(key) == holder)
        .ok_or_else(|| invalid("dispatcher lacks original holder address"))?;
    if !payload.starts_with(crypto::PUBLIC_TAG) && !payload.starts_with(crypto::READY_TAG) {
        return publication::disposition(native, state, lease, &keys, local, &row, round_id, clock, name, payload);
    }
    let (phase, sender, ready) = if payload.starts_with(crypto::PUBLIC_TAG) {
        let header = crypto::verify_public_signature(&keys, payload)?;
        if header.round != round_id || usize::from(header.slot.sender) != local {
            return Err(invalid("packet signature changes its frozen round or local authority"));
        }
        let accepted = state.fast_vss_packets(round_id, false)?;
        for prior in accepted {
            if prior.payload == payload {
                return Ok(PacketDispositionV1::Accepted { block: prior.accepted.block });
            }
            if crypto::inspect_public(&prior.payload)?.slot == header.slot {
                return Err(invalid("packet conflicts with the actual accepted VSS slot"));
            }
        }
        if row.cuts.get(header.slot.phase as usize).and_then(|cut| *cut).is_none_or(|cut| cut.block != header.preceding_cut) {
            return Ok(PacketDispositionV1::Waiting);
        }
        (header.slot.phase as usize, header.slot.sender as usize, false)
    } else {
        let header = crypto::inspect_ready(payload)?;
        if header.round != round_id || usize::from(header.holder) != local {
            return Err(invalid("Ready changes its frozen round or local authority"));
        }
        let accepted = state.fast_vss_packets(round_id, true)?;
        for prior in accepted {
            if prior.payload == payload {
                return Ok(PacketDispositionV1::Accepted { block: prior.accepted.block });
            }
            let old = crypto::inspect_ready(&prior.payload)?;
            if (old.dealer, old.holder) == (header.dealer, header.holder) {
                return Err(invalid("Ready conflicts with the actual accepted dealer/holder"));
            }
        }
        (3, header.holder as usize, true)
    };
    if phase > 3 || sender >= 4 {
        return Err(invalid("packet phase or signer out of range"));
    }
    if clock.0 > phases[phase + 2]
        || row.outcome.is_some()
        || row.reclaimed_at.is_some()
        || point.daa_score >= lease.lease.original_service_until_exclusive_daa
    {
        return Ok(PacketDispositionV1::Expired);
    }
    if clock.0 <= phases[phase + 1] || lease.closed() {
        return Ok(PacketDispositionV1::Waiting);
    }
    if !state.fast_cycle_service_backed(lease_id, sender, clock, |point| {
        native.get_virtual_utxo_entry(*point).map(|entry| entry.amount)
    })? {
        return Ok(PacketDispositionV1::Waiting);
    }
    if ready {
        let Some(ends) = state.fast_vss_dealer_ends(round_id)? else { return Ok(PacketDispositionV1::Waiting) };
        let next_blue = point.blue_score.checked_add(1).ok_or_else(|| invalid("packet preview blue overflow"))?;
        crypto::verify_ready(&keys, payload, round_id, &ends, next_blue)?;
    }
    Ok(PacketDispositionV1::Ready)
}
