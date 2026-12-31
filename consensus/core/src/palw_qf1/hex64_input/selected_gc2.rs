//! Reopen one selected GC2 Original under its immutable signed runtime.
//! These values are local replay owners, never deserialized authority.
use super::{RegisteredDecoder, certified_hex64_program};
use crate::{
    Hash64,
    block::Block,
    palw_gc2::runtime::{DerivedInput, Runtime, SEED_TOKENS, reserve_input_workspace},
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_native_resource_v1::{NativeCoverageV1, NativeDecodeErrorV1, NativeDemandLeaseV1},
    palw_qf1::readout_court::ReadoutRegistration,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{exec_registration::ExecRegistration, qf1_original_carrier::Qf1OriginalCarrier},
    palw_tir_class_v1::{PALW_TIR_CLASS_VERSION_V1, PalwTirClassV1},
};

pub(crate) struct SelectedGc2Input {
    pub(crate) decoder: RegisteredDecoder,
    input: DerivedInput,
    // Last field: the input owner is dropped before its native reservation.
    _workspace: Option<NativeDemandLeaseV1>,
}

impl SelectedGc2Input {
    pub(crate) fn open(
        state: &PalwChainStateV2,
        reference: Moe2AwardReference,
        original_block: Hash64,
        original: &Qf1OriginalCarrier<'_>,
        close: &Block,
        descriptor: Hash64,
        registration: &ExecRegistration<'_>,
    ) -> Result<Self, NativeDecodeErrorV1<&'static str>> {
        use NativeDecodeErrorV1::{Decode, Resource};
        if registration.gc2_terms.is_none() {
            return Err(Decode("legacy Original cannot use GC2 replay"));
        }
        let opening = original
            .gc2
            .as_ref()
            .and_then(|annex| annex.job_tokens.as_ref())
            .ok_or(Decode("selected GC2 Original requires its original O2 prompt"))?;
        if opening.count() != registration.job_tokens {
            return Err(Decode("GC2 replay prompt count differs from the signed slot"));
        }
        let (_, record) = ReadoutRegistration::from_native(state, registration).map_err(Decode)?;
        let (layout, base, frame) = certified_hex64_program(close, descriptor).map_err(Decode)?;
        let mut workspace = reserve_input_workspace(&record.program, layout, registration.job_tokens).map_err(Resource)?;
        record.check_program_v1().map_err(Decode)?;
        if record.prim_set_id != crate::palw_tir_v1::palw_tir_prim_set_id_v1() {
            return Err(Decode("GC2 replay differs from the registered TIR v1 primitive set"));
        }
        let class = PalwTirClassV1 {
            version: PALW_TIR_CLASS_VERSION_V1,
            program: record.program.as_ref().clone(),
            layout: borsh::from_slice(layout).map_err(|_| Decode("invalid selected GC2 layout opening"))?,
            tokenizer_id: record.tokenizer_id,
        };
        if class.layout_digest() != record.layout_digest {
            return Err(Decode("GC2 replay layout differs from the original registered class"));
        }
        let unavailable = || {
            Resource(NativeCoverageV1::unsupported::<Self>(
                "selected GC2 Court replay",
                "authenticated Original source/profile is unavailable",
            ))
        };
        let profile = state.gc2_original_profile(reference.claim).map_err(|_| unavailable())?.ok_or_else(unavailable)?;
        let runtime = Runtime::from_verified_registration(profile, registration, &class, base, frame)
            .map_err(|_| Decode("GC2 replay runtime differs from the original signed contract"))?;
        let job = opening.read_for_registration_native_v1(registration).map_err(|error| match error {
            crate::palw_gc2::original::OriginalOpeningError::Capacity => {
                Resource(NativeCoverageV1::unsupported::<Self>("selected GC2 Court replay", "O2 prompt allocation unavailable"))
            }
            crate::palw_gc2::original::OriginalOpeningError::Invalid(why) => Decode(why),
        })?;
        let input = runtime.derive_selected_input(state, reference, original_block, original, &job).map_err(runtime_error)?;
        let decoder = runtime.decoder().clone();
        if decoder.descriptor != descriptor
            || input.container_label() != reference.attempt
            || input.tokens().get(SEED_TOKENS as usize..) != Some(job.as_slice())
        {
            return Err(Decode("GC2 replay input or container label differs from the selected Original"));
        }
        if let Some(owner) = &mut workspace {
            owner.materialized_v1();
        }
        Ok(Self { decoder, input, _workspace: workspace })
    }

    pub(crate) fn tokens(&self) -> &[u32] {
        self.input.tokens()
    }
    pub(crate) fn canonical_attempt(&self) -> Hash64 {
        self.input.canonical_attempt()
    }
    pub(crate) fn work_key(&self) -> Hash64 {
        self.input.work_key()
    }
    pub(crate) fn commitment(&self, label: &[u8; 32]) -> Result<(u64, Hash64), &'static str> {
        if self.input.container_label() != *label {
            return Err("GC2 replay container label differs from its full attempt");
        }
        Ok(self.input.input_commitment(self.decoder.descriptor))
    }
    pub(crate) fn check_job(&self, job: &[u32]) -> Result<(), &'static str> {
        if self.input.tokens().get(SEED_TOKENS as usize..) != Some(job) {
            return Err("GC2 replay job differs from the original O2 opening");
        }
        Ok(())
    }
    pub(crate) fn check_job_bytes(&self, bytes: &[u8]) -> Result<(), &'static str> {
        let job = self.input.tokens().get(SEED_TOKENS as usize..).ok_or("short GC2 selected input")?;
        if job.len().checked_mul(4) != Some(bytes.len())
            || !bytes.chunks_exact(4).map(|bytes| u32::from_le_bytes(bytes.try_into().expect("fixed token"))).eq(job.iter().copied())
        {
            return Err("GC2 work disclosure differs from the original O2 opening");
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn fixture() -> Self {
        let (decoder, input) = crate::palw_gc2::runtime::selected_input_fixture_for_court_v1();
        Self { decoder, input, _workspace: None }
    }
}

