//! Dedicated MODEL_RETIRE vote for the isolated BMR1 case. Authorization
//! identifies an execution cut; only the settlement owner can apply its debits.
use super::super::{mad2_authority::AdmissionAuthorityReceipt, mad2_quorum::Witness};
use crate::{
    Hash64,
    palw_bmr1::{ReceiptScope, RetirementLotScope, ReviewCollateral},
    palw_model_market_v1::moe3::MarketAmounts,
    tx::Transaction,
};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};

pub const TAG: &[u8; 8] = b"BMR1RT01";
pub const SIGN_DOMAIN: &[u8] = b"MISAKA/private/BMR1/MODEL_RETIRE/full-burn/no-bounty/v1";

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Ballot {
    pub genesis: Hash64,
    pub parent: Hash64,
    pub state_root: Hash64,
    pub case_id: Hash64,
    pub opening: Hash64,
    pub model: Hash64,
    pub artifact: Hash64,
    pub sequence: u64,
    pub deadline: u64,
    pub lots: RetirementLotScope,
    pub market: MarketAmounts,
    pub receipts: ReceiptScope,
}

/// Authenticated terminal record. The ballot retains the former pool, including
/// its seed and frozen POSITION inventory. There is no live reserve after this cut.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Record {
    pub ballot: Ballot,
    pub quorum: [u8; 64],
    pub block: Hash64,
    pub daa: u64,
}

impl Record {
    /// Real currency debited by this cut. The signed receipt budget was
    /// unissued and POSITION inventory is denominated in atoms.
    pub fn burned_misaka_sompi(&self) -> Option<u128> {
        self.ballot.market.real_cash.checked_add(self.ballot.lots.registrant_sompi)?.checked_add(self.ballot.lots.mining_sompi)
    }
}

impl Ballot {
    /// Build from the case currently active at the native selected parent.
    pub fn from_review(genesis: Hash64, review: &ReviewCollateral) -> Option<Self> {
        let opening = review.opening.review;
        Some(Self {
            genesis,
            parent: review.parent,
            state_root: review.state_root,
            case_id: opening.terms.case_id,
            opening: opening.block,
            model: opening.terms.model,
            artifact: opening.terms.artifact,
            sequence: opening.terms.sequence.checked_add(1)?,
            deadline: opening.terms.deadline,
            lots: review.current_lots,
            market: review.opening.market,
            receipts: review.receipts,
        })
    }

    pub fn message(&self, network: [u8; 64], authority: AdmissionAuthorityReceipt) -> [u8; 64] {
        Sha3_512::new()
            .chain_update(SIGN_DOMAIN)
            .chain_update(network)
            .chain_update(borsh::to_vec(&(authority, self)).expect("fixed retirement ballot"))
            .finalize()
            .into()
    }

    /// The expected ballot and authority come from the selected state, independent
    /// of the carrier. Return the quorum marker only while the case is live.
    pub fn verify(&self, txs: &[Transaction], network: [u8; 64], authority: AdmissionAuthorityReceipt, daa: u64) -> Option<[u8; 64]> {
        if daa >= self.deadline || super::super::candidate_carriage::profile_transition_tag(txs, true, true, true).ok()? != Some(TAG) {
            return None;
        }
        let mut bytes = super::carrier(txs, TAG)?;
        if Self::deserialize(&mut bytes).ok()? != *self {
            return None;
        }
        let witness = Witness::decode(bytes)?;
        let frozen = witness.frozen_ballot(network, authority)?;
        let (anchor, decision) = (frozen.anchor, frozen.decision);
        if anchor != self.parent || decision != 1 {
            return None;
        }
        frozen.accept_frozen_ballot(self.message(network, authority), SIGN_DOMAIN, b"MISAKA/private/BMR1/retirement-quorum/v1")
    }
}

/// Authenticate a candidate against its native parent, including any changes to
/// outstanding principal since the opening. Does not consume the authorization.
pub fn verify_selected(
    state: &crate::palw_state_v2::PalwChainStateV2,
    params: &crate::config::params::Params,
    network: [u8; 64],
    daa: u64,
    txs: &[Transaction],
    unspent_amount: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<u64>,
) -> Option<(Ballot, [u8; 64])> {
    let authorization = verify_selected_certificate(state, params, network, daa, txs, unspent_amount)?;
    Some((authorization.ballot, authorization.marker))
}

#[derive(Clone)]
pub struct AuthorizedRetirement {
    pub(crate) ballot: Ballot,
    pub(crate) marker: [u8; 64],
    pub(crate) witness: Vec<u8>,
    _verified: (),
}

impl AuthorizedRetirement {
    pub fn marker(&self) -> [u8; 64] {
        self.marker
    }
}

pub fn verify_selected_certificate(
    state: &crate::palw_state_v2::PalwChainStateV2,
    params: &crate::config::params::Params,
    network: [u8; 64],
    daa: u64,
    txs: &[Transaction],
    mut unspent_amount: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<u64>,
) -> Option<AuthorizedRetirement> {
    if !params.palw_common_admission_active_at(daa) {
        return None;
    }
    if params.public_model_profile_at(daa).is_some_and(|p| !p.retirement_grant) {
        return None;
    }
    let mut bytes = super::carrier(txs, TAG)?;
    let candidate = Ballot::deserialize(&mut bytes).ok()?;
    let parent = state.last_point()?;
    if candidate.parent != parent.block || daa < parent.daa_score || daa >= candidate.deadline {
        return None;
    }
    // The vote binds collateral at the parent. A transaction in this block
    // cannot spend that same funding outpoint and still authorize its burn.
    let model = state.bmr1_opening_assets(candidate.case_id)?.review.terms.model;
    if candidate.model != model
        || txs.iter().flat_map(|tx| &tx.inputs).any(|input| state.bmr1_review_targets_funding(model, input.previous_outpoint))
    {
        return None;
    }
    let review = state.bmr1_review_collateral(candidate.case_id, daa).ok()??;
    // The candidate's mergeset can consume collateral without spending it in
    // any transaction of the candidate itself.
    if !review.funding_debits().all(|debit| debit.funding_covers_balance(unspent_amount(&debit.lot.funding.0))) {
        return None;
    }
    let authority = review.opening.authority;
    if params.public_model_profile_at(daa).is_some() {
        let (_, _, _, until) = state.mad2_generation(authority.block)?;
        if daa >= until || candidate.deadline > until {
            return None;
        }
    } else if state.mad2_admission_authority()? != authority {
        return None;
    }
    let expected = Ballot::from_review(params.genesis.hash, &review)?;
    let marker = expected.verify(txs, network, authority, daa)?;
    Some(AuthorizedRetirement { ballot: expected, marker, witness: super::carrier(txs, TAG)?.to_vec(), _verified: () })
}
