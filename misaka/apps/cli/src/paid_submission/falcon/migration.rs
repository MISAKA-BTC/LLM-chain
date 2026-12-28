//! Existing Falcon CALL and the existing whole-POSITION claim action. No
//! migration right follows from an address reservation or an EVM balance.
use super::*;
use kaspa_consensus_core::{
    evm::model_market::{MISAKA_MODEL_WRITER, evm_holder_v1, send_action_claim_legacy_position_calldata},
    pq_accounts::wallet::Snapshot,
};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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

// The writer transfers all remaining whole units. The signed payload binds
// model and recipient only, so store the observed quantity in the local review.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Inventory {
    claim: Claim,
    pub(super) holder: Hash64,
    pub(super) whole: u64,
    root: Hash64,
}

impl Inventory {
    pub(super) fn model(self) -> Hash64 { self.claim.model }

    pub(super) fn display(self, selected: Hash64) -> Value {
        json!({
            "model":self.claim.model, "requestedRecipient":self.claim.recipient, "holder":self.holder,
            "allRemainingAtExecution":true, "observedWhole":self.whole.to_string(),
            "selected":selected, "inventoryRoot":self.root, "creditedAtoms":null
        })
    }

    pub(super) fn matches(self, call: &EvmRequest<'_>, holder: Hash64) -> bool {
        self.whole > 0 && self.root != Hash64::default() && self.holder == holder
            && call.destination == Some(MISAKA_MODEL_WRITER.as_bytes()) && call.value == [0;32]
            && call.data == send_action_claim_legacy_position_calldata(&self.claim.model, &self.claim.recipient).as_slice()
    }

    pub(super) fn restore(self, previous: Option<Self>, original_whole: u64, same_tip: bool) -> Result<Option<Self>, CliError> {
        if self.whole == 0 || self.whole != original_whole
            || previous.is_some_and(|old| old.claim != self.claim || old.holder != self.holder || old.whole != self.whole
                || old.root == Hash64::default() || same_tip && old.root != self.root)
        {
            return Err(error("legacy POSITION inventory differs from the original review"));
        }
        // Keep the original root, or the exact earlier encoding that did
        // not store the additional inventory. Never synthesize a past root.
        Ok(previous)
    }
}

impl Claim {
    // Accept the same canonical writer packet whether the manifest used
    // legacyPosition or supplied its calldata directly.
    pub(super) fn direct(destination: [u8;20], data: &[u8], value: [u8;32]) -> Result<Option<Self>, CliError> {
        if destination != MISAKA_MODEL_WRITER.as_bytes() {
            return Ok(None);
        }
        let sample = send_action_claim_legacy_position_calldata(&Hash64::default(), &Hash64::default());
        let Some(fields) = data.strip_prefix(&sample[..72]) else { return Ok(None) };
        let bad = || error("invalid direct legacy POSITION claim");
        let (model, tail) = fields.split_first_chunk::<64>().ok_or_else(bad)?;
        let (recipient, _) = tail.split_first_chunk::<64>().ok_or_else(bad)?;
        let model = Hash64::from_bytes(*model);
        let recipient = Hash64::from_bytes(*recipient);
        if value != [0;32] || [model,recipient].contains(&Hash64::default())
            || data != send_action_claim_legacy_position_calldata(&model, &recipient).as_slice()
        {
            return Err(bad());
        }
        Ok(Some(Self { model, recipient }))
    }

    pub(super) async fn review(&self, review: &account::Review<'_>, row: &Snapshot) -> Result<Inventory, CliError> {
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
        Ok(Inventory { claim:*self, holder, whole, root:detail.state_root })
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
    fn raw_and_typed_legacy_claims_share_review_and_cannot_resume_after_an_inventory_change() {
        let h = Hash64::from_u64_word;
        let writer = MISAKA_MODEL_WRITER.as_bytes();
        let data = send_action_claim_legacy_position_calldata(&h(3), &h(4));
        let claim = Claim { model:h(3), recipient:h(4) };
        assert_eq!(Claim::direct(writer, &data, [0;32]).unwrap(), Some(claim));
        assert_eq!(Claim::direct([17;20], &data, [0;32]).unwrap(), None);
        assert!(Claim::direct(writer, &data, [1;32]).is_err());
        assert!(Claim::direct(writer, &data[..199], [0;32]).is_err());
        let mut dirty = data.clone();
        *dirty.last_mut().unwrap() = 1;
        assert!(Claim::direct(writer, &dirty, [0;32]).is_err());
        let original = Inventory { claim, holder:h(5), whole:45, root:h(6) };
        let current = Inventory { root:h(7), ..original };
        assert_eq!(current.restore(Some(original),45,false).unwrap(), Some(original));
        assert!(current.restore(Some(original),45,true).is_err());
        assert_eq!(current.restore(None,45,true).unwrap(), None);
        assert!(current.restore(None,44,false).is_err());
        assert!(current.restore(Some(Inventory { whole:44, ..original }),45,false).is_err());
        assert!(current.restore(Some(Inventory { holder:h(8), ..original }),45,false).is_err());
        let call = EvmRequest {
            nonce:1, destination:Some(writer), value:[0;32], gas_limit:50_000,
            max_fee:11, priority_fee:1, data:&data,
        };
        assert!(original.matches(&call,h(5)));
        assert!(!original.matches(&call,h(9)));
        let wrong = Inventory { claim:Claim { recipient:h(9), ..claim }, ..original };
        assert!(!wrong.matches(&call,h(5)));
        assert_eq!(original.display(h(8))["observedWhole"],"45");
        assert!(original.display(h(8))["creditedAtoms"].is_null());
    }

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
