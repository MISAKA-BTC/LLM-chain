//! Shape-only charges for the original fast-cycle wire versions. No
//! selected signer, role, signature or lease permission is inferred here.
use super::{KEY, SIG, Usage, collection, count, invalid, seats, take};
use crate::{
    Hash64,
    palw_fast_final600::{cycle, registration},
    palw_minimal_review_v1 as review,
    palw_state_v2::fast_jobs::execution,
    palw_tb1::{
        exec_registration::ExecRegistration, fast_cycle_release as release, fast_cycle_vss as vss, moe2_exec_close::BALLOT_PROGRAM_TAG,
    },
};
use std::io;
mod selected;
pub use selected::minimal_review_rechecks;
#[cfg(test)]
mod tests;

pub(super) fn price(payload: &[u8]) -> io::Result<Option<Usage>> {
    let Some((tag, rest)) = payload.split_first_chunk::<8>() else { return Ok(None) };
    let checks = match tag {
        cycle::LEASE_TAG => {
            if payload.len() != cycle::CycleLeaseV1::PAYLOAD_BYTES {
                return Err(invalid());
            }
            let lease: cycle::CycleLeaseV1 = borsh::from_slice(&payload[tag.len()..cycle::CycleLeaseV1::SIGNED_BYTES])?;
            if lease.version != 1 && !lease.independent() {
                return Err(invalid());
            }
            // verify_consent_at reads one owner and one operational
            // consent for each of the four original seats.
            lease.operational_keys.len() * 2
        }
        crate::palw_tb1::vss_public::COMMON_TAG => {
            common(rest)?;
            1
        }
        vss::PUBLIC_TAG => {
            vss::inspect_public(payload)?;
            1
        }
        vss::READY_TAG => {
            vss::inspect_ready(payload)?;
            1
        }
        release::SHORT_TAG => {
            release::short_header(payload)?;
            let mut previous = None;
            for vote in payload[release::SHORT_MESSAGE_BYTES..].chunks_exact(1 + release::SIGNATURE_BYTES) {
                if vote[0] >= 4 || previous.is_some_and(|p| p >= vote[0]) {
                    return Err(invalid());
                }
                previous = Some(vote[0]);
            }
            3
        }
        release::RELEASE_TAG => {
            release::decode_release(payload)?;
            1
        }
        release::CERTIFICATE_TAG => {
            // reconstruct reads previously accepted releases without
            // reopening their signatures.
            release::certificate_header(payload)?;
            0
        }
        execution::TAG => {
            exec(rest)?;
            0
        }
        BALLOT_PROGRAM_TAG => {
            program(rest)?;
            0
        }
        review::operator::TAG => {
            // Bound the one variable-length field before Borsh can
            // allocate from a carrier-supplied count.
            if payload.len() > review::operator::MAX_PAYLOAD_BYTES {
                return Err(invalid());
            }
            let mut fields = rest;
            take(&mut fields, 2 + 7 * 64 + 2 * 8 + 2 * KEY + 68)?;
            if collection(&mut fields, 3 * 64)? > crate::palw_state_v2::PALW_MAX_CAPABLE_CLASSES
                || fields.len() != 1 + 4 * 8 + 1 + 2 * SIG
            {
                return Err(invalid());
            }
            review::operator::decode(payload)?;
            2
        }
        review::miner::MINER_ADMISSION_TAG => {
            // NativeWireScan validates the facts and isolates the fixed
            // Miner statement, without materializing the facts vectors.
            if review::miner::MinimalMinerAdmissionV1::admission_hint(payload)?.version != review::VERSION {
                return Err(invalid());
            }
            1
        }
        review::APPROVAL_TAG => {
            review::decode_approval(payload)?;
            1
        }
        review::court::WORK_FAULT_TAG => {
            fault_claim(payload)?;
            // validate_work and attribution each re-open the Miner
            // statement. Actual replay signers are read at the cut.
            2
        }
        review::fees::TAG => {
            // The instruction itself has no signature. earned() reopens
            // the selected replay approval. The payer input is separate.
            review::fees::MinimalReviewFeeInstructionV1::decode(payload)?;
            1
        }
        _ => return Ok(None),
    };
    Ok(Some(if checks == 0 { Usage::default() } else { seats(checks)? }))
}

// vss_public::PublicRoster::Common is the existing four-seat ML-DSA-87
// suite. Do not price the unrelated successor-only ML-DSA-65 format.
pub(super) enum CommonPhase {
    Complaint { dealer: usize, sender: usize },
    Reveal { dealer: usize, holder: usize },
    Consistency { dealer: usize },
}

