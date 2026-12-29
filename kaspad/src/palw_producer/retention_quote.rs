//! Pre-inference estimate for a producer's local attempt files.
//!
//! The exact encoded write checks still decide whether material is published.
//! The capture profile includes in-memory capacity and scratch, so charging
//! its capture term can overestimate dense and folded files. The witness
//! profile's chunk count is a nominal size, not a byte cap on the actual
//! image. Custom backends, drill captures and witness codecs can exceed this
//! estimate. It does not model filesystem allocation, old copies or quotas.

use kaspa_consensus_core::{
    palw_fp_constraint_job_v1::PALW_TOKEN_TABLE_MAX_VOCAB_V1,
    palw_mesh_v1::{PALW_WITNESS_CHUNK_BYTES_V1, PALW_WITNESS_MAX_CHUNKS_V1},
    palw_resource_profile_v1::{PalwResourceProfileV1, PalwResourceRoleV1},
    palw_v2::PalwJobContextV2,
};
use misaka_palw_tir_exec::node::backend::TIR_DENSE_CAPTURE_BYTES_V1;

const TOO_LARGE: &str = "attempt retention estimate exceeds the supported byte count";
// Binding and model layout tables, Borsh vector prefixes and codec tags.
// The current TIR program byte cap is 256 KiB; this also leaves room for the
// registered layout and the BASE/native bindings. This is a sizing allowance.
const MATERIAL_METADATA_BYTES: u64 = 1 << 20;
// ATA1 magic, full anchor and two Borsh vector lengths.
const ANSWER_FRAME_BYTES: u64 = 4 + 64 + 2 * 4;
// A TIR tile has a u16 version, four u32 coordinates, a u32 value count and a
// u32 payload length. The ordinary dense lane cap counts only payload, so
// allow this framing for each possible four-byte lane.
const TIR_TILE_FRAME_BYTES: u64 = 2 + 4 * 4 + 4 + 4;

// A selected source has no template or capture yet. Charge only the
// components shared by every lead attempt. The real quote below remains
// mandatory, as does the live reservation before inference.
pub(super) fn fixed_quote(witness_chunks: u32) -> Result<u64, &'static str> {
    let bytes = |n: Option<u64>| n.ok_or(TOO_LARGE);
    if witness_chunks > PALW_WITNESS_MAX_CHUNKS_V1 {
        return Err("attempt retention estimate exceeds the witness chunk limit");
    }
    let witness = if witness_chunks == 0 {
        0
    } else {
        // The retained image is one file, not one file per chunk. Allow an
        // extra nominal chunk for framing and add the separate digest manifest.
        let count = u64::from(witness_chunks);
        let image = bytes(count.checked_add(1).and_then(|n| n.checked_mul(PALW_WITNESS_CHUNK_BYTES_V1)))?;
        let manifest = bytes(count.checked_mul(32).and_then(|n| n.checked_add(4)))?;
        bytes(image.checked_add(manifest))?
    };

    bytes(MATERIAL_METADATA_BYTES.checked_add(witness))
}

