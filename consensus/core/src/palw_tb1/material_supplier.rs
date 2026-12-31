//! A bonded participant may accept responsibility for the indexed openings of one
//! winning Original. The signer and the node paying to publish a reply may differ.
use super::{qf1_original_carrier::QF1_ORIGINAL_BODY_BYTES, winner_clock::Policy};
use crate::{
    Hash64,
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_state_v2::{PalwBondKeyV2, PalwChainStateV2},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};

use crate::tx::{Transaction, TransactionOutpoint, UtxoEntry};

pub(super) const FUNDED_TAG: &[u8; 8] = b"G14SUP02";
pub const FUNDED_DOMAIN: &[u8] = b"MISAKA/G14/Original/funded-material-supplier/v2";
const TAG: &[u8; 8] = b"G14SUP01";
pub const DOMAIN: &[u8] = b"MISAKA/G14/Original/indexed-material-supplier/v1";
pub const PAYLOAD_BYTES: usize = 8 + 68 + 4 * 8 + crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN;

#[derive(Clone, Copy, BorshSerialize, BorshDeserialize)]
pub struct SupplierTerms {
    pub bond: PalwBondKeyV2,
    pub lot: u64,
    pub principal: u64,
    pub maximum_total_fee: u64,
    pub max_until_exclusive: u64,
}

/// Native consensus policy selected for funded QF1 response turns. All
/// quantities enter the network identity and the supplier's own signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
pub struct AttributionPolicy {
    pub from_daa: u64,
    pub inclusion_delay_daa: u64,
    pub protected_pair_mass: u64,
    pub relay_sompi_per_kg: u64,
}

impl AttributionPolicy {
    pub fn valid(self, max_block_mass: u64) -> bool {
        self.from_daa < u64::MAX
            && self.inclusion_delay_daa > 0
            && self.relay_sompi_per_kg > 0
            && self.protected_pair_mass > 0
            && self.protected_pair_mass <= max_block_mass
    }
}

/// Dedicated response and reference transaction inputs, in that order. The
/// signer chooses both fees. The chain never derives them from a local quote.
#[derive(Clone, Copy, BorshSerialize, BorshDeserialize)]
pub struct SupplierFunding {
    pub attribution: AttributionPolicy,
    pub inputs: [TransactionOutpoint; 2],
    pub fees: [u64; 2],
    /// Reuse the two payer-change outputs only after an authenticated response.
    pub reuse_response_change: bool,
}

pub const FUNDED_PAYLOAD_BYTES: usize = PAYLOAD_BYTES + 4 * 8 + 2 * (64 + 4 + 8) + 1;

impl SupplierFunding {
    pub fn total_fee(self) -> Option<u64> {
        if self.inputs[0] == self.inputs[1] || self.fees.contains(&0) {
            return None;
        }
        self.fees[0].checked_add(self.fees[1])
    }

    /// One funded response and reference for every distinct admissible opening.
    /// Local contracts reuse signed payer change, including the last positive output.
    pub fn response_turns(self, terms: SupplierTerms, local: Option<super::winner_capacity::LocalEvidencePolicy>) -> Option<u64> {
        let turns = match local {
            None => 1,
            Some(p) if self.reuse_response_change && p.valid() => {
                u64::from(p.concurrent_cases).checked_mul(u64::from(p.openings_per_case))?
            }
            Some(_) => return None,
        };
        (self.total_fee()?.checked_mul(turns)? <= terms.maximum_total_fee).then_some(turns)
    }

    pub fn covers_registration(
        self,
        params: &crate::config::params::Params,
        state: &PalwChainStateV2,
        terms: SupplierTerms,
        local: super::winner_capacity::LocalEvidencePolicy,
        lookup: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
    ) -> bool {
        let Some(turns) = self.response_turns(terms, Some(local)) else { return false };
        let Some(amounts) = self.available(params, state, terms.bond, lookup) else { return false };
        super::winner_capacity::supplier_pair_turns_fit(params, amounts, self.fees, self.attribution, turns)
    }

