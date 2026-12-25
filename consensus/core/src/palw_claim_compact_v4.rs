//! Reserved compact V4 wire shapes, fingerprint and rejection checks (PRINCIPLES §8).
//! No profile ever armed this fence. Keep the auxiliary table number and the
//! archive key stable. A row in this table invalidates restored state.
use crate::config::params::{ForkActivation, Params};
use crate::palw_mode_v2::PalwModeV2Error;
use borsh::{BorshDeserialize, BorshSerialize};
use misaka_palw_kernel::hash::{Digest, object_id};

/// Kernel-route aux table 138 (grepped free: ≤136 allocated, 137 is material release recovery V2). Retired, read-only.
pub const PAID_CLAIM_COMPACT_V4: u8 = 138;
pub const COMPACT_PROOF_BINDING_PREFIX_V4: u8 = 0x50;
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct PalwClaimCompactPolicyV4 {
    pub max_contracts: u32,
    pub maximum_opening_bytes: u64,
    pub maximum_proof_bytes: u64,
    pub maximum_verifier_work: u128,
    pub maximum_stream_words: u64,
    pub require_independent_review: bool,
}
impl PalwClaimCompactPolicyV4 {
    pub fn id(&self) -> Digest {
        object_id(b"MISAKA/PALW/CLAIM-COMPACT-POLICY/V4", self)
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.max_contracts == 0
            || self.max_contracts > 65_536
            || self.maximum_opening_bytes == 0
            || self.maximum_opening_bytes > 64 * 1024 * 1024
            || self.maximum_proof_bytes == 0
            || self.maximum_proof_bytes > 64 * 1024 * 1024
            || self.maximum_verifier_work == 0
            || self.maximum_stream_words == 0
        {
            return Err("compact V4 needs finite named native capacities".into());
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PalwClaimCompactFenceV4 {
    pub activation: ForkActivation,
    pub policy: PalwClaimCompactPolicyV4,
}
impl Params {
    pub fn validate_palw_claim_compact_v4(&self) -> Result<(), PalwModeV2Error> {
        if let Some(f) = self.palw_claim_compact_v4 {
            f.policy.validate().map_err(PalwModeV2Error::InvalidOwned)?;
            // Retired (PRINCIPLES §8): no network, private profile or calibration world configures this fence again.
            return Err(PalwModeV2Error::InvalidOwned(crate::palw_claim_compact_v1::PALW_COMPACT_CONTRACT_RETIRED_REASON_V1.into()));
        }
        Ok(())
    }
    /// Keep the reserved field in the profile fingerprint.
    pub fn sync_palw_claim_compact_v4(&mut self) {
        if let crate::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &mut self.palw_consensus_mode {
            bundle.state = bundle.state.clone().with_claim_compact_v4(self.palw_claim_compact_v4);
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct PalwPaidCompactContractV4 {
    pub registration: misaka_palw_kernel::claim_compact_v1::native_v4::CompactClaimRegistrationV4,
    pub registered_daa: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct PalwPaidCompactProofBindingV4 {
    pub version: u16,
    pub enrollment: Digest,
    pub round: u32,
    pub plan: Digest,
    pub seed: Digest,
    pub proof_root: Digest,
    /// Canonical proof bytes are retained in authenticated native carriage;
    /// no pre-seed provider consent is silently extended to new transcript data.
    pub proof: misaka_palw_kernel::claim_compact_v1::native_v4::NativeCompactProofV4,
    pub producer: Digest,
    pub bound_daa: u64,
}
pub fn compact_proof_binding_key_v4(enrollment: Digest, round: u32) -> Vec<u8> {
    let id = misaka_palw_kernel::claim_interactive_v3::round_id_v3(enrollment, round);
    [vec![COMPACT_PROOF_BINDING_PREFIX_V4], id.to_vec()].concat()
}

impl crate::palw_kernel_route_v1::PalwKernelRouteStateV1 {
    pub(crate) fn reject_compact_rows_v4(&self) -> Result<(), crate::palw_state_v2::PalwStateV2Error> {
        let range = (PAID_CLAIM_COMPACT_V4, Vec::new())..(PAID_CLAIM_COMPACT_V4 + 1, Vec::new());
        if self.aux.range(range).next().is_some() {
            return Err(crate::palw_state_v2::PalwStateV2Error::CarriageInconsistent(
                "compact V4: retired compact V4 table holds a row".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod retirement_tests {
    use super::*;
    use crate::config::params::{DEVNET_PARAMS, MAINNET_PARAMS, SIMNET_PARAMS, TESTNET_PARAMS};

    fn policy() -> PalwClaimCompactPolicyV4 {
        PalwClaimCompactPolicyV4 {
            max_contracts: 1,
            maximum_opening_bytes: 1,
            maximum_proof_bytes: 1,
            maximum_verifier_work: 1,
            maximum_stream_words: 1,
            require_independent_review: true,
        }
    }

    /// PRINCIPLES §8: no preset carries the fence, and configuring it at all — dormant or armed — is refused.
    #[test]
    fn compact_v4_is_retired_on_every_preset_and_refused_when_configured() {
        for preset in [&MAINNET_PARAMS, &TESTNET_PARAMS, &SIMNET_PARAMS, &DEVNET_PARAMS] {
            assert!(preset.palw_claim_compact_v4.is_none());
            assert!(preset.validate_palw_claim_compact_v4().is_ok());
        }
        for activation in [ForkActivation::never(), ForkActivation::new(0)] {
            let mut params = TESTNET_PARAMS.clone();
            params.palw_claim_compact_v4 = Some(PalwClaimCompactFenceV4 { activation, policy: policy() });
            assert!(params.validate_palw_claim_compact_v4().is_err(), "retired compact V4 accepted at {activation:?}");
        }
    }

    /// The renumbered table is 138 and distinct from RFC-0016's telemetry table 135.
    #[test]
    fn compact_v4_table_is_138() {
        assert_eq!(PAID_CLAIM_COMPACT_V4, 138);
        assert_ne!(PAID_CLAIM_COMPACT_V4, crate::palw_rfc0016_v1::ledger::PALW_RFC0016_TELEMETRY_TABLE_V1);
    }

    #[test]
    fn retired_table_rejects_any_row_without_decoding_adjacent_tables() {
        let policy = crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(
            crate::Hash64::from_bytes([1; 64]),
            crate::Hash64::from_bytes([2; 64]),
        );
        let mut route = crate::palw_kernel_route_v1::PalwKernelRouteStateV1::new(policy, None, Default::default());
        for table in [137, 139] {
            route.aux.insert((table, vec![]), vec![0xff]);
        }
        for key in [vec![], vec![0; 64], compact_proof_binding_key_v4([3; 64], 1), vec![0xff; 80]] {
            assert!(route.reject_compact_rows_v4().is_ok());
            let entry = (138, key);
            route.aux.insert(entry.clone(), vec![]);
            assert!(route.reject_compact_rows_v4().is_err());
            route.aux.remove(&entry);
        }
    }
}
