//! Offline verification of retained claim files against their original accepted block and class.
use super::{fp_verify_capture_under_job_v1, palw_semantics_bind_claim_v1};
use kaspa_consensus::model::stores::gc2_bootstrap::{CaptureReader, ClassCarriage, LegacyMaterialPaths};
use kaspa_consensus_core::{
    Hash64,
    block::Block,
    config::params::Params,
    palw_attempt_v2::{palw_network_domain_v2_for, palw_nonce_bucket_v1},
    palw_backend::{PalwClaimRootsV1, PalwMaterialVerdictV1, PalwReplayOpsV1},
    palw_fp_execution_v3::PalwFpClassFactsV3,
    palw_freeprompt_v3::{fp_job_id_v3, palw_fp_capture_decode_v1},
    palw_mode_v2::PalwConsensusMode,
    palw_prompt_ids_v1::palw_prompt_ids_form_of_class_v1,
    palw_state_v2::{PalwChainStateV2, PalwClaimSourceV2},
};
use std::{
    fs,
    io::{self, Read},
    path::Path,
};

pub struct OriginalCaptureReader;
fn bad(why: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_string())
}
fn missing(why: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, why.to_string())
}
fn bounded_file(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    if path.canonicalize()? != path || !fs::symlink_metadata(path)?.file_type().is_file() {
        return Err(bad("retained capture must name its original regular file"));
    }
    let _reader = crate::palw_retention::pin_retained_path(path);
    let file = fs::File::open(path)?;
    let length = file.metadata()?.len();
    if length == 0 || length > limit {
        return Err(missing("capture outside configured verification capacity"));
    }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(usize::try_from(length).map_err(bad)?).map_err(missing)?;
    file.take(length.checked_add(1).ok_or_else(|| bad("capture extent overflow"))?).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != length {
        return Err(bad("retained file changed during verification"));
    }
    Ok(bytes)
}

/// Resolve only the literal FP transaction payload. The checked native claim
/// ID, accepting block and producer signature supply authority for this view.
fn original_payload(bytes: &[u8]) -> Option<kaspa_consensus_core::palw_freeprompt_v3::PalwFpCommitmentTxPayloadV3> {
    use kaspa_consensus_core::{
        palw_claim_local_v1::prefix_v1::PalwPrefixDependencyEnvelopeV1,
        palw_fp_answer_accounting_v1::palw_fp_answer_envelope_view_v1,
        palw_history_custody_v1::{PALW_HISTORY_FP_ENVELOPE_MAGIC_V1, PalwHistoryFpEnvelopeV1},
        palw_tir_funded_original_envelope_v1::{decode_funded_original_carrier_v3, is_funded_original_payload_v1},
        palw_tir_public_fp_envelope_v1::{PALW_TIR_PUBLIC_FP_ENVELOPE_MAGIC_V1, PalwTirPublicFpEnvelopeV1},
    };
    let inner = if bytes.starts_with(b"FPR2") { PalwPrefixDependencyEnvelopeV1::inner_view_v1(bytes).ok()? } else { bytes };
    let inner = if inner.starts_with(b"FPA1") { palw_fp_answer_envelope_view_v1(inner, u32::MAX as usize)?.inner } else { inner };
    if is_funded_original_payload_v1(inner) {
        return decode_funded_original_carrier_v3(inner).ok()?.original_fp_v2().ok();
    }
    if inner.starts_with(PALW_TIR_PUBLIC_FP_ENVELOPE_MAGIC_V1) {
        return PalwTirPublicFpEnvelopeV1::decode_v1(inner).ok()?.original_fp_v1().ok();
    }
    if inner.starts_with(PALW_HISTORY_FP_ENVELOPE_MAGIC_V1.as_slice()) {
        return PalwHistoryFpEnvelopeV1::decode_v1(inner).ok()?.original_fp_v1().ok();
    }
    borsh::from_slice(inner).ok()
}

fn signed_original_fp(
    transactions: &[kaspa_consensus_core::tx::Transaction],
    id: Hash64,
    network: Hash64,
) -> io::Result<kaspa_consensus_core::palw_freeprompt_v3::PalwFreePromptCommitmentV3> {
    use kaspa_consensus_core::palw_freeprompt_v3::PalwFreePromptCommitmentEnvelopeV3;
    for tx in transactions.iter().filter(|tx| tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_FP_COMMITMENT) {
        let Some(fp) = original_payload(&tx.payload) else {
            continue;
        };
        if fp.claim_id() != id || fp.commitment.job.network_domain != network {
            continue;
        }
        let envelope = PalwFreePromptCommitmentEnvelopeV3 { commitment: fp.commitment, signature: fp.signature };
        if envelope.validate_signature_v3(kaspa_consensus_core::palw_attempt_material_v3::verify_ready_signature_v3).is_ok() {
            return Ok(envelope.commitment);
        }
    }
    Err(missing(format!("missing signed original FreePrompt carrier for {id} in its accepted block")))
}

