//! Bounded resident-worker views of actually accepted finite cycle duties.
//! Plans come from an accepted independent preparation or a legacy frozen queue. Local clocks,
//! proposed offers and a previous generation's Ready cannot create a plan.
pub mod final_gap;
pub mod lease_source;
pub mod minimal_review;
pub mod producer;
mod publication;
mod resident_read;
mod selected;
use resident_read::{Read, Scope, charge};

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
    selected::at_tip(native, tip, epoch, |state, _| {
        let rows = state.fast_cycle_leases()?;
        if rows.len() > MAX_DISCOVERED_LEASES {
            return Err(invalid("finite active lease limit exceeded"));
        }
        Ok(rows)
    })
}

pub fn read(
    native: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
    epoch: u64,
    lease_id: Hash64,
) -> io::Result<Option<FastCycleSnapshotV1>> {
    read_selected(native, params, tip, epoch, lease_id, Read::Full)
}

/// Scheduling only. Preparation packets are present during the original
/// packet phase, while publication retains the qualified dealer ends.
pub fn read_for_poll(
    native: &dyn ConsensusApi, params: &Params, tip: Hash64, epoch: u64, lease_id: Hash64,
) -> io::Result<Option<FastCycleSnapshotV1>> {
    read_selected(native, params, tip, epoch, lease_id, Read::Poll)
}

/// Private exchange and short-vote traffic only. Both purpose slots of
/// the original cycle retain their positions. Never use this projection
/// to generate public preparation packets or infer their absence.
pub fn read_for_route(
    native: &dyn ConsensusApi, params: &Params, tip: Hash64, epoch: u64, lease_id: Hash64,
    sequence: u64, slot: u8, round: Hash64,
) -> io::Result<Option<FastCycleSnapshotV1>> {
    read_selected(native, params, tip, epoch, lease_id, Read::Route { sequence, slot, round })
}

