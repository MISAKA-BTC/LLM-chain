use super::*;
use crate::{
    palw_fast_final600::cycle::CyclePlanV1,
    palw_state_v2::fast_vss::{self, CycleVssStateV1},
    palw_tb1::{fast_cycle_release as release, fast_cycle_vss as vss},
};

pub(super) fn purpose(rounds: [Hash64; 2], round: Hash64) -> io::Result<u8> {
    require(round != Hash64::default() && rounds[0] != rounds[1])?;
    rounds.iter().position(|r| *r == round).map(|index| index as u8).ok_or_else(invalid)
}

/// The queue cut and the PANEL freeze are automatic selected transitions.
/// Neither authorizes a synthetic lifecycle payload, heartbeat or empty slot.
pub(super) fn inspect(
    state: &PalwChainStateV2,
    params: &Params,
    lease: Hash64,
    sequence: u64,
    tx: &Transaction,
    program: Option<&Transaction>,
    txs: &[Transaction],
    daa: u64,
) -> io::Result<Original> {
    let duty = state.fast_cycle_lease(lease)?.ok_or_else(invalid)?;
    require(
        !duty.closed()
            && duty.lease.resident()
            && duty.lease.admits_sequence(sequence)
            && Some(duty.profile) == params.palw_fast_final600_at(daa)
            && daa < duty.lease.original_service_until_exclusive_daa,
    )?;
    let id = fast_vss::cycle_id(lease, sequence);
    let row = state.fast_vss_cycle(id)?.ok_or_else(invalid)?;
    require(
        row.reclaimed_at.is_none()
            && row.profile == duty.profile
            && row.plan == CyclePlanV1::independent(&duty.lease, sequence).map_err(io::Error::other)?,
    )?;
    let rounds = row.round_refs(state)?.map(|r| r.id());
    let raw = tx.payload.as_slice();
    if params.palw_tb1_carriage.is_some_and(|r| r.paid_transport()) {
        use crate::palw_fast_final600::offer;
        if let Some(owner) = paid::follow(state, txs, tx)? {
            let queue = state.fast_cycle_queue(lease, sequence)?.ok_or_else(invalid)?;
            require(row.ready().is_some() && owner.job.offer.lease == lease && owner.job.offer.cycle_sequence == sequence
                && queue.inner_offer_ids.as_slice() == [owner.job.id()]
                && state.fast_vss_certificate(rounds[0])?.is_some() && owner.claim != Hash64::default())?;
            if owner.kind != Kind::PaidFacts {
                require(state.fast_vss_certificate(rounds[1])?.is_some())?;
            }
            return Ok(Original::new(tx, owner.kind, rounds[1], owner.slot.as_byte_slice(), Some(1)));
        }
        if offer::is_payload(raw) {
            // Framing alone only routes the proposal. The native admission below
            // authenticates all three consents and checks the live reservations.
            let (body, _, _) = offer::authorization_frame(raw)?;
            require(body.version == 2 && body.lease == lease && body.cycle_sequence == sequence
                && row.ready().is_some() && state.fast_cycle_queue(lease, sequence)?.is_none()
                && state.fast_cycle_offer(body.id())?.is_none() && state.fast_vss_freeze(rounds[0])?.is_none())?;
            return Ok(Original::new(tx, Kind::PaidJob, rounds[0], &[], Some(0)));
        }
        if raw.starts_with(crate::palw_tb1::qf1_original_carrier::TAG) {
            require(row.ready().is_some() && state.fast_vss_certificate(rounds[0])?.is_some()
                && state.fast_vss_freeze(rounds[1])?.is_none())?;
            return Ok(Original::new(tx, Kind::PaidOriginal, rounds[0], &[], Some(0)));
        }
    }
    if raw.starts_with(vss::PUBLIC_TAG) {
        require(row.outcome.is_none())?;
        let h = vss::inspect_public(raw)?;
        let p = purpose(rounds, h.round)?;
        let slot = h.slot;
        // A cut may first be projected at candidate inclusion. The native
        // verifier checks that projection. Never select a different known cut.
        require(row.cuts[usize::from(slot.phase)].is_none_or(|cut| cut.block == h.preceding_cut))?;
        for old in state.fast_vss_packets(h.round, false)? {
            require(vss::inspect_public(&old.payload)?.slot != slot)?;
        }
        return Ok(Original::new(tx, Kind::Vss, h.round, &[slot.phase, slot.dealer, slot.sender, slot.destination], Some(p)));
    }
    if raw.starts_with(vss::READY_TAG) {
        require(row.outcome.is_none())?;
        let h = vss::inspect_ready(raw)?;
        let p = purpose(rounds, h.round)?;
        if let Some(ends) = state.fast_vss_dealer_ends(h.round)? {
            require(ends[usize::from(h.dealer)].is_some_and(|dealer| dealer.end == h.end))?;
        }
        for old in state.fast_vss_packets(h.round, true)? {
            let other = vss::inspect_ready(&old.payload)?;
            require((h.dealer, h.holder) != (other.dealer, other.holder))?;
        }
        return Ok(Original::new(tx, Kind::Ready, h.round, &[h.dealer, h.holder], Some(p)));
    }
    if raw.starts_with(execution::TAG) {
        let program = program.ok_or_else(invalid)?;
        require(row.ready().is_some() && state.fast_vss_freeze(rounds[0])?.is_none())?;
        let expected = execution::prepare(params, state, id, daa)?;
        let [disclosure] = expected.program_payloads.as_slice() else { return Err(invalid()) };
        require(expected.payload == tx.payload && *disclosure == program.payload)?;
        return Ok(Original::new(tx, Kind::ExecFreeze, rounds[0], &[], Some(0)));
    }
    publication(state, &row, rounds, tx)
}

