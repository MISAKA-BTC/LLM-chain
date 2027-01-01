//! Legacy 0x4a commitments project to lifecycle objects 12 and 87. They
//! never ride directly on 0x4b. This quote authorizes neither a job nor
//! an admission after the selected current-protocol cut.
use super::{
    KEY, Usage, collection, invalid,
    material::{signature, skip},
    seats, take,
};
use crate::{
    palw_claim_local_v1::prefix_v1::PalwPrefixDependencyEnvelopeV1 as Prefix,
    palw_fp_answer_accounting_v1 as answer,
    palw_freeprompt_v3::{PALW_FP_V3_VERSION, PALW_FP_V4_VERSION, PalwFreePromptCommitmentV3},
    palw_improve_eval_v1::{PALW_FP_EVAL_VERSION, PalwEvalClaimTailV1},
};
use std::io;

mod envelopes;

// Shared with the release preflight. These are verifier invocations,
// including the independent minimum-rent and installation passes.
const TIR_PLEDGE: usize = 1 + 2 + 2;
const TIR_HISTORY: usize = 1 + 2 + 1;
const FUNDING: usize = 2 + 1;
// TFO2 extraction authenticates both pledges. Rent, frame preparation
// and history installation compare the exact checked tuples. Payer,
// supplier and sponsor remain independent.
const FAMILY_PLEDGE: usize = 1;
const FAMILY_HISTORY: usize = 1;
const FAMILY_FUNDING: usize = 1;
const SUPPLIER_PAIR: usize = 2;
pub(in crate::pq_accounts::auth_limits) const HISTORY_FAMILY_CHECKS: u64 =
    (1 + FAMILY_PLEDGE + FAMILY_HISTORY + FAMILY_FUNDING + SUPPLIER_PAIR * crate::palw_tir_funded_original_envelope_v2::MAX_SUPPLIERS) as u64;

// A protected original checks the executor and payer once each, and
// the companion at material admission and history linking. Manifest
// requests reconstruct all four checks from the exact archived carrier.
pub(super) const PROTECTED_ORIGINAL_CHECKS: usize = 1 + 1 + 2;

// Only a TFO2 reservation consumes the same acceptance's checked exports.
// The three reads for a consumed prefix remain independent.
fn prefix_checks(exports: usize, consumed: bool, family: bool) -> io::Result<usize> {
    exports.checked_mul(if family { 1 } else { 2 }).and_then(|n| n.checked_add(if consumed { 3 } else { 0 })).ok_or_else(invalid)
}

fn family_checks(roles: usize, consumed: bool) -> io::Result<usize> {
    if !(1..=crate::palw_tir_funded_original_envelope_v2::MAX_SUPPLIERS).contains(&roles) {
        return Err(invalid());
    }
    roles.checked_mul(SUPPLIER_PAIR).and_then(|n| n.checked_add(usize::from(consumed))).ok_or_else(invalid)
}

// A proposal can carry the signed Prefix intents before its final
// inner TFO2 exists. Their signature widths and counts are already fixed.
fn detached_prefix(prefix: &Prefix, family: bool) -> io::Result<(usize, bool)> {
    let consumed = prefix.consumed.is_some();
    let n = prefix_checks(prefix.exports.len(), consumed, family)?;
    seats(n)?;
    // The inner original may still change before signing. The carrier
    // cannot encode an empty FPR2 or reorder/duplicate export ordinals
    // (PalwPrefixDependencyEnvelopeV1::check_v1). None means no wrapper.
    if (!consumed && prefix.exports.is_empty())
        || prefix.exports.windows(2).any(|rows| rows[0].intent.ordinal >= rows[1].intent.ordinal)
        || prefix.exports.iter().any(|row| row.signature.len() != super::SIG)
        || prefix.consumed.as_ref().is_some_and(|row| row.signature.len() != super::SIG)
    {
        return Err(invalid());
    }
    Ok((n, consumed))
}

pub(in crate::pq_accounts::auth_limits) fn family_plan(history: bool, roles: usize, prefix: Option<&Prefix>) -> io::Result<Usage> {
    let (extra, consumed) = prefix.map(|p| detached_prefix(p, true)).transpose()?.unwrap_or_default();
    let base = 1 + FAMILY_PLEDGE + FAMILY_FUNDING + if history { FAMILY_HISTORY } else { 0 };
    let family = family_checks(roles, consumed)?;
    seats(base.checked_add(family).and_then(|n| n.checked_add(extra)).ok_or_else(invalid)?)
}

