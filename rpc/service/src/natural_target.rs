//! Bounded read-only op-227 inputs for native model-target snapshots and quotes.
use kaspa_consensus_core::{
    Hash64,
    palw_fast_final600::offer::{MAX_BODY_BYTES, StaticJobV1},
    palw_minimal_economics_v1::FrozenJobEconomicsV1,
};
use std::io;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "expected TIP[/SNAPSHOT] or TIP/MAXIMUM_CCU/STATIC_JOB_BORSH_HEX")
}

fn id(value: &str) -> io::Result<Hash64> {
    if value.len() != 128 || !value.bytes().all(|b| b.is_ascii_hexdigit()) { return Err(invalid()); }
    let value: Hash64 = value.parse().map_err(|_| invalid())?;
    if value == Hash64::default() { return Err(invalid()); }
    Ok(value)
}

pub(crate) fn parse_status(key: &str) -> io::Result<(Hash64, Option<Hash64>)> {
    if key.len() > 257 { return Err(invalid()); }
    let mut parts = key.split('/');
    let tip = id(parts.next().ok_or_else(invalid)?)?;
    let snapshot = parts.next().map(id).transpose()?;
    if parts.next().is_some() { return Err(invalid()); }
    Ok((tip, snapshot))
}

pub(crate) fn parse_quote(key: &str) -> io::Result<(Hash64, u128, StaticJobV1)> {
    if key.len() > 128 + 1 + 39 + 1 + 2 * MAX_BODY_BYTES { return Err(invalid()); }
    let mut parts = key.split('/');
    let tip = id(parts.next().ok_or_else(invalid)?)?;
    let count = parts.next().ok_or_else(invalid)?;
    if count.is_empty() || count.len() > 39 || !count.bytes().all(|b| b.is_ascii_digit()) { return Err(invalid()); }
    let maximum_ccu = count.parse::<u128>().map_err(|_| invalid())?;
    let encoded = parts.next().ok_or_else(invalid)?;
    if parts.next().is_some() || maximum_ccu == 0 || encoded.is_empty()
        || encoded.len() % 2 != 0 || encoded.len() > 2 * MAX_BODY_BYTES { return Err(invalid()); }
    let mut bytes = vec![0; encoded.len() / 2];
    faster_hex::hex_decode(encoded.as_bytes(), &mut bytes).map_err(|_| invalid())?;
    let job: StaticJobV1 = borsh::from_slice(&bytes)?;
    if borsh::to_vec(&job)? != bytes { return Err(invalid()); }
    job.validate()?;
    Ok((tip, maximum_ccu, job))
}

