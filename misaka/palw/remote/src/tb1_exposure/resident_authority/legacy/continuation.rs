//! An additional local restriction on a signed payment policy. This never
//! replaces duty-key authorization, renews a parent, or creates spending room.
use super::*;

pub const DOMAIN: &[u8] = b"MISAKA/TB1/isolated/continuation/v1";
pub const FILE: &str = "tb1-continuation-v1.json";

#[derive(Clone, Debug, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct ContinuationTermsV1 {
    pub version: u16,
    pub genesis: Hash64,
    pub payer: Hash64,
    /// Commits to the network, fee plan, sources and cumulative limits.
    pub operation_policy: Hash64,
    /// Identity of the independently owner- and worker-signed duty mandate.
    pub duty_policy: Hash64,
    pub not_before_daa: u64,
    pub expires_daa: u64,
    pub maximum_pending_actions: u32,
    pub maximum_pending_input_sompi: u64,
    pub protected_input_sompi: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedContinuationV1 {
    pub terms: ContinuationTermsV1,
    pub verification_key_hex: String,
    pub signature_hex: String,
}

impl ContinuationTermsV1 {
    pub fn validate(&self) -> io::Result<()> {
        if !cfg!(feature = "private-tb1-generation")
            || self.version != 1
            || self.genesis == kaspa_consensus_core::config::genesis::PALW_T12_GENESIS.hash
            || [self.genesis, self.payer, self.operation_policy, self.duty_policy].contains(&Hash64::default())
            || self.not_before_daa >= self.expires_daa
            || self.expires_daa == u64::MAX
            || self.maximum_pending_actions < 2
            || self.maximum_pending_actions as usize > OPERATION_MAX_ACTIONS
            || self.protected_input_sompi == 0
            || self.protected_input_sompi >= self.maximum_pending_input_sompi
            || self.maximum_pending_input_sompi == u64::MAX
        {
            return Err(invalid("invalid or non-isolated TB1 continuation"));
        }
        Ok(())
    }

    pub fn check_parent(&self, id: Hash64, parent: &AutonomousOperationPolicyV1) -> io::Result<()> {
        self.validate()?;
        parent.validate()?;
        if self.operation_policy != id
            || self.genesis != parent.genesis
            || self.payer != parent.payer
            || self.not_before_daa < parent.not_before_daa
            || self.expires_daa > parent.expires_daa
            || self.maximum_pending_actions > parent.maximum_actions
            || self.maximum_pending_input_sompi > parent.maximum_reserved_input_sompi
        {
            return Err(invalid("TB1 continuation differs from its original payer mandate"));
        }
        Ok(())
    }
}
