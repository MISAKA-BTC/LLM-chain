//! A single isolated, recipient-funded carrier. The recipient signs the
//! outer transaction. Neither service consent nor any other output moves.
use super::*;
use kaspa_consensus_core::config::params::Params;
use sha2::{Digest,Sha256};

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all="camelCase", deny_unknown_fields)]
pub(super) struct Grant {
    version: u8,
    genesis: Hash64,
    consensus_params: kaspa_consensus_core::Hash,
    consensus_schedule: kaspa_consensus_core::Hash,
    recipient: Hash64,
    claim: Hash64,
    income: Hash64,
    input: TransactionOutpoint,
    amount_sompi: u64,
    accepted_daa: u64,
    parent: Hash64,
    offer: Hash64,
    model: Hash64,
    lease: Hash64,
    sequence: u64,
    candidate_daa: u64,
    maximum_fee_sompi: u64,
}

pub(super) fn read(a: &JobArgs) -> Result<Option<Grant>,CliError> {
    match (&a.income_carrier_grant,&a.income_carrier_sha256,&a.income_carrier_key_file,a.reinvest_claim) {
        (None,None,None,_) => Ok(None),
        (Some(path),Some(pin),Some(_),Some(_)) => {
            let raw = crate::natural_target::read_bounded(path,8192)?;
            if &faster_hex::hex_string(&Sha256::digest(&raw)) != pin {
                return Err(fail("different recipient carrier grant"));
            }
            serde_json::from_slice(&raw).map(Some).map_err(fail)
        }
        _ => Err(fail("incomplete recipient carrier authorization")),
    }
}

impl Grant {
    pub(super) fn check(&self, params: &Params, offer: &JobOfferV1, inputs: &witness::Inputs,
                        daa: u64, public: &[u8]) -> Result<(),CliError> {
        let key: &[u8;2592] = public.try_into().map_err(|_|fail("wrong carrier key extent"))?;
        if !params.is_paid_split_genesis() || self.version != 1 || self.genesis != params.genesis.hash
            || self.consensus_params != params.consensus_params_id() || self.consensus_schedule != params.consensus_schedule_id()
            || self.recipient != kaspa_hashes::blake2b_512_address_payload(key) || key == &offer.original_fee.payer_key
            || self.parent != offer.source_anchor || self.offer != offer.id() || self.model != offer.job.class_id
            || self.lease != offer.lease || self.sequence != offer.cycle_sequence
            || self.candidate_daa != daa || daa.checked_sub(self.accepted_daa).is_none_or(|age| age < params.coinbase_maturity())
            || inputs.reinvestment != Some((self.claim,self.income)) || self.input != inputs.point
            || self.amount_sompi != inputs.entry.amount || self.accepted_daa != inputs.entry.block_daa_score
            || self.maximum_fee_sompi != inputs.maximum || inputs.fee == 0 || inputs.fee > inputs.maximum
            || inputs.maximum >= self.amount_sompi {
            return Err(fail("recipient grant does not authorize this exact mature income and successor carrier"));
        }
        Ok(())
    }
}
