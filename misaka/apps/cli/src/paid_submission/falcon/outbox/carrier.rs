//! The original fee output and management policy are public. Keep them
//! apart from the payer seed and from any later account generation.
use super::*;
use kaspa_consensus_core::{
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN, p2pkh_mldsa87_payload},
    pq_accounts::LaunchRules,
    tx::{Transaction, UtxoEntry},
};
use kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier_with_quote;
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use misaka_pq_auth::account::{AccountPolicy, COMMAND_MAGIC};

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(in crate::paid_submission::falcon) struct CarrierReview {
    #[serde(deserialize_with = "Deserialize::deserialize")]
    prior: Option<Authority>,
    output: String,
    // Needed to recover the hold even if the signing result was lost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) point: Option<kaspa_consensus_core::tx::TransactionOutpoint>,
    accepting_daa: u64,
    cap: u64,
}

impl CarrierReview {
    pub(in crate::paid_submission::falcon) fn new(prior: Option<Authority>, fee: &paid_hex64::Funding) -> Result<Self, CliError> {
        Ok(Self {
            prior, output:serde_json::to_string(&fee.output).map_err(error)?,
            point:Some(fee.point), accepting_daa:fee.accepting_daa, cap:fee.approved_fee_cap(),
        })
    }

    fn successor(
        &self, network: Hash64, owner: Hash64, daa: u64, rules: LaunchRules, raw: &[u8],
    ) -> Result<Authority, CliError> {
        let bad = || error("retained management command differs from the original authority");
        let prior = self.prior.map(|a| AccountPolicy {
            owner, generation:a.generation, key_commitment:a.key_commitment, require_both_for_spend:a.dual_required,
        });
        if daa < rules.activation_daa {
            return Err(bad());
        }
        if let Some((subject, expires)) = Registration::header(raw) {
            let mut next = self.prior.ok_or_else(bad)?;
            if subject != owner {
                return Err(bad());
            }
            let registration = Registration {
                schedule:rules.falcon.ok_or_else(bad)?, network, chain_id:EVM_CHAIN_ID,
                account:prior.ok_or_else(bad)?, address:internal_address(network, owner),
                prior:next.falcon.map(|(generation,key_digest)| Binding {generation,key_digest}), expires,
            };
            let binding = registration.verify(raw, daa).ok_or_else(bad)?;
            next.falcon = Some((binding.generation, binding.key_digest));
            return Ok(next);
        }
        let body = raw.strip_prefix(COMMAND_MAGIC).ok_or_else(bad)?;
        let (head, keys) = body.split_first_chunk::<66>().ok_or_else(bad)?;
        if &head[1..65] != owner.as_byte_slice() || head[65] > 1 {
            return Err(bad());
        }
        let dual = head[65] == 1;
        let (first, rest) = keys.split_at_checked(KEY_PAIR_BYTES).ok_or_else(bad)?;
        let (approval, rest) = rest.split_at_checked(SIGNATURE_PAIR_BYTES).ok_or_else(bad)?;
        let policy = match (head[0], prior) {
            (0, None) if rest.is_empty() => AccountPolicy::enroll(network, owner, None, first, approval, dual),
            (1, Some(old)) if rest.len() == KEY_PAIR_BYTES + SIGNATURE_PAIR_BYTES => {
                let (keys, possession) = rest.split_at(KEY_PAIR_BYTES);
                old.rotate(network, first, approval, keys, possession, dual)
            }
            _ => None,
        }.ok_or_else(bad)?;
        Ok(Authority {
            generation:policy.generation, key_commitment:policy.key_commitment, dual_required:policy.require_both_for_spend, falcon:None,
        })
    }