pub(in crate::pq_accounts::auth_limits) fn price(payload: &[u8]) -> io::Result<Usage> {
    price_draft(payload, None, false)
}

pub(in crate::pq_accounts::auth_limits) fn price_draft(
    payload: &[u8],
    prefix: Option<&Prefix>,
    require_family_use: bool,
) -> io::Result<Usage> {
    let (inner, exports, mut consumed) = envelopes::prefix(payload)?;
    let unwrapped = answer_view(inner)?;
    let family = unwrapped.starts_with(crate::palw_tir_funded_original_envelope_v2::MAGIC);
    let mut extra = prefix_checks(exports, consumed, family)?;
    if let Some(prefix) = prefix {
        let planned = detached_prefix(prefix, family)?;
        // An already wrapped carrier must have the same cost breakdown.
        // Charge it once. The owner independently checks the signed identities.
        if inner.len() != payload.len() && (extra, consumed) != planned {
            return Err(invalid());
        }
        (extra, consumed) = planned;
    }
    let payload = unwrapped;
    if require_family_use && !consumed && family {
        return Err(invalid());
    }
    let (plain, additional) = envelopes::original_claim(payload, consumed)?;
    let count = extra.checked_add(additional).and_then(|n| n.checked_add(1)).ok_or_else(invalid)?;
    let cost = seats(count)?;
    executor(plain)?;
    Ok(cost)
}

fn answer_view(payload: &[u8]) -> io::Result<&[u8]> {
    // FPA1 adds answer ids, not another signature. Only peel this one
    // permitted layer between provenance and custody.
    if payload.starts_with(answer::PALW_FP_ANSWER_ENVELOPE_MAGIC_V1) {
        Ok(answer::palw_fp_answer_envelope_view_v1(payload, u32::MAX as usize).ok_or_else(invalid)?.inner)
    } else {
        Ok(payload)
    }
}