/// Existing certified-Original readers return static reasons. These two
/// failures concern authenticated local history, never candidate evidence.
pub(crate) fn authentication_error(why: &'static str) -> NativeDecodeErrorV1<&'static str> {
    match why {
        "inconsistent GC2 Original source" | "a first GC2 Original requires authenticated runtime input" => {
            NativeDecodeErrorV1::Resource(NativeCoverageV1::unsupported::<SelectedGc2Input>(
                "selected GC2 Court replay",
                "authenticated Original source is unavailable",
            ))
        }
        _ => NativeDecodeErrorV1::Decode(why),
    }
}

pub(crate) fn runtime_error(error: crate::palw_gc2::runtime::RuntimeError) -> NativeDecodeErrorV1<&'static str> {
    use crate::palw_gc2::runtime::RuntimeError;
    match error {
        RuntimeError::Capacity | RuntimeError::History => {
            NativeDecodeErrorV1::Resource(NativeCoverageV1::unsupported::<SelectedGc2Input>(
                "selected GC2 Court replay",
                "original runtime capacity or authenticated history unavailable",
            ))
        }
        _ => NativeDecodeErrorV1::Decode("GC2 replay differs from its immutable full-width Original"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_gc2_input_binds_full_attempt_and_exact_original_prompt() {
        let selected = SelectedGc2Input::fixture();
        let label = crate::palw_gc2::container_attempt_label(selected.canonical_attempt());
        assert_eq!(selected.commitment(&label).unwrap().0, 67);
        assert!(selected.commitment(&[0; 32]).is_err());
        let bytes: Vec<_> = [270u32, 271, 272].into_iter().flat_map(u32::to_le_bytes).collect();
        selected.check_job_bytes(&bytes).unwrap();
        let mut changed = bytes.clone();
        changed[8] ^= 1;
        assert!(selected.check_job_bytes(&changed).is_err());
        assert!(selected.check_job_bytes(&bytes[..bytes.len() - 1]).is_err());
    }

    #[test]
    fn selected_gc2_capacity_and_missing_history_do_not_become_invalid_filing() {
        use crate::palw_gc2::runtime::RuntimeError;
        for why in [RuntimeError::Capacity, RuntimeError::History] {
            assert!(matches!(runtime_error(why), NativeDecodeErrorV1::Resource(_)));
        }
        for why in [RuntimeError::Input, RuntimeError::Binding, RuntimeError::Geometry, RuntimeError::Signature] {
            assert!(matches!(runtime_error(why), NativeDecodeErrorV1::Decode(_)));
        }
        assert!(matches!(authentication_error("inconsistent GC2 Original source"), NativeDecodeErrorV1::Resource(_)));
        assert!(matches!(authentication_error("incorrect Original reference"), NativeDecodeErrorV1::Decode(_)));
    }
}