    pub fn available(
        self,
        params: &crate::config::params::Params,
        state: &PalwChainStateV2,
        supplier: PalwBondKeyV2,
        mut lookup: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
    ) -> Option<[u64; 2]> {
        let pubkey = &state.bond(&supplier)?.pubkey;
        let payer = kaspa_hashes::blake2b_512_address_payload(pubkey);
        let script = crate::mldsa87_primitives::p2pkh_mldsa87_spk(&payer.as_bytes());
        let mut amounts = [0; 2];
        for (i, point) in self.inputs.iter().enumerate() {
            let entry = lookup(point)?;
            if entry.is_coinbase
                || entry.script_public_key != script
                || entry.amount <= self.fees[i]
                || state.bond(&PalwBondKeyV2(*point)).is_some()
            {
                return None;
            }
            amounts[i] = entry.amount;
        }
        super::winner_capacity::supplier_pair_fits(params, amounts, self.fees, self.attribution).then_some(amounts)
    }

    pub fn message(
        self,
        terms: SupplierTerms,
        chain: &[u8; 64],
        reference: &Moe2AwardReference,
        registration: &[u8; 64],
        body: &[u8; QF1_ORIGINAL_BODY_BYTES],
        policy: Policy,
    ) -> [u8; 64] {
        Sha3_512::new()
            .chain_update(FUNDED_DOMAIN)
            .chain_update(terms.message(chain, reference, registration, body, policy))
            .chain_update(borsh::to_vec(&self).expect("fixed supplier funding"))
            .finalize()
            .into()
    }

    pub fn payload(self, terms: SupplierTerms, signature: &MLDSA87Signature) -> Vec<u8> {
        [
            FUNDED_TAG.as_slice(),
            &borsh::to_vec(&terms).expect("fixed supplier terms"),
            &borsh::to_vec(&self).expect("fixed supplier funding"),
            signature.as_slice(),
        ]
        .concat()
    }
}

impl SupplierTerms {
    pub fn covers_liability(self, liability_until: u64) -> bool {
        self.lot > 0 && self.principal > 0 && self.maximum_total_fee > 0 && liability_until < self.max_until_exclusive
    }

    pub fn message(
        &self,
        chain: &[u8; 64],
        reference: &Moe2AwardReference,
        registration: &[u8; 64],
        body: &[u8; QF1_ORIGINAL_BODY_BYTES],
        policy: Policy,
    ) -> [u8; 64] {
        Sha3_512::new()
            .chain_update(DOMAIN)
            .chain_update(chain)
            .chain_update(reference.encode())
            .chain_update(registration)
            .chain_update(body)
            .chain_update(borsh::to_vec(&policy).expect("fixed Court policy"))
            .chain_update(borsh::to_vec(self).expect("fixed supplier terms"))
            .finalize()
            .into()
    }

    pub fn payload(&self, signature: &MLDSA87Signature) -> Vec<u8> {
        [TAG.as_slice(), &borsh::to_vec(self).expect("fixed supplier terms"), signature.as_slice()].concat()
    }
}