pub(super) fn common(mut body: &[u8]) -> io::Result<CommonPhase> {
    take(&mut body, 2 * 64)?;
    let dealer = count(&mut body, u32::from_be_bytes)?;
    let sender = count(&mut body, u32::from_be_bytes)?;
    if dealer >= 4 || sender >= 4 {
        return Err(invalid());
    }
    let (fields, action) = match take(&mut body, 1)?[0] {
        phase @ (0 | 1) => {
            let peer = count(&mut body, u32::from_be_bytes)?;
            if peer >= 4 || (phase == 0 && sender == peer) || (phase == 1 && sender != dealer) {
                return Err(invalid());
            }
            if phase == 0 {
                (2, CommonPhase::Complaint { dealer, sender })
            } else {
                (4, CommonPhase::Reveal { dealer, holder: peer })
            }
        }
        2 => (0, CommonPhase::Consistency { dealer }),
        _ => return Err(invalid()),
    };
    for _ in 0..fields {
        crate::palw_tb1::Tb1Field::from_bytes(take(&mut body, 66)?.try_into().map_err(|_| invalid())?).ok_or_else(invalid)?;
    }
    if body.len() != SIG {
        return Err(invalid());
    }
    Ok(action)
}

// WorkFactsCaseV1 framing and WorkFactsEvidenceV1::bounded, borrowing
// both potentially large openings. Admission alone reads the evidence.
fn fault_claim(payload: &[u8]) -> io::Result<Hash64> {
    let mut bytes = payload.strip_prefix(review::court::WORK_FAULT_TAG).ok_or_else(invalid)?;
    if take(&mut bytes, 2)? != review::VERSION.to_le_bytes() {
        return Err(invalid());
    }
    let claim = Hash64::from_bytes(take(&mut bytes, 64)?.try_into().map_err(|_| invalid())?);
    let len = match take(&mut bytes, 1)?[0] {
        0 | 1 => collection(&mut bytes, 1)?,
        2 => {
            take(&mut bytes, 8)?;
            let program = collection(&mut bytes, 1)?;
            program.checked_add(collection(&mut bytes, 1)?).ok_or_else(invalid)?
        }
        _ => return Err(invalid()),
    };
    if claim == Hash64::default()
        || !bytes.is_empty()
        || !(1..=crate::palw_qf1::hex64_terminal::MAX_READOUT_OPENING_BYTES).contains(&len)
    {
        return Err(invalid());
    }
    Ok(claim)
}

// ExecCloseV2::decode uses this framing, then native admission rebuilds
// every context from a frozen, previously signed Job. FFEXE002 carries
// no embedded Job, legacy owner/funder consent or Court-3 grant.
fn exec(mut bytes: &[u8]) -> io::Result<()> {
    if take(&mut bytes, 2)? != 2u16.to_le_bytes() {
        return Err(invalid());
    }
    for _ in 0..3 {
        if take(&mut bytes, 64)? == [0; 64] {
            return Err(invalid());
        }
    }
    let n = count(&mut bytes, u32::from_le_bytes)?;
    if n == 0 || n > bytes.len() / (64 + 4 + 1) {
        return Err(invalid());
    }
    let mut previous = None;
    for _ in 0..n {
        let offer = Hash64::from_bytes(take(&mut bytes, 64)?.try_into().map_err(|_| invalid())?);
        if previous.is_some_and(|id| id >= offer) {
            return Err(invalid());
        }
        previous = Some(offer);
        let len = count(&mut bytes, u32::from_le_bytes)?;
        if !(1..=registration::MAX_INNER_BYTES + registration::WRAPPER_OVERHEAD).contains(&len) {
            return Err(invalid());
        }
        let context = take(&mut bytes, len)?;
        if !context.starts_with(registration::CONTEXT_DOMAIN) {
            return Err(invalid());
        }
        let row = ExecRegistration::inspect_context(context).map_err(|_| invalid())?;
        if row.fast_final.is_none() || row.gc2_terms.is_none() || row.court_v3.is_some() {
            return Err(invalid());
        }
    }
    if !bytes.is_empty() {
        return Err(invalid());
    }
    Ok(())
}

// qf1_work_carrier::write_program_disclosure: descriptor, bounded layout,
// fixed Readout metadata. No model or graph is loaded during pricing.
fn program(mut bytes: &[u8]) -> io::Result<()> {
    take(&mut bytes, 64)?;
    let len = count(&mut bytes, u32::from_le_bytes)?;
    if len > u16::MAX as usize {
        return Err(invalid());
    }
    let mut layout = take(&mut bytes, len)?;
    if take(&mut layout, 2)? != crate::palw_tir_class_v1::PALW_TIR_LAYOUT_VERSION_V1.to_le_bytes() {
        return Err(invalid());
    }
    take(&mut layout, 3 * 4)?;
    collection(&mut layout, 4)?;
    collection(&mut layout, 4)?;
    if !layout.is_empty() {
        return Err(invalid());
    }
    borsh::from_slice::<crate::palw_qf1::ReadoutMetadata>(bytes)?;
    Ok(())
}
