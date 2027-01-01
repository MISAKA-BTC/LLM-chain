//! W13 routing only. The issuer also runs the native review / supply / Final
//! transition with the same parent UTXOs and the actual marker before signing.
use super::*;
use crate::{
    palw_minimal_review_v1::{self as review, ReviewRoleV1, miner},
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_state_v2::fast_jobs::AcceptedJobOfferV1,
    palw_tb1::{panel_material as material, qf1_work_carrier as work},
};

pub(super) fn enrollment(params: &Params, raw: &[u8]) -> bool {
    params.palw_tb1_carriage.is_some_and(|r| r.paid_transport()) && raw.starts_with(review::operator::TAG)
}

pub(crate) struct Follow {
    pub kind: Kind,
    pub job: AcceptedJobOfferV1,
    pub claim: Hash64,
    pub deadline_ms: u64,
    pub deadline_daa: u64,
    pub slot: Hash64,
}

pub(super) fn leader(txs: &[Transaction]) -> io::Result<Option<&Transaction>> {
    let Some(tx) =
        txs.iter().find(|t| t.payload.as_slice() == work::FINAL_TAG || t.payload.starts_with(material::PUBLIC_END_REQUEST_TAG))
    else {
        return Ok(None);
    };
    let reference = reference(txs)?;
    if tx.payload.as_slice() == work::FINAL_TAG {
        require(txs.len() == 3 && txs.iter().filter(|t| t.payload.as_slice() == work::FINAL_TAG).count() == 1)?;
        work::work_disclosure(txs).map_err(|_| invalid())?;
    } else {
        require(
            txs.len() == 2
                && tx.payload.len() > 83
                && tx.payload.get(8..72) == Some(reference.claim.as_byte_slice())
                && tx.payload.get(72..74) == Some(&[0x83, 1]),
        )?;
    }
    Ok(Some(tx))
}

fn reference(txs: &[Transaction]) -> io::Result<Moe2AwardReference> {
    let reference = Moe2AwardReference::from_transactions(txs).map_err(|_| invalid())?;
    require(txs.iter().any(|t| t.payload.as_slice() == reference.encode()))?;
    Ok(reference)
}