pub(crate) fn consent(
    state: &PalwChainStateV2,
    txs: &[Transaction],
    chain: &[u8; 64],
    reference: &Moe2AwardReference,
    registration: &[u8; 64],
    body: &[u8; QF1_ORIGINAL_BODY_BYTES],
    policy: Policy,
    liability_until: u64,
) -> Result<Option<(SupplierTerms, Option<SupplierFunding>)>, &'static str> {
    let mut found = None;
    for tx in txs.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE) {
        let payload = super::fast_court_consent::legacy_payload(&tx.payload)?;
        if let Some(row) =
            payload.strip_prefix(TAG).map(|wire| (wire, false)).or_else(|| payload.strip_prefix(FUNDED_TAG).map(|wire| (wire, true)))
        {
            if found.replace(row).is_some() {
                return Err("duplicate QF1 material supplier");
            }
        }
    }
    let Some((mut wire, funded)) = found else { return Ok(None) };
    let terms = SupplierTerms::deserialize(&mut wire).map_err(|_| "invalid supplier contract")?;
    let funding = if funded {
        let f = SupplierFunding::deserialize(&mut wire).map_err(|_| "invalid signed supplier funding")?;
        if f.total_fee().is_none_or(|fee| fee > terms.maximum_total_fee) || f.inputs.contains(&terms.bond.0) {
            return Err("response pair exceeds the signed fee allowance or spends the supplier bond");
        }
        Some(f)
    } else {
        None
    };
    let sig = MLDSA87Signature::new(wire.try_into().map_err(|_| "invalid supplier signature width")?);
    if !terms.covers_liability(liability_until) {
        return Err("supplier consent cannot cover the Original liability");
    }
    let bond = state.bond(&terms.bond).ok_or("missing material supplier bond")?;
    let key = MLDSA87VerificationKey::new(bond.pubkey.as_slice().try_into().map_err(|_| "invalid supplier bond key")?);
    let (message, domain) = match funding {
        Some(f) => (f.message(terms, chain, reference, registration, body, policy), FUNDED_DOMAIN),
        None => (terms.message(chain, reference, registration, body, policy), DOMAIN),
    };
    ml_dsa_87::verify(&key, &message, domain, &sig).map_err(|_| "invalid Original supplier consent")?;
    Ok(Some((terms, funding)))
}

#[test]
fn supplier_consent_covers_the_last_liability_score() {
    let terms = SupplierTerms {
        bond: PalwBondKeyV2(TransactionOutpoint::new(Hash64::default(), 0)),
        lot: 1,
        principal: 1,
        maximum_total_fee: 1,
        max_until_exclusive: 101,
    };
    assert!(terms.covers_liability(100));
    assert!(!terms.covers_liability(101));
    assert!(!(SupplierTerms { maximum_total_fee: 0, ..terms }).covers_liability(100));
}

#[test]
fn local_supplier_funds_each_opening_and_preserves_payer_change() {
    let params = &crate::config::params::TESTNET_PARAMS;
    let attribution =
        AttributionPolicy { from_daa: 0, inclusion_delay_daa: 1, protected_pair_mass: params.max_block_mass, relay_sompi_per_kg: 1 };
    let point = |index| TransactionOutpoint::new(Hash64::default(), index);
    let local = super::winner_capacity::LocalEvidencePolicy {
        from_daa: 0,
        concurrent_cases: 2,
        openings_per_case: 3,
        parameter_pieces_per_case: 1,
        parallel_openings: 1,
    };
    let funding = SupplierFunding { attribution, inputs: [point(0), point(1)], fees: [100_000, 200_000], reuse_response_change: true };
    let terms =
        SupplierTerms { bond: PalwBondKeyV2(point(2)), lot: 1, principal: 1, maximum_total_fee: 1_800_000, max_until_exclusive: 100 };
    assert_eq!(funding.response_turns(terms, Some(local)), Some(6));
    assert_eq!(funding.response_turns(SupplierTerms { maximum_total_fee: 1_799_999, ..terms }, Some(local)), None);
    let single = SupplierFunding { reuse_response_change: false, ..funding };
    assert_eq!(single.response_turns(terms, None), Some(1));
    assert_eq!(single.response_turns(terms, Some(local)), None);
    assert_eq!(
        SupplierFunding { fees: [u64::MAX / 3, 1], ..funding }
            .response_turns(SupplierTerms { maximum_total_fee: u64::MAX, ..terms }, Some(local)),
        None
    );
    let fits = |amounts| super::winner_capacity::supplier_pair_turns_fit(params, amounts, funding.fees, attribution, 6);
    // Each independently funded leg must leave positive, standard change on its last turn.
    assert!(!fits([600_000, u64::MAX / 2]));
    assert!(!fits([u64::MAX / 2, 1_200_000]));
    assert!(!fits([u64::MAX / 2, 1_200_001]));
    assert!(fits([u64::MAX / 2, u64::MAX / 2]));
}
