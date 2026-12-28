//! Existing Falcon CALL and the existing whole-POSITION claim action. No
//! migration right follows from an address reservation or an EVM balance.
use super::*;
use kaspa_consensus_core::{
    evm::model_market::{MISAKA_MODEL_WRITER, evm_holder_v1, send_action_claim_legacy_position_calldata},
    pq_accounts::wallet::Snapshot,
};
use serde_json::Value;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Claim {
    model: Hash64,
    recipient: Hash64,
}

impl Call {
    pub(super) fn target(&self, network: Hash64) -> Result<([u8; 20], Vec<u8>, [u8; 32]), CliError> {
        let value = decode(&self.value)?.try_into().map_err(|_| error("expected 32-byte value"))?;
        if let Some(owner) = self.recipient_owner {
            if self.legacy_position.is_some() || self.destination.is_some() || self.calldata.is_some()
                || owner == Hash64::default() || value == [0; 32]
            {
                return Err(error("an account payment requires one full recipient owner and positive value"));
            }
            return Ok((internal_address(network, owner), vec![], value));
        }
        match (&self.legacy_position, &self.destination, &self.calldata) {
            (None, Some(to), Some(data)) => Ok((
                decode(to)?.try_into().map_err(|_| error("invalid destination"))?, decode(data)?, value,
            )),
            (Some(claim), None, None) if value == [0; 32] && ![claim.model, claim.recipient].contains(&Hash64::default()) => Ok((
                MISAKA_MODEL_WRITER.as_bytes(),
                send_action_claim_legacy_position_calldata(&claim.model, &claim.recipient), value,
            )),
            _ => Err(error("use either destination and calldata, or one zero-value legacyPosition claim")),
        }
    }
}

impl Claim {
    pub(super) async fn review(&self, review: &account::Review<'_>, row: &Snapshot) -> Result<Value, CliError> {
        let fences = review.node.params.palw_evm_market_fences_at(review.daa);
        let parent = &review.view.state;
        let holder = evm_holder_v1(EVM_CHAIN_ID, &row.address);
        let whole = parent.model_position(&self.model, &holder);
        if !fences.evm_active || !fences.legacy_position_claim || !parent.moe3_legacy_market_migrated(self.model)
            || parent.moe3_legacy_market_pending(self.model) || whole == 0
        {
            return Err(error("legacy POSITION migration requires the active writer and a migrated market with confirmed holdings"));
        }
        let detail = review.detail(row, review.pinned).await?
            .ok_or_else(|| error("selected POSITION inventory unavailable; refresh before reviewing a migration"))?;
        if !detail.positions.iter().any(|p| p.model == self.model && p.whole == whole && p.market_migrated && !p.market_pending) {
            return Err(error("legacy POSITION inventory changed after the authenticated parent"));
        }
        Ok(json!({
            "model":self.model, "requestedRecipient":self.recipient, "holder":holder,
            "allRemainingAtExecution":true, "observedWhole":whole.to_string(),
            "selected":review.pinned, "inventoryRoot":detail.state_root, "creditedAtoms":null
        }))
    }
}

// authorize() checks the live boundary but its EvmRequest projection omits
// expires. Compare this signed V2 field to the original manifest as well.
pub(super) fn matches_expiry(raw: &[u8], expires: u64) -> bool {
    const BEFORE_EXPIRY: usize = 64 + 8 + 8 + 4 + 64 + 8 + 8 + 20 + 8;
    raw.strip_prefix(MAGIC).and_then(|body| body.get(BEFORE_EXPIRY..BEFORE_EXPIRY + 8))
        == Some(expires.to_be_bytes().as_slice())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_call_selects_only_the_canonical_writer_and_exact_deadline() {
        let h = Hash64::from_u64_word;
        let mut call = Call {
            nonce: 7, expires: 9_007_199_254_740_993, destination: None, calldata: None,
            gas_limit: 100_000, value: "00".repeat(32), priority_fee: 0, max_fee: 2,
            recipient_owner: None, legacy_position: Some(Claim { model:h(3), recipient:h(9) }),
        };
        let (writer, data, value) = call.target(h(8)).unwrap();
        assert_eq!(writer, MISAKA_MODEL_WRITER.as_bytes());
        assert_eq!(data, send_action_claim_legacy_position_calldata(&h(3), &h(9)));
        assert_eq!(value, [0; 32]);
        call.destination = Some("00".repeat(20));
        assert!(call.target(h(8)).is_err());
        call.destination = None;
        call.value = "01".repeat(32);
        assert!(call.target(h(8)).is_err());
        call.recipient_owner = Some(h(12));
        assert!(call.target(h(8)).is_err());
        call.legacy_position = None;
        let (receiver, input, amount) = call.target(h(8)).unwrap();
        assert_eq!(receiver, internal_address(h(8), h(12)));
        assert!(input.is_empty());
        assert_eq!(amount, [1; 32]);
        assert_ne!(receiver, call.target(h(7)).unwrap().0);
        let mut wire = MAGIC.to_vec();
        wire.resize(200, 0);
        wire.extend_from_slice(&call.expires.to_be_bytes());
        assert!(matches_expiry(&wire, call.expires));
        assert!(!matches_expiry(&wire, call.expires - 1));
        assert!(!matches_expiry(&wire[..207], call.expires));
    }
}