pub(crate) fn follow(state: &PalwChainStateV2, txs: &[Transaction], tx: &Transaction) -> io::Result<Option<Follow>> {
    let raw = tx.payload.as_slice();
    let mut slot = Hash64::default();
    let (kind, claim) = if raw.starts_with(miner::MINER_ADMISSION_TAG) {
        (Kind::PaidFacts, miner::MinimalMinerAdmissionV1::claim_hint(raw)?)
    } else if raw.starts_with(review::APPROVAL_TAG) {
        let (body, _) = review::decode_approval(raw)?;
        let kind = match body.role {
            ReviewRoleV1::G14 => Kind::PaidG14,
            ReviewRoleV1::GateC => Kind::MinimalSecond,
        };
        (kind, body.claim)
    } else if raw == work::FINAL_TAG || raw.starts_with(material::PUBLIC_END_REQUEST_TAG) {
        require(leader(txs)?.is_some_and(|item| item.id() == tx.id()))?;
        let r = reference(txs)?;
        if raw == work::FINAL_TAG {
            (Kind::PaidFinal, r.claim)
        } else {
            require(raw.get(8..72) == Some(r.claim.as_byte_slice()) && raw.len() > 83)?;
            let coordinate = state
                .minimal_supply_probe_coordinates(r.claim)?
                .into_iter()
                .find(|pos| pos.tile.is_none() && pos.supplied_packet(r.claim, &raw[83..]).as_deref() == Some(raw))
                .ok_or_else(invalid)?;
            slot = coordinate.key(r.claim);
            (Kind::PaidSupply, r.claim)
        }
    } else {
        return Ok(None);
    };
    let job = state.minimal_review_original_offer(claim)?.ok_or_else(invalid)?;
    let terms = job.offer.review.as_ref().ok_or_else(invalid)?;
    let snapshot = state.minimal_review_candidate_snapshot(terms.candidate_snapshot)?.ok_or_else(invalid)?;
    // On the immediate accepting edge only the signed Miner facts may
    // accompany the debit. This is a routing hint. Admission reopens the
    // signed parent transaction and the actual fold must contain payment.
    let paid = state.fast_job_original_payment_matches(job.id(), claim)? && state.fast_final_original_paid(claim)?;
    if !paid {
        require(kind == Kind::PaidFacts && state.pending_facts_source(job.id(), claim)?.is_some())?;
    }
    require(
        job.offer.version == 2
            && snapshot.lease == job.offer.lease
            && snapshot.job_scope == job.offer.job.id()
            && snapshot.profile == job.offer.profile
            && state.minimal_native_final_receipt(claim)?.is_none(),
    )?;
    let mut deadline_ms = snapshot.original_deadline_ms;
    let mut deadline_daa = snapshot.original_deadline_daa.min(job.offer.job.deadline_exclusive_daa);
    match kind {
        Kind::PaidFacts => require(state.minimal_review_candidate_set(claim)?.is_none())?,
        Kind::PaidG14 | Kind::MinimalSecond => {
            let (body, _) = review::decode_approval(raw)?;
            let (allocation, start) = state.minimal_review_allocation_with_clock(claim, body.role)?.ok_or_else(invalid)?;
            require(body.allocation == allocation.id() && state.minimal_review_signed_approval(claim, body.role)?.is_none())?;
            // This only follows the explicit Minimal contract's selected
            // assignment. A standard G14 Claim never acquires a second duty.
            deadline_ms =
                crate::palw_state_v2::minimal_review::full_response_end(start, snapshot.policy.response_timeout_ms, deadline_ms)
                    .ok_or_else(invalid)?;
        }
        Kind::PaidSupply | Kind::PaidFinal => {
            let r = reference(txs)?;
            require(state.verified_minimal_approval(claim)?.is_some())?;
            let source = state.gc2_original_source(claim)?.ok_or_else(invalid)?;
            require(source.work.execution_anchor == r.close)?;
            if kind == Kind::PaidSupply {
                deadline_ms = deadline_ms.min(state.minimal_startup_deadline(claim)?.ok_or_else(invalid)?);
                deadline_daa = deadline_daa.min(state.qf1_hard_end(claim).ok_or_else(invalid)?);
            } else {
                let live = r.parent_reservation(state, state.last_point().ok_or_else(invalid)?.daa_score).map_err(|_| invalid())?;
                deadline_daa = deadline_daa.min(live.origin.moe2_exec_expiry().ok_or_else(invalid)?);
            }
        }
        _ => return Err(invalid()),
    }
    Ok(Some(Follow { kind, job, claim, deadline_ms, deadline_daa, slot }))
}

/// Reconstruct the native identity only for a restored, accepted carrier.
/// Transaction ids alone cannot distinguish the two Minimal replay roles.
pub fn accepted_subject(purpose: carriage::Purpose, txs: &[Transaction]) -> io::Result<Option<(Hash64, Option<Hash64>)>> {
    use carriage::Purpose::*;
    let [tx] = txs else {
        return match purpose {
            PaidSupply | PaidFinal => {
                let leader = leader(txs)?.ok_or_else(invalid)?;
                require((leader.payload.as_slice() == work::FINAL_TAG) == (purpose == PaidFinal))?;
                Ok(Some((reference(txs)?.claim, None)))
            }
            PaidG14 | MinimalSecond | PaidFacts => Err(invalid()),
            _ => Ok(None),
        };
    };
    match purpose {
        PaidFacts => Ok(Some((miner::MinimalMinerAdmissionV1::claim_hint(&tx.payload)?, None))),
        PaidG14 | MinimalSecond => {
            let (body, _) = review::decode_approval(&tx.payload)?;
            require((body.role == ReviewRoleV1::G14) == (purpose == PaidG14))?;
            Ok(Some((body.claim, Some(body.id()))))
        }
        PaidSupply | PaidFinal => Err(invalid()),
        _ => Ok(None),
    }
}