fn read_selected(
    native: &dyn ConsensusApi, params: &Params, tip: Hash64, epoch: u64, lease_id: Hash64, request: Read,
) -> io::Result<Option<FastCycleSnapshotV1>> {
    selected::at_tip(native, tip, epoch, |state, point| {
        let Some(profile) = params.palw_fast_final600_at(point.daa_score) else { return Ok(None) };
        let Some(lease) = state.fast_cycle_lease(lease_id)? else { return Ok(None) };
        if lease.closed() || lease.profile != profile {
            return Ok(None);
        }
        let Some(selection) = request.resolve(state, lease_id)? else { return Ok(None) };
        if selection != Scope::Full && point.daa_score >= lease.lease.original_service_until_exclusive_daa {
            return Ok(None);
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
            if !selection.original(sequence) || !lease.lease.admits_sequence(sequence) {
                continue;
            }
            let start = profile.cycle_start(sequence).map_err(invalid)?;
            let phases_ms = lease.lease.phases.absolute(start).map_err(invalid)?;
            let accepted = state.fast_vss_cycle(fast_vss::cycle_id(lease_id, sequence))?;
            let finished = accepted.as_ref().is_some_and(|row| row.reclaimed_at.is_some()
                || (row.outcome.is_some() && row.ready().is_none()));
            if !selection.live(clock.0, phases_ms[0], start.saturating_add(crate::palw_fast_final600::PANEL_READY_END_MS), finished) {
                continue;
            }
            let queue = state.fast_cycle_queue(lease_id, sequence)?;
            let offers = state.fast_cycle_collected_offers(lease_id, sequence)?;
            if offers.len() as u64 > profile.max_jobs_per_cycle {
                return Err(invalid("worker snapshot exceeds its signed slot bound"));
            }
            for offer in &offers {
                charge(&mut bytes, borsh::object_length(offer)?)?;
            }
            let planned = state.fast_vss_plan(lease_id, sequence)?;
            let rounds = if let Some((_, refs)) = &planned {
                selection.rounds(state, *refs, accepted.as_ref().is_some_and(|s| s.ready().is_some()), clock.0, phases_ms, &mut bytes)?
            } else if accepted.is_some() {
                return Err(invalid("accepted cycle lost its frozen native plan"));
            } else {
                Vec::new()
            };
            cycles.push(CycleSnapshotV1 { sequence, review: None, phases_ms, plan: planned.map(|p| p.0), offers, queue, accepted, rounds });
        }
        // Reviews can outlive the ordinary cycle lookback. Use the active
        // native set and the original review deadline, never the new roster.
        let active = if matches!(selection, Scope::Original(_)) { Vec::new() } else { state.fast_vss_active()? };
        if params.t13_market_1_at(point.daa_score) && !matches!(selection,Scope::Original(_)) {
            let market=state.fast_listing_active()?;
            // Fetch one full preparation page at a time. Private exchanges
            // and short release deadlines still circulate on every poll.
            let mut pages=market.iter().filter(|r| r.plan.lease==lease_id && r.outcome.is_none()
                && r.phase_bounds(state).is_ok_and(|bounds|clock.0>bounds[1] && clock.0<=bounds[5]))
                .map(|r|r.id()).collect::<Vec<_>>();
            pages.sort_unstable();
            let page=if pages.is_empty(){None}else{Some(pages[(point.blue_score%pages.len() as u64) as usize])};
            for accepted in market.into_iter().filter(|r|r.plan.lease==lease_id && selection.review(r.id())) {
                let refs=accepted.round_refs(state)?;
                let phases_ms=accepted.phase_bounds(state)?;
                if clock.0>=lease.lease.coverage_until_ms || clock.0<phases_ms[0]
                    || accepted.outcome.is_some() && accepted.ready().is_none() {continue;}
                // A successful preparation is quiescent until the selected
                // market fixes the consumer set. Never load whole old windows.
                if accepted.ready().is_some() {
                    let selected=crate::palw_state_v2::moe3_order::batch::venue::supply::candidate_clock(state,&profile,clock)?;
                    if selected.0>=refs[0].end_exclusive_ms
                        || clock.0>=refs[0].start_ms.saturating_add(crate::palw_fast_final600::PAYLOAD_EXPIRE_MS)
                        || !fast_vss::listing::has_publication(state,&refs,selected)? {continue;}
                }
                if accepted.outcome.is_none() && clock.0>phases_ms[1] && page!=Some(accepted.id()){continue}
                let rounds=selection.rounds(state,refs,accepted.ready().is_some(),clock.0,phases_ms,&mut bytes)?;
                cycles.push(CycleSnapshotV1{sequence:accepted.plan.cycle_sequence,review:None,phases_ms,plan:Some(accepted.plan),
                    offers:Vec::new(),queue:None,accepted:Some(accepted),rounds});
            }
        }
        for accepted in active.into_iter().filter(|r| r.plan.version == 2 && r.plan.lease == lease_id && selection.review(r.id())) {
            let scope = state.fast_vss_review_scope(accepted.id())?.ok_or_else(|| invalid("review snapshot lost native scope"))?;
            let bounds = scope.bounds().map_err(invalid)?;
            let finished = point.daa_score >= scope.original_deadline_daa || clock.0 >= scope.original_deadline_ms
                || (accepted.outcome.is_some() && accepted.ready().is_none());
            if clock.0 > bounds[8] || !selection.live(clock.0, bounds[0], bounds[8], finished) { continue }
            let phases_ms = accepted.phase_bounds(state)?;
            let rounds = selection.rounds(state, accepted.round_refs(state)?, accepted.ready().is_some(), clock.0, phases_ms, &mut bytes)?;
            let offer = state.fast_cycle_offer(scope.offer)?.ok_or_else(|| invalid("review snapshot lost original offer"))?;
            charge(&mut bytes, borsh::object_length(&offer)?)?;
            cycles.push(CycleSnapshotV1 { sequence: accepted.plan.cycle_sequence, review: Some(scope),
                phases_ms, plan: Some(accepted.plan), offers: vec![offer], queue: None, accepted: Some(accepted), rounds });
        }
        Ok(Some(FastCycleSnapshotV1 {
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
        }))
    })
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
    selected::at_tip(native, tip, epoch, |state, point| {
        let Some(lease) = state.fast_cycle_lease(lease_id)? else { return Ok(PacketDispositionV1::Waiting) };
        let Some(profile) = params.palw_fast_final600_at(point.daa_score) else { return Ok(PacketDispositionV1::Waiting) };
        if lease.profile != profile {
            return Err(invalid("packet changes its adopted profile"));
        }
        let clock = inclusion_clock(params, native, state, &profile)?;
        packet_at_parent(native, state, &lease, sequence, round_id, holder, clock, name, payload)
    })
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
