//! Local fee authority shared by producer startup and offline input inspection.
use kaspa_consensus_core::{Hash64, tx::TransactionOutpoint};
use serde::{Deserialize, Serialize};

/// Source selection is coinbase metadata. A source-only producer has no lifecycle debit authority.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    SourceRequestsOnly,
    /// Keyed BLAKE2b-512 of the complete Borsh lifecycle payload (version and object).
    LifecyclePayloads(Vec<Hash64>),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub purpose: Purpose,
    pub genesis: Hash64,
    pub original: TransactionOutpoint,
    pub not_before_daa: u64,
    pub expires_daa: u64,
    pub maximum_transactions: u32,
    pub maximum_fee_sompi: u64,
    pub maximum_total_fee_sompi: u64,
}

impl Policy {
    pub fn validate(&self, genesis: Hash64, original: TransactionOutpoint) -> Result<(), String> {
        let permitted_limits = match &self.purpose {
            Purpose::SourceRequestsOnly => {
                self.maximum_transactions == 0 && self.maximum_fee_sompi == 0 && self.maximum_total_fee_sompi == 0
            }
            Purpose::LifecyclePayloads(payloads) => {
                !payloads.is_empty()
                    && (1..=4096).contains(&self.maximum_transactions)
                    && self.maximum_fee_sompi > 0
                    && self.maximum_total_fee_sompi >= self.maximum_fee_sompi
                    && self.maximum_total_fee_sompi < u64::MAX
            }
        };
        if self.original != original
            || self.genesis != genesis
            || self.not_before_daa >= self.expires_daa
            || self.expires_daa == u64::MAX
            || !permitted_limits
        {
            return Err("invalid finite carrier policy or different configured genesis/original".into());
        }
        Ok(())
    }
}