fn executor(payload: &[u8]) -> io::Result<()> {
    let mut body = payload.strip_prefix(&PALW_FP_V3_VERSION.to_le_bytes()).ok_or_else(invalid)?;
    // All versions share the executor key prefix. The native scanner
    // handles the version-specific job tails without allocating vectors.
    let mut job = body;
    let version = u16::from_le_bytes(take(&mut job, 2)?.try_into().map_err(|_| invalid())?);
    if !matches!(
        version,
        PALW_FP_V3_VERSION
            | PALW_FP_V4_VERSION
            | crate::palw_fp_constraint_job_v1::PALW_FP_CONSTRAINT_VERSION
            | crate::palw_fp_job_v5::PALW_FP_V5_VERSION
            | PALW_FP_EVAL_VERSION
            | crate::palw_gen_claim_v1::PALW_FP_GEN_VERSION
            | crate::palw_fp_prefix_v1::PALW_FP_PREFIX_VERSION
            | crate::palw_fp_prefix_v1::PALW_FP_PREFIX_INHERIT_VERSION
    ) {
        return Err(invalid());
    }
    take(&mut job, 64 + 64 + 64 + 4)?; // network, class, executor outpoint
    if collection(&mut job, 1)? != KEY {
        return Err(invalid());
    }
    skip::<PalwFreePromptCommitmentV3>(&mut body)?;
    collection(&mut body, 4)?; // prompt token ids
    signature(&mut body)?;
    if version == PALW_FP_EVAL_VERSION {
        skip::<PalwEvalClaimTailV1>(&mut body)?
    }
    if !body.is_empty() {
        return Err(invalid());
    }
    // Ordinary, tensor and evaluation extraction are mutually exclusive.
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::SIG;
    use super::*;
    use crate::{
        Hash64,
        palw_freeprompt_v3::{PalwFpCommitmentTxPayloadV3, PalwFpJobTailV1},
        palw_gen_claim_v1::{PALW_FP_GEN_VERSION, PalwGenJobTailV1},
        palw_gen_job_v1::{PalwGenBodyV1, PalwGenEmbeddingBodyV1, PalwGenEmbeddingInputV1},
        pq_accounts::{
            auth_limits::{Block, Scheme, native_static},
            native,
        },
        subnets::{SUBNETWORK_ID_PALW_FP_COMMITMENT, SUBNETWORK_ID_PALW_LIFECYCLE},
        tx::{Transaction, TransactionInput, TransactionOutpoint},
    };
    use borsh::BorshDeserialize;

    pub(super) fn commitment(tensor: bool) -> PalwFpCommitmentTxPayloadV3 {
        // Structural test only. Build a V3 job with no tails, then let
        // the owner's serializer lay out the selected job and signature.
        let mut raw = [0u8; 2048];
        raw[..2].copy_from_slice(&PALW_FP_V3_VERSION.to_le_bytes());
        raw[2..4].copy_from_slice(&PALW_FP_V3_VERSION.to_le_bytes());
        let mut payload = PalwFpCommitmentTxPayloadV3::deserialize(&mut &raw[..]).unwrap();
        let job = &mut payload.commitment.job;
        job.executor_pubkey = vec![1; KEY];
        if tensor {
            job.version = PALW_FP_GEN_VERSION;
            job.tail = Some(PalwFpJobTailV1::Gen(Box::new(PalwGenJobTailV1 {
                seed: [7; 32],
                body: PalwGenBodyV1::Embedding(PalwGenEmbeddingBodyV1 {
                    input: PalwGenEmbeddingInputV1::Text { token_ids_hash: Hash64::from_u64_word(2), tokens: 2 },
                    pooling: 1,
                    dims: 4,
                    output: 3,
                }),
            })));
        }
        payload.prompt_token_ids = vec![1, 2];
        payload.signature = vec![3; SIG];
        payload
    }

    pub(super) fn carrier(payload: Vec<u8>, n: u32) -> Transaction {
        let mut script = native::MAGIC.to_vec();
        script.resize(script.len() + misaka_pq_auth::account::KEY_PAIR_BYTES + SIG, 0);
        let inputs = (0..n)
            .map(|i| TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(31), i), script.clone(), 0, 1))
            .collect();
        Transaction::new(0, inputs, vec![], 0, SUBNETWORK_ID_PALW_FP_COMMITMENT, 0, payload)
    }

    #[test]
    fn ordinary_and_tensor_commitments_share_one_executor_charge_with_their_payers() {
        for tensor in [false, true] {
            let plain = borsh::to_vec(&commitment(tensor)).unwrap();
            for raw in [plain.clone(), answer::palw_fp_answer_envelope_encode_v1(&plain, &[4, 5])] {
                let mut meter = Block::default();
                meter.reserve_native(&carrier(raw.clone(), 17)).unwrap();
                assert!(meter.reserve_native(&carrier(raw.clone(), 18)).is_err());
                assert_eq!(meter.used(), Scheme::MlDsa87.cost().times(18).unwrap());
                let mut other = carrier(raw, 1);
                other.subnetwork_id = SUBNETWORK_ID_PALW_LIFECYCLE;
                assert!(native_static(&other).is_err());
            }
        }
    }

    #[test]
    fn legacy_claims_refuse_unpriced_wrappers_and_wrong_key_or_signature_lengths() {
        let mut form = commitment(false);
        let plain = borsh::to_vec(&form).unwrap();
        for prefix in [b"FPR2", b"HFP1", b"TFP1", b"TFO1", b"TFO2", b"TFO3"] {
            let raw = [prefix.as_slice(), plain.as_slice()].concat();
            assert!(price(&raw).is_err());
            assert!(price(&answer::palw_fp_answer_envelope_encode_v1(&raw, &[])).is_err());
        }
        let outer = answer::palw_fp_answer_envelope_encode_v1(&plain, &[8]);
        assert!(price(&answer::palw_fp_answer_envelope_encode_v1(&outer, &[])).is_err());
        assert!(price(&outer[..outer.len() - 1]).is_err());
        assert!(price(&[plain.as_slice(), &[0]].concat()).is_err());
        for (key, sig) in [(KEY - 1, SIG), (KEY + 1, SIG), (KEY, SIG - 1), (KEY, SIG + 1)] {
            form.commitment.job.executor_pubkey.resize(key, 0);
            form.signature.resize(sig, 0);
            assert!(price(&borsh::to_vec(&form).unwrap()).is_err());
        }
        form.signature.resize(SIG, 0);
        form.commitment.job.version = u16::MAX;
        assert!(price(&borsh::to_vec(&form).unwrap()).is_err());
    }
}