/// All wide counters and money are decimal strings; canonical bytes are the
/// authoritative complete result for clients with narrower JSON number types.
pub(crate) fn quote_view(tip: Hash64, candidate_daa: u64, input_job: Hash64,
    terms: &FrozenJobEconomicsV1) -> io::Result<serde_json::Value> {
    let derived = terms.validated_target().map_err(|why| io::Error::new(io::ErrorKind::InvalidData, why))?;
    Ok(serde_json::json!({
        "version": 1, "selectedBlock": tip, "candidateDaa": candidate_daa,
        "inputJob": input_job, "economicsId": terms.id(),
        "network": terms.network, "profile": terms.profile, "model": terms.model,
        "modelWorkProfile": terms.model_work_profile, "meter": terms.meter,
        "descriptor": terms.descriptor, "targetSnapshot": terms.target_snapshot,
        "budgetSnapshot": terms.budget_snapshot,
        "referenceCcu": terms.w_ref.to_string(), "modelMaximumCcu": terms.w_max.to_string(),
        "jobMaximumCcu": terms.w_job_max.to_string(), "workUnit": terms.work_unit.to_string(),
        "baseRewardSompi": terms.r_base.to_string(), "reservedRewardSompi": terms.reserved_reward.to_string(),
        "globalTarget": faster_hex::hex_string(&terms.global_target),
        "modelTarget": faster_hex::hex_string(&terms.model_target),
        "targetCap": faster_hex::hex_string(&terms.target_cap),
        "targetCapReached": derived.cap_reached,
        "targetDivisionRounded": derived.division_rounded,
        "canonicalEconomicsHex": faster_hex::hex_string(&borsh::to_vec(terms)?),
        "admissionProven": false, "fundsReserved": false, "signed": false
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_reports_cap_and_rounding_independently_from_frozen_inputs() {
        let h = Hash64::from_u64_word(1);
        let t = |v| { let mut bytes = [0u8; 32]; bytes[31] = v; bytes };
        let mut terms = FrozenJobEconomicsV1 {
            version: 1, network: h, profile: h, model_work_profile: h, model: h, meter: h, descriptor: h,
            target_snapshot: h, budget_snapshot: h, w_ref: 3, w_max: 9, w_job_max: 6,
            global_target: t(5), target_cap: t(7), model_target: t(7), work_unit: 2, r_base: 10, reserved_reward: 20,
        };
        for (global, cap, result, reached, rounded) in [(5,7,7,true,true), (6,8,8,true,false), (5,8,7,false,true)] {
            terms.global_target = t(global);
            terms.target_cap = t(cap);
            terms.model_target = t(result);
            let view = quote_view(h, 8, h, &terms).unwrap();
            assert_eq!(view["targetCapReached"], reached);
            assert_eq!(view["targetDivisionRounded"], rounded);
            terms.model_target = t(result + 1);
            assert!(quote_view(h, 8, h, &terms).is_err());
        }
    }

    #[test]
    fn snapshot_query_rejects_missing_zero_and_ambiguous_keys() {
        let tip = Hash64::from_u64_word(1).to_string();
        let snapshot = Hash64::from_u64_word(2).to_string();
        assert_eq!(parse_status(&tip).unwrap(), (Hash64::from_u64_word(1), None));
        assert_eq!(parse_status(&format!("{tip}/{snapshot}")).unwrap().1, Some(Hash64::from_u64_word(2)));
        for value in ["".to_string(), "0".repeat(128), format!("{tip}/"), format!("{tip}/{snapshot}/extra")] {
            assert!(parse_status(&value).is_err());
        }
    }

    #[test]
    fn economic_quote_rejects_unbounded_and_noncanonical_inputs_before_decode() {
        let tip = Hash64::from_u64_word(1).to_string();
        for value in [format!("{tip}/0/00"), format!("{tip}/-1/00"), format!("{tip}/1e3/00"),
            format!("{tip}/340282366920938463463374607431768211456/00"),
            format!("{tip}/1/{}", "00".repeat(MAX_BODY_BYTES + 1)),
            format!("{tip}/1/0"), format!("{tip}/1/gg"), format!("{tip}/1/00/extra")] {
            assert!(parse_quote(&value).is_err());
        }
    }
}

pub(crate) fn parse_review_snapshot(key: &str) -> io::Result<(Hash64, kaspa_consensus_core::palw_fast_final600::offer::JobOfferV1)> {
    use kaspa_consensus_core::{palw_fast_final600::offer::JobOfferV1,
        palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1}};
    if key.len() > 129 + 2 * MAX_BODY_BYTES { return Err(invalid()); }
    let (parent, encoded) = key.split_once('/').ok_or_else(invalid)?;
    let tip = id(parent)?;
    if encoded.is_empty() || encoded.len() % 2 != 0 || encoded.len() > 2 * MAX_BODY_BYTES {
        return Err(invalid());
    }
    let mut bytes = vec![0; encoded.len() / 2];
    faster_hex::hex_decode(encoded.as_bytes(), &mut bytes).map_err(|_| invalid())?;
    let mut scanner = NativeWireReaderV1::new(bytes.as_slice(), bytes.len() as u64);
    JobOfferV1::scan_native_wire_v1(&mut scanner)?;
    if scanner.remaining() != 0 { return Err(invalid()); }
    let offer: JobOfferV1 = borsh::from_slice(&bytes)?;
    if offer.version != 2 || offer.source_anchor != tip || borsh::to_vec(&offer)? != bytes { return Err(invalid()); }
    offer.signature_domains()?;
    offer.job.validate()?;
    let terms = offer.review.as_ref().ok_or_else(invalid)?;
    terms.validate_draft()?;
    if terms.snapshot_parent != tip { return Err(invalid()); }
    Ok((tip, offer))
}

pub(crate) fn review_snapshot_view(tip: Hash64, candidate_daa: u64,
    mut offer: kaspa_consensus_core::palw_fast_final600::offer::JobOfferV1,
    snapshot: &kaspa_consensus_core::palw_minimal_review_v1::MinimalCandidateSnapshotV1,
) -> io::Result<serde_json::Value> {
    snapshot.validate()?;
    let draft = offer.id();
    let terms = offer.review.as_mut().ok_or_else(invalid)?;
    if snapshot.parent.block != tip || snapshot.job_scope != offer.job.id()
        || snapshot.policy.id() != terms.policy || snapshot.lease != offer.lease
        || snapshot.profile != offer.profile || snapshot.network != offer.network {
        return Err(invalid());
    }
    terms.candidate_snapshot = snapshot.id();
    let rows: Vec<_> = snapshot.candidates.iter().map(|candidate| serde_json::json!({
        "panel": candidate.panel_id, "operator": candidate.operator_id,
        "controlGroup": candidate.control_group, "roleMask": candidate.role_mask,
    })).collect();
    Ok(serde_json::json!({
        "version": 1, "selectedBlock": tip, "candidateDaa": candidate_daa,
        "inputOffer": draft, "preparedOffer": offer.id(), "candidateSnapshot": snapshot.id(),
        "network": snapshot.network, "profile": snapshot.profile, "policy": snapshot.policy.id(),
        "minerOperator": snapshot.miner_operator, "minerControlGroup": snapshot.miner_control_group,
        "candidateCount": snapshot.candidates.len(), "candidates": rows,
        "canonicalOfferHex": faster_hex::hex_string(&borsh::to_vec(&offer)?),
        "canonicalSnapshotHex": faster_hex::hex_string(&borsh::to_vec(snapshot)?),
        "admissionProven": false, "fundsReserved": false, "signed": false
    }))
}