pub(super) fn attempt_retention_quote_v1(
    profile: Option<&PalwResourceProfileV1>,
    job: &PalwJobContextV2,
    vocab_size: u32,
    witness_chunks: u32,
    grace_bytes: u64,
) -> Result<u64, &'static str> {
    let bytes = |n: Option<u64>| n.ok_or(TOO_LARGE);
    let capture = match profile {
        Some(profile) if profile.role == PalwResourceRoleV1::Producer => {
            // The capture term includes dense tiles or the folded tree.
            // Checkpoint chunks/leaves are priced separately. For the chunk
            // encoding allow a u32 length prefix per four-byte payload lane.
            let checkpoints = bytes(profile.retained_checkpoint_bytes.checked_mul(2))?;
            bytes(profile.capture_retained_bytes.checked_add(checkpoints))?
                .checked_add(profile.checkpoint_leg_bytes)
                .ok_or(TOO_LARGE)?
        }
        Some(_) => return Err("attempt retention estimate requires the producer capture profile"),
        None => {
            // The ordinary IR backend does not expose a producer resource
            // profile. Its default codec retains dense lanes up to this cap
            // and otherwise retains a folded capture with no dense tiles.
            let dense_lanes = TIR_DENSE_CAPTURE_BYTES_V1 as u64;
            let tile_framing = bytes((dense_lanes / 4).checked_mul(TIR_TILE_FRAME_BYTES))?;
            bytes(dense_lanes.checked_add(tile_framing))?
        }
    };
    // Supplying the resolved shape avoids charging the token table ceiling
    // for ordinary classes. The ceiling is only a fallback sizing allowance
    // when the backend's actual vocabulary is unavailable.
    let vocab = if vocab_size == 0 { PALW_TOKEN_TABLE_MAX_VOCAB_V1 as u64 } else { u64::from(vocab_size) };
    let decode = u64::from(job.exact_decode_tokens);
    let prompt = u64::from(job.declared_prefill_tokens);
    // The BASE and native model codecs keep the selecting i32 logits rows,
    // a length prefix per row (up to u64) and generated u32 ids.
    let logit_row = bytes(vocab.checked_mul(4).and_then(|n| n.checked_add(8 + 4)))?;
    let logits = bytes(decode.checked_mul(logit_row))?;
    let prompt_bytes = bytes(prompt.checked_mul(4))?;
    let answer = bytes(prompt.checked_add(decode).and_then(|n| n.checked_mul(4)).and_then(|n| n.checked_add(ANSWER_FRAME_BYTES)))?;
    let network_bytes = u64::try_from(job.network_id.len()).map_err(|_| TOO_LARGE)?;

    [capture, logits, prompt_bytes, answer, network_bytes, grace_bytes]
        .into_iter()
        .try_fold(fixed_quote(witness_chunks)?, |total, n| bytes(total.checked_add(n)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        Hash64,
        palw_attempt_v2::palw_attempt_answer_encode_v1,
        palw_base0_profile::{PALW_RC_BASE0_GEOMETRY, base0_profile_v1, rc_job_context},
        palw_resource_profile_v1::{PalwCaptureRetentionV1, PalwRuntimeLimitsV1, PalwRuntimeProfileV1, palw_resource_profile_v1},
    };

    #[test]
    fn quotes_the_producer_capture_answer_witness_and_grace() {
        let shape = base0_profile_v1(PALW_RC_BASE0_GEOMETRY).unwrap();
        let job = rc_job_context(&shape, 16, 4);
        let profile = palw_resource_profile_v1(
            &shape,
            &job,
            100,
            PalwRuntimeProfileV1::Base0KvI8,
            PalwResourceRoleV1::Producer,
            PalwRuntimeLimitsV1 { threads: 1, prefill_run_positions: 1 },
            PalwCaptureRetentionV1::DenseTiles { tile_len: 32 },
        )
        .unwrap();
        let base = attempt_retention_quote_v1(Some(&profile), &job, shape.vocab_size, 0, 0).unwrap();
        let answer = palw_attempt_answer_encode_v1(Hash64::default(), &[0; 16], &[1; 4]);
        assert_eq!(answer.len() as u64, ANSWER_FRAME_BYTES + 4 * (16 + 4));
        assert!(base >= profile.capture_retained_bytes + answer.len() as u64);
        let checkpoint = PalwResourceProfileV1 { retained_checkpoint_bytes: 8_192, checkpoint_leg_bytes: 256, ..profile };
        let without_checkpoint = PalwResourceProfileV1 { retained_checkpoint_bytes: 0, checkpoint_leg_bytes: 0, ..profile };
        let checkpoints = attempt_retention_quote_v1(Some(&checkpoint), &job, shape.vocab_size, 0, 0).unwrap()
            - attempt_retention_quote_v1(Some(&without_checkpoint), &job, shape.vocab_size, 0, 0).unwrap();
        assert_eq!(checkpoints, 2 * 8_192 + 256);
        let quote = attempt_retention_quote_v1(Some(&profile), &job, shape.vocab_size, 2, 4_096).unwrap();
        assert!(base >= fixed_quote(0).unwrap());
        assert_eq!(quote - base, fixed_quote(2).unwrap() - fixed_quote(0).unwrap() + 4096);
        assert!(fixed_quote(PALW_WITNESS_MAX_CHUNKS_V1 + 1).is_err());
        assert_eq!(quote - base, 3 * PALW_WITNESS_CHUNK_BYTES_V1 + 4 + 2 * 32 + 4_096);
    }

    #[test]
    fn quotes_the_ordinary_ir_fallback_and_rejects_unrepresentable_values() {
        let shape = base0_profile_v1(PALW_RC_BASE0_GEOMETRY).unwrap();
        let job = rc_job_context(&shape, 16, 4);
        let known = attempt_retention_quote_v1(None, &job, shape.vocab_size, 0, 0).unwrap();
        let unknown = attempt_retention_quote_v1(None, &job, 0, 0, 0).unwrap();
        assert!(known > TIR_DENSE_CAPTURE_BYTES_V1 as u64 && unknown > known);
        assert!(attempt_retention_quote_v1(None, &job, 0, PALW_WITNESS_MAX_CHUNKS_V1 + 1, 0).is_err());
        assert_eq!(attempt_retention_quote_v1(None, &job, 0, 0, u64::MAX), Err(TOO_LARGE));
        let oversized = PalwJobContextV2 { exact_decode_tokens: u32::MAX, ..job };
        assert_eq!(attempt_retention_quote_v1(None, &oversized, u32::MAX, 0, 0), Err(TOO_LARGE));
    }
}