fn publication(state: &PalwChainStateV2, row: &CycleVssStateV1, rounds: [Hash64; 2], tx: &Transaction) -> io::Result<Original> {
    let raw = tx.payload.as_slice();
    let (kind, round) = if raw.starts_with(release::SHORT_TAG) {
        (Kind::Short, release::short_header(raw)?.0)
    } else if raw.starts_with(release::RELEASE_TAG) {
        (Kind::Share, release::decode_release(raw)?.round)
    } else if raw.starts_with(release::CERTIFICATE_TAG) {
        (Kind::Certificate, release::certificate_header(raw)?.0)
    } else {
        return Err(invalid());
    };
    let p = purpose(rounds, round)?;
    let qualified = row.ready().ok_or_else(invalid)?.rounds[usize::from(p)];
    let frozen = state.fast_vss_freeze(round)?.ok_or_else(invalid)?;
    require(
        frozen.cycle == row.id()
            && frozen.purpose == p
            && frozen.qual_root == qualified.qual_root
            && state.fast_vss_certificate(round)?.is_none(),
    )?;
    let short = state.fast_vss_short_freeze(round)?;
    if kind == Kind::Short {
        require(short.is_none() && release::short_header(raw)? == (round, frozen.close.block, frozen.freeze))?;
        return Ok(Original::new(tx, kind, round, &[], Some(p)));
    }
    let cut = short.ok_or_else(invalid)?;
    require(cut.cycle == row.id() && release::short_header(&cut.payload)? == (round, frozen.close.block, frozen.freeze))?;
    let releases = state.fast_vss_releases(round)?;
    if kind == Kind::Share {
        let share = release::decode_release(raw)?;
        let message = release::release_message(&qualified, frozen.freeze, share.holder, &share.shares)?;
        require(raw[..raw.len() - MLDSA87_SIGNATURE_LEN] == message)?;
        for old in releases {
            require(release::decode_release(&old.payload)?.holder != share.holder)?;
        }
        return Ok(Original::new(tx, kind, round, &[share.holder], Some(p)));
    }
    let records: Vec<_> = releases.iter().map(|r| r.payload.as_slice()).collect();
    let result = release::reconstruct(&qualified, frozen.freeze, &records)?;
    require(release::certificate_header(raw)? == (round, frozen.close.block, frozen.freeze, result))?;
    Ok(Original::new(tx, kind, round, &[], Some(p)))
}

pub(super) fn wire_round(params: &Params, raw: &[u8]) -> io::Result<Hash64> {
    if raw.starts_with(vss::PUBLIC_TAG) {
        Ok(vss::inspect_public(raw)?.round)
    } else if raw.starts_with(vss::READY_TAG) {
        Ok(vss::inspect_ready(raw)?.round)
    } else if raw.starts_with(execution::TAG) {
        let profile = params.palw_fast_final600.ok_or_else(invalid)?;
        Ok(execution::ExecCloseV2::decode(raw, profile.max_jobs_per_cycle, profile.max_payload_bytes)?.round)
    } else if raw.starts_with(release::SHORT_TAG) {
        Ok(release::short_header(raw)?.0)
    } else if raw.starts_with(release::RELEASE_TAG) {
        Ok(release::decode_release(raw)?.round)
    } else {
        Ok(release::certificate_header(raw)?.0)
    }
}