    pub(super) fn verify(
        &self, review: &account::Review<'_>, intent: &Intent, expected: Authority, tx: &Transaction,
    ) -> Result<serde_json::Value, CliError> {
        let bad = || error("saved carrier differs from the reviewed authority or fee");
        let registry = review.view.state.kernel_route().ok_or_else(bad)?;
        let network = Hash64::from_bytes(registry.header.policy.network_domain);
        let (name, generation) = if tx.payload.starts_with(BIND) {
            ("falcon-registration", self.prior.and_then(|a| a.falcon.map(|p| p.0)))
        } else {
            ("account", None)
        };
        let sequence = (name, self.prior.map(|a| a.generation), generation);
        if intent.slot != digest(&("account-client-v1", intent.genesis, intent.owner, sequence))?
            || tx.inputs.len() != 1 || self.point.is_some_and(|p| p != tx.inputs[0].previous_outpoint)
            || self.accepting_daa > intent.daa
        {
            return Err(bad());
        }
        let output: kaspa_rpc_core::RpcTransactionOutput = serde_json::from_str(&self.output).map_err(error)?;
        let payer = p2pkh_mldsa87_payload(&output.script_public_key).ok_or_else(bad)?;
        let input = &tx.inputs[0];
        // Extract only the trailing public key. verify_signed below checks
        // the complete push encoding, signature and unsigned envelope.
        let (_, key) = input.signature_script.split_last_chunk::<MLDSA87_PUBKEY_LEN>().ok_or_else(bad)?;
        let key = MLDSA87VerificationKey::new(*key);
        let entry = UtxoEntry::new(output.value, output.script_public_key.clone(), self.accepting_daa, false);
        let (prepared, quote) = prepare_holder_carrier_with_quote(
            &Config::new(review.node.params.clone()), &key, input.previous_outpoint, &entry, tx.payload.clone(), self.cap,
        ).map_err(error)?;
        let terms = (self.prior, faster_hex::hex_string(&tx.payload), payer, input.previous_outpoint, &output,
            self.accepting_daa, self.cap, quote.fee_sompi);
        if digest(&terms)? != intent.terms || self.successor(network, intent.owner, intent.daa, review.launch, &tx.payload)? != expected {
            return Err(bad());
        }
        prepared.verify_signed(tx).map_err(error)?;
        Ok(json!({"authorityVerified":true,"feeSignatureVerified":true,"feePayer":payer,
            "priorGeneration":self.prior.map(|a|a.generation.to_string()),"expectedGeneration":expected.generation.to_string(),
            "feeSompi":quote.fee_sompi.to_string(),"maximumFeeSompi":self.cap.to_string(),
            "inputValueSompi":output.value.to_string(),"inputDaa":self.accepting_daa.to_string()}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{mldsa87_primitives::p2pkh_mldsa87_spk, tx::TransactionOutpoint};

    #[test]
    fn carrier_review_retains_public_fee_terms_and_generation_without_the_seed_path() {
        let h = Hash64::from_u64_word;
        let original = Authority { generation:u64::MAX - 1, key_commitment:h(4), dual_required:false, falcon:Some((8,h(9))) };
        let output = kaspa_rpc_core::RpcTransactionOutput {
            value:9_007_199_254_740_993, script_public_key:p2pkh_mldsa87_spk(&h(2).as_bytes()), verbose_data:None,
        };
        let fee: paid_hex64::Funding = serde_json::from_value(json!({
            "point":TransactionOutpoint::new(h(1),2), "output":output, "accepting_daa":4,
            "payer_seed":"not-needed-for-history", "fee_cap":99,
        })).unwrap();
        let saved = CarrierReview::new(Some(original), &fee).unwrap();
        let json = serde_json::to_string(&saved).unwrap();
        assert!(!json.contains("payer_seed") && !json.contains("not-needed-for-history"));
        let restored: CarrierReview = serde_json::from_str(&json).unwrap();
        let exact: kaspa_rpc_core::RpcTransactionOutput = serde_json::from_str(&restored.output).unwrap();
        assert_eq!(exact.value, output.value);
        assert_eq!(exact.script_public_key, output.script_public_key);
        assert_eq!(restored.prior, Some(original));
        assert_eq!(restored.point, Some(fee.point));
        let mut legacy = serde_json::to_value(&saved).unwrap();
        legacy.as_object_mut().unwrap().remove("point");
        let old: CarrierReview = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(serde_json::to_value(&old).unwrap(), legacy);
        let mut changed = restored;
        changed.cap += 1;
        assert_ne!(digest(&saved).unwrap(), digest(&changed).unwrap());
        let mut missing = serde_json::to_value(&saved).unwrap();
        missing.as_object_mut().unwrap().remove("prior");
        assert!(serde_json::from_value::<CarrierReview>(missing).is_err());
    }
}
