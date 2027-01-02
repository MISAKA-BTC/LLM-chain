//! Reconstruct the original local signing request without loading signing
//! keys, looking up today's fee inputs, dispatching or releasing a grant.
use super::*;
use crate::paid_submission::manual_job;
use kaspa_consensus_core::config::params::Params;

#[derive(serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Inputs {
    pub point: TransactionOutpoint,
    pub entry: UtxoEntry,
    pub fee: u64,
    pub maximum: u64,
    pub reward: Vec<u8>,
    pub reinvestment: Option<(Hash64, Hash64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_selected: Option<ordered::Previous>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant: Option<sponsor::Grant>,
}

type Terms<'a> = (Hash64, Hash64, Hash64, TransactionOutpoint, &'a UtxoEntry, u64, u64, &'a [u8]);

impl Inputs {
    pub(super) fn terms(&self, offer: &JobOfferV1) -> FundingTerms<Terms<'_>> {
        let terms =
            (offer.id(), offer.source_anchor, offer.lease, self.point, &self.entry, self.fee, self.maximum, self.reward.as_slice());
        if let Some(grant) = &self.grant {
            return FundingTerms::Sponsored { terms, grant: grant.clone(), after_selected: self.after_selected };
        }
        if let Some(after_selected) = self.after_selected {
            return FundingTerms::Ordered { terms, after_selected, reinvestment: self.reinvestment };
        }
        match self.reinvestment {
            Some((claim, income)) => FundingTerms::Reinvestment { terms, claim, income },
            None => FundingTerms::Ordinary(terms),
        }
    }
}

pub(in crate::minimal_services) fn verify(
    path: &Path,
    params: &Params,
    offer: &JobOfferV1,
    daa: u64,
    consent: &delivery::Consent,
) -> Result<Hash64, CliError> {
    let original: Inputs = manual_job::delivery_inputs(path)?;
    let reward: [u8; 2592] = original.reward.as_slice().try_into().map_err(|_| fail("invalid retained reward key extent"))?;
    let tx = manual_job::reviewed_packet(path, params.genesis.hash, offer, original.point, consent.bind(original.terms(offer)))?;
    if tx.inputs.len() != 1
        || tx.inputs[0].previous_outpoint != original.point
        || original.grant.is_none() && !tx.inputs[0].signature_script.ends_with(&offer.original_fee.payer_key)
        || original.fee > original.maximum
        || tx.outputs.len() != 1
        || tx.outputs[0].value.checked_add(original.fee) != Some(original.entry.amount)
        || tx.outputs[0].script_public_key != original.entry.script_public_key
    {
        return Err(fail("retained delivery payer, payment or original change differs"));
    }
    if let Some(grant) = &original.grant {
        let script = &tx.inputs[0].signature_script;
        grant.check(params,offer,&original,daa,&script[script.len().saturating_sub(2592)..])?;
    }
    let profile = params.palw_fast_final600_at(daa).ok_or_else(|| fail("missing Job profile at acceptance"))?;
    let decoded = kaspa_consensus_core::palw_fast_final600::offer::decode_and_verify(&tx.payload, &profile, |bond| {
        (*bond == offer.job.quote.funding_bond).then_some(reward)
    })
    .map_err(fail)?;
    if decoded != *offer {
        return Err(fail("the signed delivery offer differs from the selected contract"));
    }
    let mut unsigned = tx.clone();
    unsigned.inputs[0].signature_script.clear();
    unsigned.finalize();
    kaspa_pq_validator_core::palw_carrier::verify_retained_funded_transaction(unsigned, vec![original.entry], &tx).map_err(fail)?;
    Ok(tx.id())
}