impl CaptureReader for OriginalCaptureReader {
    fn read_capture(
        &mut self,
        paths: &LegacyMaterialPaths,
        params: &Params,
        state: &PalwChainStateV2,
        id: Hash64,
        block: &Block,
        carriage: Option<&ClassCarriage>,
    ) -> io::Result<Hash64> {
        use crate::palw_backends::PalwBackendRegistry;
        let claim = state.claim(&id).ok_or_else(|| bad("missing original claim"))?;
        let class = state.class(&claim.class_id).ok_or_else(|| bad("missing original class"))?;
        if block.header.hash != claim.accepted_block {
            return Err(bad("capture acceptance block differs"));
        }
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
            return Err(bad("missing original consensus rules"));
        };
        let network = params.net.to_string().into_bytes();
        let form = params.palw_prompt_ids_form_v1();
        let loader = PalwBackendRegistry::for_node_v1(params, bundle.court, form, Vec::new(), network.clone(), true);
        let mut holdings = Vec::new();
        for path in &paths.class_artifacts {
            if path.canonicalize()? != *path {
                return Err(bad("noncanonical class artifact path"));
            }
            holdings.push(loader.load_mirror_v1(path).map_err(missing)?);
        }
        let registry = PalwBackendRegistry::for_node_v1(params, bundle.court, form, holdings, network.clone(), true);
        let mut backend = registry
            .resolve_or_chain(claim.class_id, class.artifact_root, |_| carriage.map(|c| (c.profile.clone(), c.canonical.clone())))
            .map_err(missing)?;
        let now = state.last_point().ok_or_else(|| bad("missing accepted history point"))?.daa_score;
        if params.palw_tir_public_conviction_v1_fence().is_some_and(|f| f.is_active(now)) {
            if let Some(s) = state
                .class_semantics_v1(&claim.class_id)
                .filter(|s| palw_semantics_bind_claim_v1(s, class.artifact_root, Some(claim.accepted_daa)))
            {
                backend.set_registered_class_facts_v1(PalwFpClassFactsV3 {
                    model_profile_id: s.model_profile_id,
                    runtime_manifest_hash: s.runtime_manifest_hash,
                    runtime_class_id: s.runtime_class_id,
                    shape_profile_id: claim.class_id,
                    cu_ruleset_id: s.cu_ruleset_id,
                });
            }
        }
        let shape = carriage
            .map(|c| c.profile.clone())
            .or_else(|| registry.sdk().ledger().into_iter().find(|e| e.class_id() == claim.class_id).map(|e| e.profile));
        let form = shape.as_ref().map_or(form, |p| palw_prompt_ids_form_of_class_v1(form, p));
        let net = palw_network_domain_v2_for(&network, Some(params.genesis.hash));
        let mut roots = PalwClaimRootsV1 {
            execution_root: claim.execution_root,
            trace_root: claim.trace_root,
            anchor: Hash64::default(),
            attempt_draw: None,
            output_root: Some(claim.output_root),
            job_pin: None,
        };
        let fp = matches!(&claim.source, PalwClaimSourceV2::FreePrompt { .. });
        let original_fp = if fp {
            let original = signed_original_fp(&block.transactions, id, net)?;
            let pin = kaspa_consensus_core::palw_fp_execution_v3::palw_fp_job_pin_v1(&original);
            if original.job.class_id != claim.class_id
                || original.job.executor_bond != claim.bond.0
                || (original.execution_root, original.trace_root, original.output_root)
                    != (claim.execution_root, claim.trace_root, claim.output_root)
                || (claim.job_identity != Hash64::default() && pin != claim.job_identity)
            {
                return Err(bad("retained FreePrompt source differs from native claim"));
            }
            roots.anchor = fp_job_id_v3(&original.job);
            roots.job_pin = (claim.job_identity != Hash64::default()).then_some(claim.job_identity);
            Some(original)
        } else {
            None
        };
        if !fp {
            roots.anchor = backend
                .job_anchor_v1(
                    net,
                    kaspa_consensus_core::hashing::header::pre_pow_hash_64(&block.header),
                    claim.class_id,
                    &claim.bond.0,
                    palw_nonce_bucket_v1(block.header.nonce),
                )
                .ok_or_else(|| missing("original attempt job unavailable"))?;
            roots.attempt_draw = Some(params.palw_prefill_draw_active_at(block.header.daa_score));
        }
        let mut verified = None;
        for dir in &paths.capture_directories {
            if dir.canonicalize()? != *dir || !dir.is_dir() {
                return Err(bad("noncanonical capture directory"));
            }
            let path = dir.join(format!("{id}.material"));
            let bytes = match bounded_file(&path, paths.max_read_bytes) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            let verdict = if let Some(original) = &original_fp {
                let capture =
                    palw_fp_capture_decode_v1(&bytes, form).ok_or_else(|| bad(format!("missing producer capture for {id}")))?;
                if capture.material.job != original.job {
                    return Err(bad("physical capture substitutes the signed original FreePrompt job"));
                }
                fp_verify_capture_under_job_v1(PalwReplayOpsV1::new(backend.as_ref()), &original.job, &capture.capture, roots)
            } else {
                backend.verify_material(&bytes, roots)
            };
            if verdict != PalwMaterialVerdictV1::Matches {
                return Err(bad(format!("capture does not reproduce original roots for {id}")));
            }
            let digest = Hash64::from_bytes(
                *blake2b_simd::Params::new()
                    .hash_length(64)
                    .to_state()
                    .update(b"MISAKA/PALW/GC2/verified-capture/v1")
                    .update(&bytes)
                    .finalize()
                    .as_array(),
            );
            if verified.replace(digest).is_some_and(|prior| prior != digest) {
                return Err(bad("local retained copies disagree"));
            }
        }
        verified.ok_or_else(|| missing(format!("no physical capture for {id}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_freeprompt_requires_its_own_carried_and_signed_original_job() {
        use kaspa_consensus_core::{
            palw_freeprompt_v3::{
                PALW_FP_V3_MLDSA87_COMMITMENT_CONTEXT, PALW_FP_V3_VERSION, PalwFpCommitmentTxPayloadV3, PalwFpStopReasonV3,
                PalwFreePromptCommitmentV3, PalwFreePromptJobV3,
            },
            subnets::SUBNETWORK_ID_PALW_FP_COMMITMENT,
            tx::{Transaction, TransactionOutpoint},
        };
        let key = libcrux_ml_dsa::ml_dsa_87::generate_key_pair([29; 32]);
        let h = Hash64::from_u64_word;
        let net = h(1);
        let job = PalwFreePromptJobV3 {
            version: PALW_FP_V3_VERSION,
            network_domain: net,
            class_id: h(2),
            executor_bond: TransactionOutpoint::new(h(3), 0),
            executor_pubkey: key.verification_key.as_slice().to_vec(),
            operator_id: h(4),
            anchor_block: h(5),
            anchor_daa: 12,
            job_nonce: [9; 32],
            tokenizer_id: h(6),
            prompt_token_ids_hash: kaspa_consensus_core::palw_v2::prompt_token_ids_hash_v2(&[4]),
            prompt_tokens: 1,
            decode_token_limit: 2,
            max_context_tokens: 64,
            privacy_mode: kaspa_consensus_core::palw_freeprompt_v3::PALW_FP_PRIVACY_PUBLIC_DA,
            prompt_mode: kaspa_consensus_core::palw_freeprompt_v3::PALW_FP_PROMPT_MODE_USER,
            sampling_seed: kaspa_consensus_core::palw_decode_select_v2::PALW_DECODE_SEED_GREEDY,
            temperature_q: kaspa_consensus_core::palw_decode_select_v2::PALW_DECODE_TEMPERATURE_GREEDY,
            decode: None,
            tail: None,
        };
        let commitment = PalwFreePromptCommitmentV3 {
            job,
            trace_root: h(7),
            output_root: h(8),
            schedule_root: h(9),
            execution_root: h(10),
            decode_tokens_executed: 1,
            stop_reason: PalwFpStopReasonV3::EndOfGeneration,
            work_leaves: 128,
            trace_manifest_root: h(11),
            trace_chunk_count: 1,
            trace_retention_daa: 200,
        };
        let mut fp = PalwFpCommitmentTxPayloadV3 {
            version: PALW_FP_V3_VERSION,
            commitment: commitment.clone(),
            prompt_token_ids: vec![4],
            signature: vec![],
        };
        let original_id = fp.claim_id();
        let sig = libcrux_ml_dsa::ml_dsa_87::sign(
            &key.signing_key,
            original_id.as_byte_slice(),
            PALW_FP_V3_MLDSA87_COMMITMENT_CONTEXT,
            [0; 32],
        )
        .unwrap();
        fp.signature = sig.as_slice().to_vec();
        let carrier = |fp: &PalwFpCommitmentTxPayloadV3| {
            Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_FP_COMMITMENT, 0, borsh::to_vec(fp).unwrap())
        };
        assert_eq!(signed_original_fp(&[carrier(&fp)], original_id, net).unwrap(), commitment);
        assert!(signed_original_fp(&[], original_id, net).is_err());
        assert!(signed_original_fp(&[carrier(&fp)], original_id, h(99)).is_err());
        fp.commitment.job.job_nonce[0] ^= 1;
        assert!(signed_original_fp(&[carrier(&fp)], original_id, net).is_err());
        assert!(signed_original_fp(&[carrier(&fp)], fp.claim_id(), net).is_err());
    }

    #[test]
    fn retained_capture_read_verifies_physical_extent_and_path() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let path = root.join("claim.material");
        fs::write(&path, b"abc").unwrap();
        assert_eq!(bounded_file(&path, 3).unwrap(), b"abc");
        assert!(bounded_file(&path, 2).is_err());
        #[cfg(unix)]
        {
            let alias = root.join("alias");
            std::os::unix::fs::symlink(&path, &alias).unwrap();
            assert!(bounded_file(&alias, 3).is_err());
        }
    }
}
