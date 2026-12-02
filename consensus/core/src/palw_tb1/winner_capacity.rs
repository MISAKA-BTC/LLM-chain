//! Non-contextual native block Mass for the fee-funded stages of a qualified
//! HEX64 attempt. Each stage's carriers are included together. The actual
//! transaction's UTXO storage mass remains checked at inclusion.
use crate::{
    config::params::Params,
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN, p2pkh_mldsa87_spk},
    palw_model_market_v1::moe2::award_reference::LENGTH,
    palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22},
    palw_tb1::qf1_original_carrier::QF1_ORIGINAL_BODY_BYTES,
};

/// The testnet-12 registration cut, difficulty snapshot and measured
/// dedicated stock take effect together. A partial rollout cannot admit work.
#[derive(Clone, Copy)]
pub struct WinnerRegistrationPolicy {
    pub activation_daa: u64,
    pub difficulty_snapshot: crate::Hash64,
    pub target: [u8; 33],
    pub material_stock_bytes: u64,
}

pub const TESTNET12_WINNER_REGISTRATION: Option<WinnerRegistrationPolicy> = None;

pub const TESTNET12_WINNER_MATERIAL_STOCK_BYTES: Option<u64> = match TESTNET12_WINNER_REGISTRATION {
    Some(policy) => Some(policy.material_stock_bytes),
    None => None,
};

/// One funded lifecycle transaction, one ML-DSA-87 input and one change output.
pub(super) fn funded_control_envelope() -> NativeCarrierEnvelopeV22 {
    let signature = MLDSA87_SIGNATURE_LEN as u64;
    let key = MLDSA87_PUBKEY_LEN as u64;
    NativeCarrierEnvelopeV22 {
        max_payload_bytes: 0,
        max_inputs: 1,
        max_outputs: 1,
        // Two PUSHDATA2 prefixes, signature+sighash and public key.
        max_signature_script_bytes: 3 + signature + 1 + 3 + key,
        max_output_script_bytes: p2pkh_mldsa87_spk(&[0; 64]).script().len() as u64,
        max_sig_ops: 1,
        max_storage_mass: 0,
    }
}

pub fn winner_stage_masses(
    params: &Params,
    context_bytes: usize,
    job_tokens: u32,
    trace_leaves: u64,
) -> Result<[(&'static str, u64, u64); 6], &'static str> {
    if trace_leaves == 0 {
        return Err("empty winner Trace");
    }
    let signature = MLDSA87_SIGNATURE_LEN as u64;
    let key = MLDSA87_PUBKEY_LEN as u64;
    let reference = LENGTH as u64;
    let original_reference = reference.checked_add(context_bytes as u64).ok_or("winner reference overflow")?;
    let depth = trace_leaves.checked_next_power_of_two().ok_or("winner Trace depth exceeds wire")?.ilog2() as usize;
    // Court can require a committed record even when the producer's computation was incorrect.
    let material_reply = super::panel_material::material_reply_max_bytes(depth) as u64;
    let original = [8 + QF1_ORIGINAL_BODY_BYTES as u64 + signature, original_reference, 8 + 64 + 4 + signature];
    let panel = [8 + key + signature, reference];
    let request = [8 + 8 + key + signature, reference];
    let reply = [material_reply, reference];
    let final_packets = [8, reference, 8 + 4 * u64::from(job_tokens)];
    let native = NativeCarriageMassParamsV22::from_consensus_params(params);
    let envelope = funded_control_envelope();
    let stage = |name, payloads: &[u64]| {
        let mut compute = 0u64;
        let mut transient = 0u64;
        for &size in payloads {
            let mass = native
                .non_contextual_envelope(&NativeCarrierEnvelopeV22 { max_payload_bytes: size, ..envelope })
                .map_err(|_| "invalid winner carrier Mass envelope")?;
            compute = compute.checked_add(mass.compute_mass).ok_or("winner stage Mass overflow")?;
            transient = transient.checked_add(mass.transient_mass).ok_or("winner stage Mass overflow")?;
        }
        if compute.max(transient) > native.max_block_mass {
            return Err("winner stage exceeds native block Mass");
        }
        Ok((name, compute, transient))
    };
    Ok([
        stage("original", &original)?,
        stage("panelApproval", &panel)?,
        stage("materialRequest", &request)?,
        stage("materialReply", &reply)?,
        stage("final", &final_packets)?,
        stage("panelMismatch", &[super::panel_mismatch::TAG.len() as u64 + 1 + 64 + key + signature, reference])?,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn each_stage_must_fit_together_in_one_native_block() {
        let mut params = crate::config::params::TESTNET_PARAMS.clone();
        let stages = winner_stage_masses(&params, 4000, 100, 102).unwrap();
        // The existing testnet funding-carrier measurement has 37,575
        // compute / 107,460 transient Mass at 19,374 payload bytes.
        let panel_payloads = 8 + 2592 + 4627 + LENGTH as u64;
        assert_eq!(
            stages[1],
            ("panelApproval", 2 * (37_575 - 19_374) + panel_payloads, 2 * (107_460 - 4 * 19_374) + 4 * panel_payloads)
        );
        // The production Court decoder accepts a 4096-byte record. A committed
        // record can exceed the honest End size while still requiring service.
        let max_reply = 8 + 64 + 2 + 4096 + 7 * 64;
        let reply_bytes = max_reply + LENGTH as u64;
        assert_eq!(stages[3], ("materialReply", 2 * (37_575 - 19_374) + reply_bytes,
            2 * (107_460 - 4 * 19_374) + 4 * reply_bytes));
        assert_eq!(stages[5].1 - stages[1].1, 65);
        assert_eq!(stages[5].2 - stages[1].2, 4 * 65);
        let peak = stages.iter().map(|&(_, c, t)| c.max(t)).max().unwrap();
        params.max_block_mass = peak;
        assert_eq!(winner_stage_masses(&params, 4000, 100, 102).unwrap(), stages);
        params.max_block_mass = peak - 1;
        assert!(winner_stage_masses(&params, 4000, 100, 102).is_err());
    }
}
